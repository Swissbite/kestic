// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Removable/USB destination probing, mountpoint-shift tracking, `OnConnect` arming/disarming,
//! safe-removal completion notifications, and sibling-aware UDisks2 ejection.

use crate::dbus_api::{DestinationAvailabilityDto, EjectDestinationResultDto};
use crate::dbus_server::emit_status_changed;
use crate::i18n::i18n;
use crate::notifications::{KesticEvent, NotificationAction, send_configured_notification};
use crate::removable_drives::{
    EjectError, EjectTargetInfo, LocalDestinationProbe, RemovableDirGuard,
    eject_removable_destination, inspect_eject_target, is_destination_mounted_in_udisks2,
    list_removable_drives_optional, probe_local_destination,
};
use crate::service::destination::availability::{
    drain_queued_backups_async, refresh_availability_unlocked,
};
use crate::service::error::{KesticServiceErr, parse_destination_id};
use crate::service::restore::runner::start_pending_restores;
use crate::service::schedule::{
    has_due_backup_for_destination, is_destination_maintenance_due, tick_scheduler_async,
};
use crate::service::state::DaemonCore;
use kestic_core::backup::write_exclude_file_for_destination;
use kestic_core::config::AppConfig;
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::model::{
    Backup, Destination, DestinationId, DestinationKind, NotificationSettings, Schedule,
};
use kestic_core::mount::{MountInspector, mounts_below_source};
use kestic_core::removable::{
    is_legacy_removable_mount_path, on_connect_cooldown_elapsed, strip_mount_relative_path,
};
use kestic_core::run::errors::{destination_transport, run_blocks_schedule};
use kestic_core::run::history::PauseState;
use kestic_core::schedule::scheduler::{self, is_pause_active};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::EjectOutcome;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

const SHIFT_CONFLICT_DETAIL: &str =
    "removable destination mountpoint conflicts with another destination";

/// Notification queued when a different drive is mounted at a removable destination's path.
pub(in crate::service) struct UuidMismatchNotice {
    pub(in crate::service) dest_name: String,
    pub(in crate::service) found_label: String,
}

/// Sends UUID-mismatch notifications outside the `DaemonCore` lock.
pub(in crate::service) fn dispatch_uuid_mismatch_notices(
    notices: Vec<UuidMismatchNotice>,
    notif_settings: NotificationSettings,
) {
    if notices.is_empty() {
        return;
    }
    thread::spawn(move || {
        for notice in notices {
            let summary = i18n("%1: Different drive connected").subs(&[&notice.dest_name]);
            let body = if notice.found_label.is_empty() {
                i18n(
                    "The connected drive does not match the saved destination. Backups are paused until the original drive is plugged in.",
                )
                .to_string()
            } else {
                i18n(
                    "Drive ‘%1’ does not match the saved destination. Backups are paused until the original drive is plugged in.",
                )
                .subs(&[&notice.found_label])
            };
            let _ = send_configured_notification(
                &notif_settings,
                KesticEvent::BackupFailed,
                &summary,
                &body,
                &[],
            );
        }
    });
}

/// Result of applying local/removable destination probe results under the `DaemonCore` lock.
pub(in crate::service) struct AppliedRemovableProbes {
    pub notices: Vec<UuidMismatchNotice>,
    pub collisions: Vec<(DestinationId, String)>,
}

impl AppliedRemovableProbes {
    pub(in crate::service) fn collision_for(&self, dest_id: &DestinationId) -> Option<String> {
        self.collisions
            .iter()
            .find(|(id, _)| id == dest_id)
            .map(|(_, detail)| detail.clone())
    }
}

/// Applies a single probe result under the `DaemonCore` lock and returns any UUID-mismatch notices
/// plus the unreachable detail (covering both pre-lock unreachability and under-lock shift
/// collisions).
pub(in crate::service) fn apply_single_removable_probe(
    guard: &mut DaemonCore,
    dest_id: &DestinationId,
    probe: LocalDestinationProbe,
    now: time::OffsetDateTime,
    allow_arming: bool,
) -> (Vec<UuidMismatchNotice>, Option<String>) {
    let mut unreachable = (!probe.availability.reachable).then(|| {
        probe
            .availability
            .detail
            .clone()
            .unwrap_or_else(|| "removable destination unavailable".to_string())
    });
    let applied =
        apply_removable_probe_results(guard, vec![(dest_id.clone(), probe)], now, allow_arming);
    if unreachable.is_none() {
        unreachable = applied.collision_for(dest_id);
    }
    (applied.notices, unreachable)
}

/// Returns whether `current` still matches `snap_dest` taken before a background local probe,
/// tolerating an identical mountpoint shift or refreshed drive label already persisted by a racing
/// non-arming probe so an in-flight arming probe is not dropped.
pub(in crate::service) fn probe_matches_current_dest(
    current: &Destination,
    snap_dest: &Destination,
    probe: &LocalDestinationProbe,
) -> bool {
    if current == snap_dest {
        return true;
    }
    if !probe.is_removable || current.id != snap_dest.id {
        return false;
    }
    let mut expected = snap_dest.clone();
    if let Some(ref shifted) = probe.shifted_path
        && matches!(&current.kind, DestinationKind::Local { path } if path == shifted)
    {
        expected.kind = current.kind.clone();
    }
    if let Some(ref label) = probe.refreshed_label
        && current.drive_label.as_deref() == Some(label.as_str())
    {
        expected.drive_label = current.drive_label.clone();
    }
    current == &expected
}

/// Applies local/removable destination probe results under the `DaemonCore` lock, handling
/// mountpoint shifts, UUID mismatch tracking, `last_connected_at`, and edge-triggered `OnConnect`
/// arming (`disconnected -> connected` only when `allow_arming` is true).
pub(in crate::service) fn apply_removable_probe_results(
    guard: &mut DaemonCore,
    probes: Vec<(DestinationId, LocalDestinationProbe)>,
    now: time::OffsetDateTime,
    allow_arming: bool,
) -> AppliedRemovableProbes {
    let mut notices = Vec::new();
    let mut collisions = Vec::new();
    let global_pause = guard.global_pause_cached();

    for (dest_id, mut probe) in probes {
        let Some(dest_idx) = guard
            .config
            .destinations
            .iter()
            .position(|d| d.id == dest_id)
        else {
            continue;
        };
        let had_shift = probe.shifted_path.is_some();
        if resolve_shift_collision_in_config(&guard.config, &dest_id, &mut probe).is_none()
            && had_shift
        {
            let detail = probe
                .availability
                .detail
                .clone()
                .unwrap_or_else(|| SHIFT_CONFLICT_DETAIL.to_string());
            collisions.push((dest_id.clone(), detail));
        }
        let was_connected = guard.probes.removable_connected.get(&dest_id).copied();
        let was_mismatch = guard.probes.dest_uuid_mismatch.contains(&dest_id);
        let preserve_arming_edge =
            !allow_arming && probe.is_removable && probe.connected && was_connected == Some(false);

        let advance_seq = allow_arming
            || !probe.is_removable
            || (!probe.connected && was_connected == Some(true));
        if advance_seq {
            guard
                .probes
                .record_dest_availability(dest_id.clone(), probe.availability.clone());
        } else {
            guard.probes.update_dest_availability_preserving_seq(
                dest_id.clone(),
                probe.availability.clone(),
            );
        }
        if allow_arming {
            guard.probes.removable_reprobe_pending.remove(&dest_id);
        }
        if !preserve_arming_edge {
            guard
                .probes
                .removable_connected
                .insert(dest_id.clone(), probe.connected);
        }

        if let Some((_, found_label)) = &probe.uuid_mismatch {
            guard.probes.dest_uuid_mismatch.insert(dest_id.clone());
            if !was_mismatch {
                notices.push(UuidMismatchNotice {
                    dest_name: guard.config.destinations[dest_idx].name.clone(),
                    found_label: found_label.clone(),
                });
            }
        } else {
            guard.probes.dest_uuid_mismatch.remove(&dest_id);
        }

        if probe.is_removable && (probe.shifted_path.is_some() || probe.refreshed_label.is_some()) {
            apply_shifted_or_relabeled_dest(
                guard,
                &dest_id,
                dest_idx,
                probe.shifted_path,
                probe.refreshed_label,
            );
        }

        if !probe.is_removable {
            continue;
        }

        if probe.connected {
            let transitioned_connected = was_connected == Some(false) || was_connected.is_none();
            if transitioned_connected {
                let mut ds = guard.load_destination_maintenance_state(&dest_id);
                ds.last_connected_at = Some(now);
                ds.last_unplugged_reminded_at = None;
                let _ = guard.store_destination_maintenance_state(&dest_id, &ds);
            }
            if was_connected == Some(false) && allow_arming {
                arm_on_connect_backups(guard, &dest_id, global_pause.as_ref(), now);
            }
        } else if matches!(was_connected, Some(true) | None) {
            if was_connected == Some(true) {
                let mut ds = guard.load_destination_maintenance_state(&dest_id);
                ds.last_connected_at = Some(now);
                let _ = guard.store_destination_maintenance_state(&dest_id, &ds);
            }
            disarm_on_disconnect(guard, &dest_id);
        }
    }

    AppliedRemovableProbes {
        notices,
        collisions,
    }
}

/// Checks whether `probe.shifted_path` collides with another configured destination in `config`.
/// On collision, marks `probe` unreachable/disconnected and clears `shifted_path` so callers never
/// touch the stale path or arm `OnConnect` backups; otherwise returns the non-colliding kind.
fn resolve_shift_collision_in_config(
    config: &AppConfig,
    dest_id: &DestinationId,
    probe: &mut LocalDestinationProbe,
) -> Option<DestinationKind> {
    let new_path = probe.shifted_path.as_ref()?;
    let candidate = DestinationKind::Local {
        path: new_path.clone(),
    };
    let dup = config
        .find_duplicate_destination_with(&candidate, Some(dest_id), canonicalize_local_path)
        .is_some();
    if dup {
        probe.availability.reachable = false;
        probe.availability.detail = Some(SHIFT_CONFLICT_DETAIL.into());
        probe.connected = false;
        probe.shifted_path = None;
        None
    } else {
        Some(candidate)
    }
}

/// Applies a detected mountpoint shift to `dest.kind`, or marks `probe` unreachable/disconnected
/// if the shifted path collides with another configured destination.
pub(in crate::service) fn apply_shift_collision_check(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    mut probe: LocalDestinationProbe,
) -> LocalDestinationProbe {
    let candidate = {
        let guard = shared.lock_unpoisoned();
        resolve_shift_collision_in_config(&guard.config, &dest.id, &mut probe)
    };
    if let Some(candidate) = candidate {
        dest.kind = candidate;
    }
    probe
}

/// Probes a removable or legacy `/media`/`/run/media` local destination before a run, following a
/// shifted mountpoint on `dest.kind` when it does not duplicate another configured destination.
pub(in crate::service) fn probe_removable_for_run(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    now_unix: i64,
) -> Option<LocalDestinationProbe> {
    if !dest.is_removable_or_legacy_media() || !matches!(dest.kind, DestinationKind::Local { .. }) {
        return None;
    }
    let (monitor_bus, mount_inspector) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.monitor_bus.clone(),
            Arc::clone(&guard.mount_inspector),
        )
    };
    let mounted = list_removable_drives_optional(&monitor_bus);
    let probe =
        probe_local_destination(dest, mounted.as_deref(), mount_inspector.as_ref(), now_unix);
    Some(apply_shift_collision_check(shared, dest, probe))
}

/// Probes a UUID-tracked removable destination (updating `dest.kind` in place on non-colliding
/// mountpoint shift, recording availability/UUID-mismatch without arming `OnConnect`, and
/// failing with `DestinationUnreachable` when unplugged/mismatched/colliding) without opening a
/// directory handle (for claimless read-only queries and previews).
pub(in crate::service) fn probe_removable_if_tracked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    now_unix: i64,
) -> Result<(), KesticServiceErr> {
    if let Some(probe) = probe_removable_for_run(shared, dest, now_unix) {
        let (notices, unreachable, notif_settings) = {
            let mut guard = shared.lock_unpoisoned();
            let now = guard.clock.now_utc();
            let (notices, unreachable) =
                apply_single_removable_probe(&mut guard, &dest.id, probe, now, false);
            (notices, unreachable, guard.config.notifications.clone())
        };
        dispatch_uuid_mismatch_notices(notices, notif_settings);
        if let Some(detail) = unreachable {
            return Err(KesticServiceErr::DestinationUnreachable(detail));
        }
    }
    Ok(())
}

/// Probes a UUID-tracked removable destination via [`probe_removable_if_tracked`] and opens a
/// [`RemovableDirGuard`] on `dest`'s resolved path (for claimed operations that drop the guard
/// strictly before releasing their destination claim).
pub(in crate::service) fn probe_and_apply_removable_if_tracked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    now_unix: i64,
) -> Result<RemovableDirGuard, KesticServiceErr> {
    probe_removable_if_tracked(shared, dest, now_unix)?;
    Ok(RemovableDirGuard::open(dest))
}

/// Spawns an asynchronous availability refresh if a mount-change or wake probe skipped `dest_id`
/// while an active run was winding down.
pub(in crate::service) fn trigger_pending_removable_reprobe(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
) {
    let should_reprobe = {
        let mut guard = shared.lock_unpoisoned();
        !guard.stopping() && guard.probes.removable_reprobe_pending.remove(dest_id)
    };
    if !should_reprobe {
        return;
    }
    let shared_bg = Arc::clone(shared);
    thread::spawn(move || {
        let _ = refresh_availability_unlocked(&shared_bg, true);
        let (publication, enable_scheduler) = {
            let guard = shared_bg.lock_unpoisoned();
            if guard.stopping() {
                return;
            }
            (guard.state_publication(), guard.enable_scheduler)
        };
        publication.publish();
        if enable_scheduler {
            tick_scheduler_async(&shared_bg);
        }
    });
}

fn apply_shifted_or_relabeled_dest(
    guard: &mut DaemonCore,
    dest_id: &DestinationId,
    dest_idx: usize,
    shifted_path: Option<PathBuf>,
    refreshed_label: Option<String>,
) {
    let mut next = guard.config.clone();
    let mut changed = false;
    let mut shifted_dest = false;
    if let Some(new_path) = shifted_path {
        let candidate_kind = DestinationKind::Local { path: new_path };
        if next
            .find_duplicate_destination_with(
                &candidate_kind,
                Some(dest_id),
                canonicalize_local_path,
            )
            .is_none()
        {
            next.destinations[dest_idx].kind = candidate_kind;
            changed = true;
            shifted_dest = true;
        }
    }
    if let Some(label) = refreshed_label
        && next.destinations[dest_idx].drive_label.as_deref() != Some(label.as_str())
    {
        next.destinations[dest_idx].drive_label = Some(label);
        changed = true;
    }
    if changed && guard.persist_config(next).is_ok() && shifted_dest {
        let dest_ref = guard.config.destination(dest_id).cloned();
        let backups_on_dest: Vec<Backup> = guard
            .config
            .backups
            .iter()
            .filter(|b| b.destination_id == *dest_id)
            .cloned()
            .collect();
        for backup in &backups_on_dest {
            let _ = write_exclude_file_for_destination(&guard.state_dir, backup, dest_ref.as_ref());
        }
    }
}

fn arm_on_connect_backups(
    guard: &mut DaemonCore,
    dest_id: &DestinationId,
    global_pause: Option<&PauseState>,
    now: time::OffsetDateTime,
) {
    if guard
        .config
        .destination(dest_id)
        .is_some_and(|d| d.read_only)
    {
        return;
    }
    if is_pause_active(global_pause, now) {
        return;
    }
    let backup_ids: Vec<_> = guard
        .config
        .backups
        .iter()
        .filter(|b| {
            b.destination_id == *dest_id && matches!(b.schedule, Schedule::OnConnect { .. })
        })
        .cloned()
        .collect();
    for backup in backup_ids {
        let rs = guard.load_backup_runtime_state(&backup.id);
        if is_pause_active(rs.pause.as_ref(), now) {
            continue;
        }
        let has_permanent_error = guard
            .caches
            .last_finished_backup_run(&backup.id)
            .is_some_and(|r| run_blocks_schedule(r, destination_transport(&guard.config, dest_id)));
        if has_permanent_error {
            continue;
        }
        let already_active = guard
            .claims
            .active_runs
            .values()
            .any(|e| e.backup_id.as_ref() == Some(&backup.id))
            || guard.ephemeral.queued_backups.contains(&backup.id);
        if already_active {
            continue;
        }
        let last_success_at = guard.last_successful_backup_at_cached(&backup.id);
        if on_connect_cooldown_elapsed(&backup.schedule, last_success_at, now) {
            let mut rs = guard.load_backup_runtime_state(&backup.id);
            if rs.backoff_attempt > 0 || rs.backoff_until.is_some() || rs.last_failure_at.is_some()
            {
                scheduler::clear_backup_backoff(&mut rs);
                let _ = guard.store_backup_runtime_state(&backup.id, &rs);
            }
            guard
                .ephemeral
                .armed_on_connect
                .insert(backup.id.clone(), now);
        }
    }
    guard.clear_network_backoff_for_reachable_destinations();
}

pub(in crate::service) fn disarm_on_disconnect(guard: &mut DaemonCore, dest_id: &DestinationId) {
    guard
        .ephemeral
        .pending_removable_safe_notice
        .remove(dest_id);
    let backups: Vec<_> = guard
        .config
        .backups
        .iter()
        .filter(|b| b.destination_id == *dest_id)
        .map(|b| b.id.clone())
        .collect();
    for bid in backups {
        guard.ephemeral.armed_on_connect.remove(&bid);
        guard.sleep_interrupted_backups.remove(&bid);
        guard.ephemeral.remove_queued_backup(&bid);
        let _ = guard.delete_pending_runs_cached(&bid);
    }
}

fn non_empty_uuid(dest: &Destination) -> Option<&str> {
    dest.fs_uuid
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
}

fn local_path(dest: &Destination) -> Option<&Path> {
    match &dest.kind {
        DestinationKind::Local { path } => Some(path.as_path()),
        _ => None,
    }
}

fn legacy_mount_point_for(
    dest: &Destination,
    mount_inspector: &dyn MountInspector,
) -> Option<PathBuf> {
    let path = local_path(dest)?;
    let norm = canonicalize_local_path(path);
    if !is_legacy_removable_mount_path(&norm) {
        return None;
    }
    let raw = mount_inspector.read_mountinfo().ok()?;
    let mounts = mounts_below_source(Path::new("/"), &raw, false);
    // Resolve the deepest actual mounted filesystem under `/media` or `/run/media` covering
    // `norm` instead of lexically truncating `/media/<user>/<label>` to `/media/<user>`.
    mounts
        .into_iter()
        .map(|m| PathBuf::from(m.mount_point))
        .filter(|mp| {
            is_legacy_removable_mount_path(mp) && strip_mount_relative_path(&norm, mp).is_some()
        })
        .max_by_key(|mp| mp.components().count())
}

fn verify_eject_destination_unchanged(
    current: &Destination,
    initial_kind: &DestinationKind,
    initial_uuid: &Option<String>,
) -> Result<(), KesticServiceErr> {
    if &current.kind != initial_kind || &current.fs_uuid != initial_uuid {
        return Err(KesticServiceErr::AlreadyRunning(format!(
            "destination '{}' changed while preparing eject",
            current.name
        )));
    }
    Ok(())
}

fn collect_eject_siblings(
    config: &AppConfig,
    dest: &Destination,
    target_info: Option<&EjectTargetInfo>,
    legacy_mount_point: Option<&Path>,
) -> (Vec<DestinationId>, Vec<DestinationId>) {
    let target_uuid = target_info
        .and_then(|i| i.fs_uuid.as_deref())
        .or_else(|| non_empty_uuid(dest));
    let mut same_fs = Vec::new();
    let mut same_drive = Vec::new();

    for candidate in &config.destinations {
        let on_same_fs = candidate.id == dest.id
            || (target_uuid.is_some() && non_empty_uuid(candidate) == target_uuid)
            || target_info.is_some_and(|info| {
                local_path(candidate).is_some_and(|p| {
                    info.mount_points
                        .iter()
                        .any(|mp| strip_mount_relative_path(p, mp).is_some())
                })
            })
            || legacy_mount_point.is_some_and(|mp| {
                local_path(candidate).is_some_and(|p| strip_mount_relative_path(p, mp).is_some())
            });
        let on_same_drive = on_same_fs
            || target_info.is_some_and(|info| {
                non_empty_uuid(candidate)
                    .is_some_and(|u| info.drive_fs_uuids.iter().any(|x| x == u))
                    || local_path(candidate).is_some_and(|p| {
                        info.drive_mount_points
                            .iter()
                            .any(|mp| strip_mount_relative_path(p, mp).is_some())
                    })
            });
        if on_same_fs {
            same_fs.push(candidate.id.clone());
        }
        if on_same_drive {
            same_drive.push(candidate.id.clone());
        }
    }
    (same_fs, same_drive)
}

fn disconnect_ejected_destination(
    guard: &mut DaemonCore,
    sid: &DestinationId,
    now: time::OffsetDateTime,
) {
    guard.probes.removable_connected.insert(sid.clone(), false);
    guard.probes.dest_uuid_mismatch.remove(sid);
    guard.probes.removable_reprobe_pending.remove(sid);
    guard.probes.record_dest_availability(
        sid.clone(),
        DestinationAvailabilityDto {
            destination_id: sid.as_str().to_string(),
            reachable: false,
            detail: Some("removable drive not connected".to_string()),
            checked_at_unix: now.unix_timestamp(),
        },
    );
    let mut ds = guard.load_destination_maintenance_state(sid);
    ds.last_connected_at = Some(now);
    let _ = guard.store_destination_maintenance_state(sid, &ds);
    disarm_on_disconnect(guard, sid);
}

/// Safely unmounts and powers off / ejects a removable destination via UDisks2, guarding and
/// updating all sibling destinations sharing the same filesystem or backing drive.
pub(crate) fn eject_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<EjectDestinationResultDto, KesticServiceErr> {
    let d_id = parse_destination_id(destination_id)?;
    let (initial_dest, monitor_bus, mount_inspector) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if !dest.is_removable_or_legacy_media() {
            return Err(KesticServiceErr::InvalidInput(format!(
                "destination '{}' is not removable",
                dest.name
            )));
        }
        (
            dest,
            guard.monitor_bus.clone(),
            Arc::clone(&guard.mount_inspector),
        )
    };
    let initial_kind = initial_dest.kind.clone();
    let initial_uuid = initial_dest.fs_uuid.clone();

    // Inspect UDisks2 (and mountinfo fallback) outside the DaemonCore lock to identify siblings.
    let target_info = inspect_eject_target(&initial_dest, &monitor_bus);
    let legacy_mp = target_info
        .is_none()
        .then(|| legacy_mount_point_for(&initial_dest, mount_inspector.as_ref()))
        .flatten();

    let (dest, same_fs_ids, same_drive_ids, mut claim_guards) = {
        let mut guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if !dest.is_removable_or_legacy_media() {
            return Err(KesticServiceErr::InvalidInput(format!(
                "destination '{}' is not removable",
                dest.name
            )));
        }
        verify_eject_destination_unchanged(&dest, &initial_kind, &initial_uuid)?;
        let (same_fs_ids, same_drive_ids) = collect_eject_siblings(
            &guard.config,
            &dest,
            target_info.as_ref(),
            legacy_mp.as_deref(),
        );
        for sid in &same_drive_ids {
            let has_queued = guard.ephemeral.queued_backups.iter().any(|bid| {
                guard
                    .config
                    .backup(bid)
                    .is_some_and(|b| &b.destination_id == sid)
            });
            if guard.claims.has_any_activity(sid) || has_queued {
                let busy_name = guard
                    .config
                    .destination(sid)
                    .map_or(dest.name.as_str(), |d| d.name.as_str());
                return Err(KesticServiceErr::AlreadyRunning(format!(
                    "destination '{busy_name}' is currently busy"
                )));
            }
        }
        let claim_guards = guard.claim_exclusive_destinations_batch(shared, &same_drive_ids)?;
        (dest, same_fs_ids, same_drive_ids, claim_guards)
    };

    let attempt = eject_removable_destination(&dest, &monitor_bus);
    let outcome = attempt.result.map_err(|err| match err {
        EjectError::Busy(m) => KesticServiceErr::DriveBusy(m),
        EjectError::Unreachable(m) => KesticServiceErr::DestinationUnreachable(m),
        EjectError::Failed(m) => KesticServiceErr::Internal(m),
    });

    // Release all sibling claims and disconnect affected siblings atomically in one lock.
    let (status_update, disconnected_ids) = {
        let mut guard = shared.lock_unpoisoned();
        for (sid, cg) in same_drive_ids.iter().zip(claim_guards.iter_mut()) {
            guard.release_claim(sid, cg);
        }
        if attempt.unmounted {
            let now = guard.clock.now_utc();
            let disconnect_ids = if matches!(outcome, Ok(EjectOutcome::Ejected)) {
                same_drive_ids.clone()
            } else {
                same_fs_ids
            };
            for sid in &disconnect_ids {
                disconnect_ejected_destination(&mut guard, sid, now);
            }
            (
                Some((guard.push_tray_state(), guard.conn.clone())),
                disconnect_ids,
            )
        } else {
            (None, Vec::new())
        }
    };

    if let Some((state_dto, conn_opt)) = status_update {
        if let Some(conn) = conn_opt {
            emit_status_changed(&conn, &state_dto);
        }
        let shared_refresh = Arc::clone(shared);
        thread::spawn(move || {
            refresh_availability_unlocked(&shared_refresh, true);
        });
    }

    // Drain any pending restores or queued backups that raced while sibling claims were held.
    for sid in &same_drive_ids {
        start_pending_restores(shared, sid);
    }
    drain_queued_backups_async(shared);
    // Emit any deferred safe-removal notices for siblings that remained mounted (e.g. eject
    // failed before unmount, or partial unmount left another partition on the drive mounted).
    for sid in &same_drive_ids {
        if !disconnected_ids.contains(sid) {
            maybe_emit_removable_safe_notice(shared, sid);
        }
    }

    outcome.map(|o| EjectDestinationResultDto { outcome: o })
}

/// Emits `RemovableBackupFinished` when a removable destination has a pending completion notice
/// and no active/queued/armed backup, follow-up metadata work, due backup, or due maintenance
/// remains.
pub(in crate::service) fn maybe_emit_removable_safe_notice(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
) {
    let candidate = {
        let mut guard = shared.lock_unpoisoned();
        if !guard
            .ephemeral
            .pending_removable_safe_notice
            .contains(dest_id)
        {
            return;
        }
        if guard.stopping() || guard.sleep_in_progress {
            guard
                .ephemeral
                .pending_removable_safe_notice
                .remove(dest_id);
            return;
        }
        if guard.claims.has_any_activity(dest_id) {
            return;
        }
        let has_queued_or_armed = guard.config.backups.iter().any(|b| {
            &b.destination_id == dest_id
                && (guard.ephemeral.queued_backups.contains(&b.id)
                    || guard.ephemeral.armed_on_connect.contains_key(&b.id))
        });
        if has_queued_or_armed {
            return;
        }
        let Some(dest) = guard.config.destination(dest_id).cloned() else {
            guard
                .ephemeral
                .pending_removable_safe_notice
                .remove(dest_id);
            return;
        };
        if !dest.is_removable_or_legacy_media() {
            guard
                .ephemeral
                .pending_removable_safe_notice
                .remove(dest_id);
            return;
        }
        let now = guard.clock.now_utc();
        let global_pause = guard.global_pause_cached();
        if guard.enable_scheduler && !guard.scheduled_probe_blocked(now) {
            if guard.has_pending_meta_for_destination(dest_id, global_pause.as_ref(), now) {
                return;
            }
            if has_due_backup_for_destination(&guard, dest_id, global_pause.as_ref(), now) {
                return;
            }
            if is_destination_maintenance_due(&guard, &dest, now) {
                return;
            }
        }
        guard
            .ephemeral
            .pending_removable_safe_notice
            .remove(dest_id);
        Some((
            dest,
            guard.monitor_bus.clone(),
            guard.config.notifications.clone(),
        ))
    };

    if let Some((dest, monitor_bus, notif_settings)) = candidate {
        let drive_name = dest
            .drive_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&dest.name);
        let summary = i18n("Backup on “%1” finished").subs(&[drive_name]);
        let body: String = i18n("You can safely remove the drive now.").into();
        let actions = if is_destination_mounted_in_udisks2(&dest, &monitor_bus) {
            vec![NotificationAction::EjectDestination(
                dest.id.as_str().to_string(),
            )]
        } else {
            Vec::new()
        };
        let _ = send_configured_notification(
            &notif_settings,
            KesticEvent::RemovableBackupFinished,
            &summary,
            &body,
            &actions,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::mount::{FakeMountInspector, FakeMountState};

    /// AC-M9-707-3: `legacy_mount_point_for` resolves the actual mountpoint from `mountinfo`
    /// without truncating `/media/<user>/<label>` to `/media/<user>`, so unrelated drives under
    /// `/media/<user>/*` are never treated as eject siblings.
    #[test]
    fn ac_m9_707_3_legacy_mount_point_does_not_merge_unrelated_drives_under_media_user() {
        let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
35 20 8:17 / /media/alice/UsbA rw,relatime - ext4 /dev/sdb1 rw\n\
36 20 8:33 / /media/alice/UsbB rw,relatime - ext4 /dev/sdc1 rw\n";
        let inspector = FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo.to_string(),
            ..Default::default()
        });

        let dest_a1 = Destination::new(
            "UsbA1",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/UsbA/repo1"),
            },
        )
        .expect("dest A1");
        let dest_a2 = Destination::new(
            "UsbA2",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/UsbA/repo2"),
            },
        )
        .expect("dest A2");
        let dest_b = Destination::new(
            "UsbB",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/UsbB/repo"),
            },
        )
        .expect("dest B");

        let mp_a = legacy_mount_point_for(&dest_a1, &inspector);
        assert_eq!(
            mp_a.as_deref(),
            Some(Path::new("/media/alice/UsbA")),
            "must resolve exact /media/<user>/<label> mountpoint, not /media/<user>"
        );

        let config = AppConfig {
            destinations: vec![dest_a1.clone(), dest_a2.clone(), dest_b.clone()],
            ..Default::default()
        };
        let (same_fs, same_drive) =
            collect_eject_siblings(&config, &dest_a1, None, mp_a.as_deref());
        assert!(same_fs.contains(&dest_a1.id));
        assert!(same_fs.contains(&dest_a2.id));
        assert!(
            !same_fs.contains(&dest_b.id) && !same_drive.contains(&dest_b.id),
            "unrelated drive /media/alice/UsbB must not be treated as a sibling of /media/alice/UsbA: same_fs={same_fs:?} same_drive={same_drive:?}"
        );

        // Unmounted path with no matching mountinfo entry returns None (no wildcard /media/<user>).
        let unmounted = Destination::new(
            "Unmounted",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/MissingUsb/repo"),
            },
        )
        .expect("unmounted");
        assert_eq!(legacy_mount_point_for(&unmounted, &inspector), None);
    }

    /// AC-M9-707-3: `verify_eject_destination_unchanged` rejects a TOCTOU destination edit
    /// between Lock #1 (UDisks2 inspection) and Lock #2 (claim acquisition) with `AlreadyRunning`.
    #[test]
    fn ac_m9_707_3_eject_rejects_toctou_destination_change() {
        let mut initial = Destination::new(
            "UsbA",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/UsbA/repo"),
            },
        )
        .expect("initial");
        initial.is_removable = true;
        initial.fs_uuid = Some("uuid-a".to_string());

        assert!(
            verify_eject_destination_unchanged(&initial, &initial.kind, &initial.fs_uuid).is_ok(),
            "unchanged destination passes TOCTOU check"
        );

        let mut edited_kind = initial.clone();
        edited_kind.kind = DestinationKind::Local {
            path: PathBuf::from("/media/alice/UsbB/repo"),
        };
        assert!(
            matches!(
                verify_eject_destination_unchanged(&edited_kind, &initial.kind, &initial.fs_uuid),
                Err(KesticServiceErr::AlreadyRunning(_))
            ),
            "changed destination kind between Lock #1 and Lock #2 must be rejected"
        );

        let mut edited_uuid = initial.clone();
        edited_uuid.fs_uuid = Some("uuid-b".to_string());
        assert!(
            matches!(
                verify_eject_destination_unchanged(&edited_uuid, &initial.kind, &initial.fs_uuid),
                Err(KesticServiceErr::AlreadyRunning(_))
            ),
            "changed fs_uuid between Lock #1 and Lock #2 must be rejected"
        );
    }

    /// AC-M9-706-4 (a) & AC-M9-706-5 (c): a non-arming probe (`allow_arming == false`) seeing
    /// `connected == true` when `was_connected == Some(false)` updates cached reachability without
    /// consuming the `false -> true` edge, advancing `dest_availability_seq`, or clearing
    /// `removable_reprobe_pending`, while startup (`was_connected == None`) still records
    /// `Some(true)` so already-mounted drives do not spuriously arm.
    #[test]
    fn ac_m9_706_4_non_arming_probe_preserves_edge_and_seq_while_startup_preserves_5c() {
        use crate::service::DaemonRunConfig;
        use kestic_core::model::Source;

        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("usb/repo");
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");

        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            enable_scheduler: false,
            enable_system_monitors: false,
            ..Default::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("core");
        let mut usb =
            Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("dest");
        usb.is_removable = true;
        usb.fs_uuid = Some("uuid-edge".to_string());
        let mut backup = Backup::new("USB Bk", Source::folder(src_dir), usb.id.clone()).expect("b");
        backup.schedule = Schedule::OnConnect {
            min_interval_hours: 24,
        };
        core.config.destinations.push(usb.clone());
        core.config.backups.push(backup.clone());

        let now = time::macros::datetime!(2026-12-01 12:00:00 UTC);
        let mk_probe = |connected: bool| LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: usb.id.as_str().to_string(),
                reachable: connected,
                detail: (!connected).then(|| "removable drive not connected".to_string()),
                checked_at_unix: now.unix_timestamp(),
            },
            is_removable: true,
            connected,
            uuid_mismatch: None,
            shifted_path: None,
            refreshed_label: None,
        };

        // Startup (AC-M9-706-5(c)): was_connected == None -> non-arming probe records Some(true)
        // without arming, so subsequent arming probe does not spuriously arm.
        core.probes.removable_connected.remove(&usb.id);
        let _ = apply_single_removable_probe(&mut core, &usb.id, mk_probe(true), now, false);
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(true),
            "AC-M9-706-5(c): startup non-arming probe must record Some(true)"
        );
        assert!(
            !core.ephemeral.armed_on_connect.contains_key(&backup.id),
            "AC-M9-706-5(c): startup probe must not arm"
        );
        let _ = apply_removable_probe_results(
            &mut core,
            vec![(usb.id.clone(), mk_probe(true))],
            now,
            true,
        );
        assert!(
            !core.ephemeral.armed_on_connect.contains_key(&backup.id),
            "AC-M9-706-5(c): arming probe after already-mounted startup must not arm"
        );

        // Transition disconnected -> connected with racing non-arming probe before arming probe.
        let _ = apply_removable_probe_results(
            &mut core,
            vec![(usb.id.clone(), mk_probe(false))],
            now,
            true,
        );
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(false)
        );
        core.probes.removable_reprobe_pending.insert(usb.id.clone());
        let seq_before = core.probes.dest_availability_seq(&usb.id);

        let _ = apply_single_removable_probe(&mut core, &usb.id, mk_probe(true), now, false);
        assert!(
            core.probes
                .dest_availability
                .get(&usb.id)
                .is_some_and(|a| a.reachable),
            "non-arming probe still updates cached reachability"
        );
        assert_eq!(
            core.probes.dest_availability_seq(&usb.id),
            seq_before,
            "non-arming probe must not advance dest_availability_seq and invalidate in-flight arming probe"
        );
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(false),
            "non-arming probe must preserve false -> true arming edge"
        );
        assert!(
            core.probes.removable_reprobe_pending.contains(&usb.id),
            "non-arming probe must not clear removable_reprobe_pending"
        );
        assert!(!core.ephemeral.armed_on_connect.contains_key(&backup.id));

        // Now the racing arming probe applies and arms OnConnect.
        let _ = apply_removable_probe_results(
            &mut core,
            vec![(usb.id.clone(), mk_probe(true))],
            now,
            true,
        );
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(true)
        );
        assert!(!core.probes.removable_reprobe_pending.contains(&usb.id));
        assert_eq!(
            core.ephemeral.armed_on_connect.get(&backup.id).copied(),
            Some(now),
            "arming probe after non-arming probe must arm OnConnect with armed_at"
        );
    }

    /// AC-M9-706-1: `probe_removable_for_run` gates on `is_removable_or_legacy_media()` rather than
    /// `fs_uuid.is_some()`, so unmounted pre-M15 `/media` / `/run/media` configs without `fs_uuid`
    /// are rejected as disconnected instead of returning `None`.
    #[test]
    fn ac_m9_706_1_probe_removable_for_run_rejects_unmounted_legacy_media() {
        use crate::service::DaemonRunConfig;

        let dir = tempfile::tempdir().expect("tempdir");
        let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
25 20 0:23 / /run rw,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw,mode=755\n";
        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            enable_scheduler: false,
            enable_system_monitors: false,
            mount_inspector: Some(Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: mountinfo.to_string(),
                ..Default::default()
            }))),
            ..Default::default()
        };
        let core = DaemonCore::new(&cfg).expect("core");
        let shared = Arc::new(Mutex::new(core));

        let mut legacy_media = Destination::new(
            "LegacyMedia",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/LegacyUsb/repo"),
            },
        )
        .expect("dest");
        assert!(!legacy_media.is_removable);
        assert!(legacy_media.fs_uuid.is_none());

        let probe = probe_removable_for_run(&shared, &mut legacy_media, 1_700_000_000).expect(
            "probe_removable_for_run must probe legacy /media destinations without fs_uuid",
        );
        assert!(!probe.availability.reachable);
        assert_eq!(
            probe.availability.detail.as_deref(),
            Some("removable drive not connected")
        );
    }

    /// AC-M9-706-4 (a): a non-arming `true -> false` probe (e.g. unplug or UUID mismatch)
    /// must advance `dest_availability_seq` so an older in-flight `connected = true` arming
    /// probe is discarded instead of overwriting reachability/mismatch state and spuriously
    /// arming `OnConnect`.
    #[test]
    fn ac_m9_706_4_non_arming_disconnect_advances_seq_and_blocks_stale_arming_probe() {
        use crate::service::DaemonRunConfig;
        use crate::service::destination::availability::collect_eligible_local_probes;
        use kestic_core::model::Source;
        use std::collections::HashMap;

        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("usb/repo");
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");

        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            enable_scheduler: false,
            enable_system_monitors: false,
            ..Default::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("core");
        let mut usb =
            Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("dest");
        usb.is_removable = true;
        usb.fs_uuid = Some("uuid-expected".to_string());
        let mut backup = Backup::new("USB Bk", Source::folder(src_dir), usb.id.clone()).expect("b");
        backup.schedule = Schedule::OnConnect {
            min_interval_hours: 24,
        };
        core.config.destinations.push(usb.clone());
        core.config.backups.push(backup.clone());

        let now = time::macros::datetime!(2026-12-01 12:00:00 UTC);
        let connected_probe = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: usb.id.as_str().to_string(),
                reachable: true,
                detail: None,
                checked_at_unix: now.unix_timestamp(),
            },
            is_removable: true,
            connected: true,
            uuid_mismatch: None,
            shifted_path: None,
            refreshed_label: None,
        };
        let mismatch_probe = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: usb.id.as_str().to_string(),
                reachable: false,
                detail: Some("different drive mounted at path".to_string()),
                checked_at_unix: now.unix_timestamp() + 1,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: Some(("uuid-other".to_string(), "OtherUSB".to_string())),
            shifted_path: None,
            refreshed_label: None,
        };

        // Start in connected state and snapshot seq for an older in-flight arming probe.
        let _ = apply_removable_probe_results(
            &mut core,
            vec![(usb.id.clone(), connected_probe.clone())],
            now,
            true,
        );
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(true)
        );
        let in_flight_seq = core.probes.dest_availability_seq(&usb.id);
        let prev_checked = HashMap::from([(usb.id.clone(), in_flight_seq)]);

        // A non-arming probe observes true -> false (unplug/UUID mismatch) while the older
        // arming probe is still in flight.
        let _ = apply_single_removable_probe(&mut core, &usb.id, mismatch_probe, now, false);
        assert!(
            core.probes.dest_availability_seq(&usb.id) > in_flight_seq,
            "non-arming true -> false probe must advance dest_availability_seq"
        );
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(false)
        );
        assert!(core.probes.dest_uuid_mismatch.contains(&usb.id));
        assert!(
            core.probes
                .dest_availability
                .get(&usb.id)
                .is_some_and(|a| !a.reachable)
        );

        // The older in-flight arming probe finishes with connected = true: seq mismatch must
        // filter it out so reachability, UUID mismatch, and OnConnect arming stay intact.
        let eligible = collect_eligible_local_probes(
            &mut core,
            vec![(usb.clone(), connected_probe)],
            &prev_checked,
        );
        assert!(
            eligible.is_empty(),
            "stale in-flight connected arming probe must be rejected after non-arming disconnect"
        );
        let _ = apply_removable_probe_results(&mut core, eligible, now, true);
        assert!(
            core.probes
                .dest_availability
                .get(&usb.id)
                .is_some_and(|a| !a.reachable),
            "destination must remain unreachable after stale probe is dropped"
        );
        assert!(
            core.probes.dest_uuid_mismatch.contains(&usb.id),
            "UUID mismatch must remain set after stale probe is dropped"
        );
        assert_eq!(
            core.probes.removable_connected.get(&usb.id).copied(),
            Some(false)
        );
        assert!(
            !core.ephemeral.armed_on_connect.contains_key(&backup.id),
            "stale arming probe must not spuriously arm OnConnect on an unplugged/mismatched drive"
        );
    }
}
