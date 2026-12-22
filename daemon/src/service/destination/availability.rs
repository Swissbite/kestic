// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination/source availability probing, background probe workers, queue draining, and repository unlock.

use crate::dbus_api::{AvailabilitySnapshotDto, BackupAvailabilityDto, DestinationAvailabilityDto};
use crate::dbus_server::emit_status_changed;
use crate::i18n::i18n;
use crate::notifications::{KesticEvent, send_configured_notification};
use crate::removable_drives::{
    LocalDestinationProbe, list_removable_drives_optional, probe_local_destination,
};
use crate::service::backup::runner::start_backup_async;
use crate::service::error::{KesticServiceErr, map_destination_err};
use crate::service::state::{
    AVAILABILITY_CACHE_TTL_SECS, DaemonCore, ResticDeps, STOPPING, probe_for_run,
    refresh_restic_probe_unlocked,
};
use kestic_core::backup::{BackupRunError, write_exclude_file_for_destination};
use kestic_core::clock::Clock;
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::destination::{
    DEFAULT_CONNECT_TIMEOUT, preflight_availability_with_restic, preflight_check_destination,
    reachability,
};
use kestic_core::maintenance::{LockClassification, detect_stale_locks, execute_unlock};
use kestic_core::model::{
    Backup, Destination, DestinationId, DestinationKind, NotificationSettings, Schedule,
};
use kestic_core::mount::{
    MountInspector, SourceCheckResult, check_source_status_with, current_home_dir,
};
use kestic_core::provider::resolve_and_check_in;
use kestic_core::removable::on_connect_cooldown_elapsed;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::run::errors::{destination_transport, run_blocks_schedule};
use kestic_core::run::history::{BackoffKind, PauseState};
use kestic_core::schedule::scheduler::{self, is_pause_active};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::BlockedReason;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

impl DaemonCore {
    /// Clears `BackoffKind::Network` on backups whose destination is currently reachable,
    /// preserving any other backoff reason (such as `BackoffKind::Lock`).
    pub(in crate::service) fn clear_network_backoff_for_reachable_destinations(&mut self) {
        for backup in self.config.backups.clone() {
            let dest_ok = match self.probes.dest_availability.get(&backup.destination_id) {
                Some(d) => d.reachable,
                None => self
                    .config
                    .destinations
                    .iter()
                    .find(|d| d.id == backup.destination_id)
                    .is_some_and(|d| !d.kind.needs_restic_preflight()),
            };
            if !dest_ok {
                continue;
            }
            let mut rs = self.load_backup_runtime_state(&backup.id);
            if rs.backoff_kind == Some(BackoffKind::Network)
                && (rs.backoff_until.is_some() || rs.backoff_attempt > 0)
            {
                scheduler::clear_backup_backoff(&mut rs);
                let _ = self.store_backup_runtime_state(&backup.id, &rs);
            }
        }
    }

    /// Refreshes availability if `force == true` or > 60 s elapsed since last check.
    pub(in crate::service) fn refresh_availability_if_needed(
        &mut self,
        force: bool,
    ) -> AvailabilitySnapshotDto {
        self.refresh_availability_if_needed_inner(force, false)
    }

    pub(in crate::service) fn refresh_availability_if_needed_inner(
        &mut self,
        force: bool,
        allow_arming: bool,
    ) -> AvailabilitySnapshotDto {
        let now = self.clock.now_utc();
        let should_run = self.probes.availability_refresh_due(now, force);

        if should_run {
            let now_unix = now.unix_timestamp();
            let has_local = self
                .config
                .destinations
                .iter()
                .any(|d| matches!(d.kind, DestinationKind::Local { .. }));
            let mounted_drives = has_local
                .then(|| list_removable_drives_optional(&self.monitor_bus))
                .flatten();
            let mut local_probes = Vec::new();
            // A destination that only restic can check is left to the background refresh: restic
            // may take up to 15 s, too long while the daemon state is locked.
            for dest in self
                .config
                .destinations
                .iter()
                .filter(|d| !d.kind.needs_restic_preflight())
            {
                if matches!(dest.kind, DestinationKind::Local { .. }) {
                    let probe = probe_local_destination(
                        dest,
                        mounted_drives.as_deref(),
                        self.mount_inspector.as_ref(),
                        now_unix,
                    );
                    local_probes.push((dest.id.clone(), probe));
                } else {
                    let res =
                        reachability(preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT));
                    let dto = DestinationAvailabilityDto::from_probe(&dest.id, &res, now_unix);
                    self.probes.record_dest_availability(dest.id.clone(), dto);
                }
            }
            let notices = apply_removable_probe_results(self, local_probes, now, allow_arming);
            dispatch_uuid_mismatch_notices(notices, self.config.notifications.clone());

            for backup in &self.config.backups {
                let status = check_source_status_with(
                    backup,
                    current_home_dir().as_deref(),
                    self.mount_inspector.as_ref(),
                );
                self.probes
                    .source_availability
                    .insert(backup.id.clone(), status);
            }
            self.probes.last_availability_check = Some(now);
        }

        self.current_availability_snapshot()
    }

    fn current_availability_snapshot(&self) -> AvailabilitySnapshotDto {
        let backups = self
            .config
            .backups
            .iter()
            .map(|b| self.availability_for_backup(b))
            .collect();
        let destinations = self
            .config
            .destinations
            .iter()
            .map(|d| self.availability_for_destination(d))
            .collect();
        AvailabilitySnapshotDto {
            checked_at_unix: self
                .probes
                .last_availability_check
                .map(time::OffsetDateTime::unix_timestamp),
            backups,
            destinations,
        }
    }

    pub(in crate::service) fn availability_for_destination(
        &self,
        dest: &Destination,
    ) -> DestinationAvailabilityDto {
        self.probes
            .dest_availability
            .get(&dest.id)
            .cloned()
            .unwrap_or_else(|| DestinationAvailabilityDto {
                destination_id: dest.id.as_str().to_string(),
                reachable: true,
                detail: None,
                checked_at_unix: self.clock.now_unix_secs(),
            })
    }

    pub(in crate::service) fn availability_for_backup(
        &self,
        backup: &Backup,
    ) -> BackupAvailabilityDto {
        let source_status = self
            .probes
            .source_availability
            .get(&backup.id)
            .cloned()
            .unwrap_or(SourceCheckResult::Available);
        let source_available = source_status.is_ok();
        let dest_available = self
            .probes
            .dest_availability
            .get(&backup.destination_id)
            .is_none_or(|d| d.reachable);

        if !source_available {
            BackupAvailabilityDto {
                backup_id: backup.id.as_str().to_string(),
                source_available: false,
                destination_available: dest_available,
                available: false,
                blocked_reason: Some(BlockedReason::SourceUnavailable),
                source_status: source_status.status_code(),
            }
        } else if !dest_available {
            BackupAvailabilityDto {
                backup_id: backup.id.as_str().to_string(),
                source_available: true,
                destination_available: false,
                available: false,
                blocked_reason: Some(BlockedReason::DestinationUnreachable),
                source_status: None,
            }
        } else {
            BackupAvailabilityDto {
                backup_id: backup.id.as_str().to_string(),
                source_available: true,
                destination_available: true,
                available: true,
                blocked_reason: None,
                source_status: None,
            }
        }
    }
}

pub(in crate::service) struct DestinationClaimGuard {
    shared: Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
    armed: bool,
}

impl DestinationClaimGuard {
    fn new(shared: Arc<Mutex<DaemonCore>>, dest_id: DestinationId) -> Self {
        Self {
            shared,
            dest_id,
            armed: true,
        }
    }

    pub(in crate::service) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl DaemonCore {
    /// Claims `dest` for a run that is about to start; the claim ends with `release_claim`
    /// or when the returned guard drops.
    pub(in crate::service) fn claim_destination(
        &mut self,
        shared: &Arc<Mutex<DaemonCore>>,
        dest: &Destination,
        is_scheduled: bool,
    ) -> Result<DestinationClaimGuard, KesticServiceErr> {
        self.claim_destination_inner(shared, dest, is_scheduled, false)
    }

    /// Claims `dest` exclusively for a preflight that will enter an exclusive run (e.g.
    /// maintenance, snapshot deletion, adoption); pending restores wait until it ends.
    pub(in crate::service) fn claim_exclusive_destination(
        &mut self,
        shared: &Arc<Mutex<DaemonCore>>,
        dest: &Destination,
        is_scheduled: bool,
    ) -> Result<DestinationClaimGuard, KesticServiceErr> {
        self.claim_destination_inner(shared, dest, is_scheduled, true)
    }

    fn claim_destination_inner(
        &mut self,
        shared: &Arc<Mutex<DaemonCore>>,
        dest: &Destination,
        is_scheduled: bool,
        exclusive: bool,
    ) -> Result<DestinationClaimGuard, KesticServiceErr> {
        if self.stopping() {
            return Err(KesticServiceErr::Internal(STOPPING.to_string()));
        }
        if is_scheduled && self.sleep_in_progress {
            return Err(KesticServiceErr::SleepInProgress);
        }
        if self.is_destination_busy(&dest.id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "another run is already active on destination '{}'",
                dest.name
            )));
        }
        if exclusive {
            self.claims.refuse_while_kit_testing(&dest.id)?;
        }
        self.claims.claiming_destinations.insert(dest.id.clone());
        if exclusive {
            self.claims
                .exclusive_claiming_destinations
                .insert(dest.id.clone());
        }
        Ok(DestinationClaimGuard::new(
            Arc::clone(shared),
            dest.id.clone(),
        ))
    }
}

impl Drop for DestinationClaimGuard {
    fn drop(&mut self) {
        if self.armed {
            let mut guard = self.shared.lock_unpoisoned();
            guard.claims.claiming_destinations.remove(&self.dest_id);
            guard
                .claims
                .exclusive_claiming_destinations
                .remove(&self.dest_id);
        }
    }
}

fn destination_in_use(core: &DaemonCore, dest_id: &DestinationId) -> bool {
    core.claims.destination_in_use(dest_id)
}

struct AvailabilityRefreshPlan {
    destinations: Vec<Destination>,
    backups: Vec<Backup>,
    mount_inspector: Arc<dyn MountInspector>,
    clock: Arc<dyn Clock>,
    deps: ResticDeps,
    monitor_bus: crate::monitors::MonitorBusConfig,
    busy: HashSet<DestinationId>,
    prev_checked: std::collections::HashMap<DestinationId, u64>,
    sync_gen: u64,
    restic_gen: u64,
}

/// Refreshes the availability of all destinations and sources. The destinations only restic can
/// reach (up to 15 s each) are checked afterwards in the background by
/// [`spawn_restic_availability_checks`], so no caller waits for them.
pub(crate) fn refresh_availability_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    force: bool,
) -> AvailabilitySnapshotDto {
    let plan = {
        let mut guard = shared.lock_unpoisoned();
        if guard.stopping() {
            return guard.current_availability_snapshot();
        }
        let now = guard.clock.now_utc();
        if !guard.probes.availability_refresh_due(now, force) {
            return guard.current_availability_snapshot();
        }
        guard.probes.sync_availability_generation += 1;
        let has_restic = guard
            .config
            .destinations
            .iter()
            .any(|d| d.kind.needs_restic_preflight());
        if has_restic {
            guard.probes.restic_availability_generation += 1;
        }
        let sync_gen = guard.probes.sync_availability_generation;
        let restic_gen = guard.probes.restic_availability_generation;
        let busy: HashSet<DestinationId> = guard
            .config
            .destinations
            .iter()
            .filter(|d| destination_in_use(&guard, &d.id))
            .map(|d| d.id.clone())
            .collect();
        let prev_checked: std::collections::HashMap<DestinationId, u64> = guard
            .config
            .destinations
            .iter()
            .map(|d| (d.id.clone(), guard.probes.dest_availability_seq(&d.id)))
            .collect();
        AvailabilityRefreshPlan {
            destinations: guard.config.destinations.clone(),
            backups: guard.config.backups.clone(),
            mount_inspector: Arc::clone(&guard.mount_inspector),
            clock: Arc::clone(&guard.clock),
            deps: guard.restic_deps(),
            monitor_bus: guard.monitor_bus.clone(),
            busy,
            prev_checked,
            sync_gen,
            restic_gen,
        }
    };

    let AvailabilityRefreshPlan {
        destinations,
        backups,
        mount_inspector,
        clock,
        deps,
        monitor_bus,
        busy,
        prev_checked,
        sync_gen,
        restic_gen,
    } = plan;
    // A system restic updated meanwhile may now be recent enough (or an app-managed one gone).
    refresh_restic_probe_unlocked(shared);

    let now = clock.now_utc();
    let now_unix = now.unix_timestamp();
    let home = current_home_dir();
    let has_local = destinations
        .iter()
        .any(|d| matches!(d.kind, DestinationKind::Local { .. }));
    let mounted_drives = has_local
        .then(|| list_removable_drives_optional(&monitor_bus))
        .flatten();
    let mut dest_updates = Vec::with_capacity(destinations.len());
    let mut local_probes = Vec::new();
    let mut restic_checks = Vec::new();
    for dest in &destinations {
        if dest.kind.needs_restic_preflight() {
            // A destination in a run is being written to: restic needs no second connection,
            // and a busy uplink must not make it look unreachable.
            if !busy.contains(&dest.id) {
                let expected_seq = prev_checked.get(&dest.id).copied().unwrap_or(0);
                restic_checks.push((dest.clone(), expected_seq));
            }
            continue;
        }
        if matches!(dest.kind, DestinationKind::Local { .. }) {
            let probe = probe_local_destination(
                dest,
                mounted_drives.as_deref(),
                mount_inspector.as_ref(),
                now_unix,
            );
            local_probes.push((dest.clone(), probe));
        } else {
            let res = reachability(preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT));
            let dto = DestinationAvailabilityDto::from_probe(&dest.id, &res, now_unix);
            dest_updates.push((dest.id.clone(), dto));
        }
    }

    let mut source_updates = Vec::with_capacity(backups.len());
    for backup in &backups {
        let status = check_source_status_bounded(backup, home.as_deref(), &mount_inspector);
        source_updates.push((backup.id.clone(), status));
    }

    let (snapshot, notices, notif_settings) = {
        let mut guard = shared.lock_unpoisoned();
        if guard.stopping() {
            return guard.current_availability_snapshot();
        }
        let mut notices = Vec::new();
        if guard.probes.sync_availability_generation == sync_gen {
            for (id, dto) in dest_updates {
                if !destination_in_use(&guard, &id) {
                    guard.probes.record_dest_availability(id, dto);
                }
            }
            let eligible_local: Vec<_> = local_probes
                .into_iter()
                .filter(|(snap_dest, _)| {
                    let expected_seq = prev_checked.get(&snap_dest.id).copied().unwrap_or(0);
                    let still_current = guard
                        .config
                        .destinations
                        .iter()
                        .any(|d| d.id == snap_dest.id && d == snap_dest);
                    still_current
                        && !destination_in_use(&guard, &snap_dest.id)
                        && guard.probes.dest_availability_seq(&snap_dest.id) == expected_seq
                })
                .map(|(snap_dest, probe)| (snap_dest.id, probe))
                .collect();
            notices = apply_removable_probe_results(&mut guard, eligible_local, now, true);
            for (id, status) in source_updates {
                guard.probes.source_availability.insert(id, status);
            }
            guard.probes.last_availability_check = Some(now);
            guard.clear_network_backoff_for_reachable_destinations();
        }
        let snapshot = guard.current_availability_snapshot();
        let notif_settings = guard.config.notifications.clone();
        if !restic_checks.is_empty() && guard.probes.restic_availability_generation == restic_gen {
            if guard.probes.restic_availability_in_flight {
                guard.probes.restic_availability_rerun = true;
            } else {
                guard.probes.restic_availability_in_flight = true;
                drop(guard);
                spawn_restic_availability_checks(shared, restic_checks, deps, restic_gen);
                dispatch_uuid_mismatch_notices(notices, notif_settings);
                return snapshot;
            }
        }
        (snapshot, notices, notif_settings)
    };
    dispatch_uuid_mismatch_notices(notices, notif_settings);
    snapshot
}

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

/// Applies local/removable destination probe results under the `DaemonCore` lock, handling
/// mountpoint shifts, UUID mismatch tracking, `last_connected_at`, and edge-triggered `OnConnect`
/// arming (`disconnected -> connected` only when `allow_arming` is true).
pub(in crate::service) fn apply_removable_probe_results(
    guard: &mut DaemonCore,
    probes: Vec<(DestinationId, LocalDestinationProbe)>,
    now: time::OffsetDateTime,
    allow_arming: bool,
) -> Vec<UuidMismatchNotice> {
    let mut notices = Vec::new();
    let global_pause = guard.global_pause_cached();

    for (dest_id, probe) in probes {
        let Some(dest_idx) = guard
            .config
            .destinations
            .iter()
            .position(|d| d.id == dest_id)
        else {
            continue;
        };
        let was_connected = guard.probes.removable_connected.get(&dest_id).copied();
        let was_mismatch = guard.probes.dest_uuid_mismatch.contains(&dest_id);

        guard
            .probes
            .record_dest_availability(dest_id.clone(), probe.availability.clone());
        guard
            .probes
            .removable_connected
            .insert(dest_id.clone(), probe.connected);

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

    notices
}

/// Probes a UUID-tracked removable destination before a backup or maintenance run, following a
/// shifted mountpoint on `dest.kind` when it does not duplicate another configured destination.
/// Applies a detected mountpoint shift to `dest.kind`, or marks `probe` unreachable/disconnected
/// if the shifted path collides with another configured destination.
fn apply_shift_collision_check(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    mut probe: LocalDestinationProbe,
) -> LocalDestinationProbe {
    if let Some(new_path) = &probe.shifted_path {
        let candidate = DestinationKind::Local {
            path: new_path.clone(),
        };
        let dup = shared
            .lock_unpoisoned()
            .config
            .find_duplicate_destination_with(&candidate, Some(&dest.id), canonicalize_local_path)
            .is_some();
        if dup {
            probe.availability.reachable = false;
            probe.availability.detail =
                Some("removable destination mountpoint conflicts with another destination".into());
            probe.connected = false;
            probe.shifted_path = None;
        } else {
            dest.kind = candidate;
        }
    }
    probe
}

pub(in crate::service) fn probe_removable_for_run(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    now_unix: i64,
) -> Option<LocalDestinationProbe> {
    dest.fs_uuid.as_ref()?;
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

fn apply_shifted_or_relabeled_dest(
    guard: &mut DaemonCore,
    dest_id: &DestinationId,
    dest_idx: usize,
    shifted_path: Option<std::path::PathBuf>,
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
            guard.ephemeral.armed_on_connect.insert(backup.id.clone());
        }
    }
    guard.clear_network_backoff_for_reachable_destinations();
}

fn disarm_on_disconnect(guard: &mut DaemonCore, dest_id: &DestinationId) {
    let backups: Vec<_> = guard
        .config
        .backups
        .iter()
        .filter(|b| b.destination_id == *dest_id)
        .map(|b| {
            (
                b.id.clone(),
                matches!(b.schedule, Schedule::OnConnect { .. }),
            )
        })
        .collect();
    for (bid, is_on_connect) in backups {
        guard.ephemeral.armed_on_connect.remove(&bid);
        if is_on_connect {
            let _ = guard.delete_pending_runs_cached(&bid);
            guard.ephemeral.remove_queued_backup(&bid);
        }
    }
}

/// Maximum number of background restic availability probes running concurrently.
const MAX_CONCURRENT_AVAILABILITY_PROBES: usize = 4;

/// Checks `destinations` with `restic cat config` on background threads (bounded by
/// [`MAX_CONCURRENT_AVAILABILITY_PROBES`]) without running `ssh-keyscan`, then stores their
/// availability and publishes the state.
fn spawn_restic_availability_checks(
    shared: &Arc<Mutex<DaemonCore>>,
    destinations: Vec<(Destination, u64)>,
    deps: ResticDeps,
    my_gen: u64,
) {
    let shared = Arc::clone(shared);
    thread::spawn(move || {
        let mut run_lease = ResticBinaryGate::global().read();
        // Without a usable restic the destinations keep their last status.
        let resolved =
            resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref()).ok();
        if let Some(restic) = &resolved {
            run_lease.bind(&restic.binary);
        }
        if let Some(restic) = resolved.as_ref() {
            let worker_count = destinations.len().min(MAX_CONCURRENT_AVAILABILITY_PROBES);
            let next_idx = AtomicUsize::new(0);
            thread::scope(|scope| {
                for _ in 0..worker_count {
                    let next_idx = &next_idx;
                    let destinations = &destinations;
                    let deps = &deps;
                    let shared = &shared;
                    scope.spawn(move || {
                        while let Some((dest, expected_seq)) = {
                            let i = next_idx.fetch_add(1, Ordering::Relaxed);
                            destinations.get(i)
                        } {
                            let res = reachability(preflight_availability_with_restic(
                                dest,
                                &deps.runtime(restic),
                            ));
                            let checked_at = deps.clock.now_utc().unix_timestamp();
                            let dto =
                                DestinationAvailabilityDto::from_probe(&dest.id, &res, checked_at);
                            let mut guard = shared.lock_unpoisoned();
                            let still_current = guard
                                .config
                                .destinations
                                .iter()
                                .any(|d| d.id == dest.id && d == dest);
                            let current_seq = guard.probes.dest_availability_seq(&dest.id);
                            // A run that started meanwhile or finished after the probe started
                            // updated `dest_availability`; do not overwrite it with a stale probe.
                            if guard.probes.restic_availability_generation == my_gen
                                && still_current
                                && !destination_in_use(&guard, &dest.id)
                                && current_seq == *expected_seq
                            {
                                guard.probes.record_dest_availability(dest.id.clone(), dto);
                            }
                        }
                    });
                }
            });
        }
        drop(run_lease);
        let publication = {
            let mut guard = shared.lock_unpoisoned();
            if guard.stopping() {
                guard.probes.restic_availability_in_flight = false;
                guard.probes.restic_availability_rerun = false;
                return;
            }
            if guard.probes.restic_availability_rerun
                || guard.probes.restic_availability_generation != my_gen
            {
                guard.probes.restic_availability_rerun = false;
                let next_gen = guard.probes.restic_availability_generation;
                let next_checks: Vec<(Destination, u64)> = guard
                    .config
                    .destinations
                    .iter()
                    .filter(|d| {
                        d.kind.needs_restic_preflight() && !destination_in_use(&guard, &d.id)
                    })
                    .map(|d| (d.clone(), guard.probes.dest_availability_seq(&d.id)))
                    .collect();
                if !next_checks.is_empty() {
                    let next_deps = guard.restic_deps();
                    drop(guard);
                    spawn_restic_availability_checks(&shared, next_checks, next_deps, next_gen);
                    return;
                }
                guard.probes.restic_availability_in_flight = false;
            } else {
                guard.probes.restic_availability_in_flight = false;
                guard.clear_network_backoff_for_reachable_destinations();
            }
            guard.state_publication()
        };
        publication.publish();
    });
}

/// A background availability probe running longer than this is treated as hung (e.g. a local
/// destination on a stale NFS mount blocking `stat`) and no longer blocks new probes.
const AVAILABILITY_PROBE_STALE_SECS: i64 = 120;

/// Upper bound for one source check (`stat` / mountinfo) on a start path; a source that does
/// not answer in time (hung mount) counts as unavailable instead of blocking forever.
const SOURCE_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// [`check_source_status_with`] bounded by [`SOURCE_CHECK_TIMEOUT`] (the check runs on a helper
/// thread; on timeout the source is reported unavailable and the helper is left behind).
pub(in crate::service) fn check_source_status_bounded(
    backup: &Backup,
    home: Option<&Path>,
    inspector: &Arc<dyn MountInspector>,
) -> SourceCheckResult {
    let (tx, rx) = mpsc::channel();
    let backup_bg = backup.clone();
    let home_bg = home.map(Path::to_path_buf);
    let inspector_bg = Arc::clone(inspector);
    thread::spawn(move || {
        let status =
            check_source_status_with(&backup_bg, home_bg.as_deref(), inspector_bg.as_ref());
        // The receiver is gone after a timeout; nothing left to report then.
        let _ = tx.send(status);
    });
    rx.recv_timeout(SOURCE_CHECK_TIMEOUT).unwrap_or_else(|_| {
        SourceCheckResult::PathMissing(backup.source.path.display().to_string())
    })
}

pub(crate) fn trigger_background_availability_probe(shared: Arc<Mutex<DaemonCore>>) {
    let generation = {
        let mut guard = shared.lock_unpoisoned();
        if guard.stopping() {
            return;
        }
        let now = guard.clock.now_utc();
        let ttl_elapsed = match guard.probes.last_availability_check {
            None => true,
            Some(prev) => (now - prev) > time::Duration::seconds(AVAILABILITY_CACHE_TTL_SECS),
        };
        let fresh_in_flight = guard.probes.availability_probe_in_flight
            && guard
                .probes
                .availability_probe_started_at
                .is_some_and(|t| now - t < time::Duration::seconds(AVAILABILITY_PROBE_STALE_SECS));
        if !ttl_elapsed || fresh_in_flight {
            return;
        }
        guard.probes.availability_probe_in_flight = true;
        guard.probes.availability_probe_started_at = Some(now);
        guard.probes.availability_probe_generation =
            guard.probes.availability_probe_generation.wrapping_add(1);
        guard.probes.availability_probe_generation
    };

    thread::spawn(move || {
        let _ = refresh_availability_unlocked(&shared, false);
        let publication = {
            let mut guard = shared.lock_unpoisoned();
            if guard.probes.availability_probe_generation == generation {
                guard.probes.availability_probe_in_flight = false;
                guard.probes.availability_probe_started_at = None;
            }
            if guard.stopping() {
                return;
            }
            guard.state_publication()
        };
        publication.publish();
    });
}

/// A background source probe running longer than this is treated as hung (e.g. a stale NFS
/// mount blocking `stat`) and replaced by a fresh probe; the late result is discarded.
const SOURCE_PROBE_STALE_SECS: i64 = 120;

pub(in crate::service) fn trigger_background_source_probe(shared: Arc<Mutex<DaemonCore>>) {
    let (backups, mount_inspector, generation) = {
        let mut guard = shared.lock_unpoisoned();
        if guard.stopping() {
            return;
        }
        let now = guard.clock.now_utc();
        let fresh_in_flight = guard.probes.source_probe_in_flight
            && guard
                .probes
                .source_probe_started_at
                .is_some_and(|t| now - t < time::Duration::seconds(SOURCE_PROBE_STALE_SECS));
        if fresh_in_flight {
            return;
        }
        guard.probes.source_probe_in_flight = true;
        guard.probes.source_probe_started_at = Some(now);
        guard.probes.source_probe_generation = guard.probes.source_probe_generation.wrapping_add(1);
        (
            guard.config.backups.clone(),
            Arc::clone(&guard.mount_inspector),
            guard.probes.source_probe_generation,
        )
    };

    thread::spawn(move || {
        let home = current_home_dir();
        let mut updates = Vec::with_capacity(backups.len());
        for backup in &backups {
            let status =
                check_source_status_with(backup, home.as_deref(), mount_inspector.as_ref());
            updates.push((backup.id.clone(), status));
        }

        let changed_conn = {
            let mut guard = shared.lock_unpoisoned();
            if guard.probes.source_probe_generation != generation {
                // Superseded after being considered hung: a newer probe owns the state.
                return;
            }
            guard.probes.source_probe_in_flight = false;
            guard.probes.source_probe_started_at = None;
            if guard.stopping() {
                return;
            }
            let mut any_changed = false;
            for (bid, status) in updates {
                if guard.probes.source_availability.get(&bid) != Some(&status) {
                    any_changed = true;
                }
                guard.probes.source_availability.insert(bid, status);
            }
            if any_changed {
                let state_dto = guard.push_tray_state();
                guard.conn.clone().map(|c| (c, state_dto))
            } else {
                None
            }
        };
        if let Some((conn, state_dto)) = changed_conn {
            emit_status_changed(&conn, &state_dto);
        }
    });
}

pub(crate) fn drain_queued_backups_async(shared: &Arc<Mutex<DaemonCore>>) {
    loop {
        let next_backup_id = {
            let mut guard = shared.lock_unpoisoned();
            if guard.sleep_in_progress
                || guard.stopping()
                || guard.ephemeral.queued_backups.is_empty()
            {
                None
            } else {
                let mut picked_idx = None;
                for (idx, bid) in guard.ephemeral.queued_backups.iter().enumerate() {
                    if let Some(backup) = guard.config.backup(bid) {
                        if !guard.is_destination_busy(&backup.destination_id) {
                            picked_idx = Some(idx);
                            break;
                        }
                    } else {
                        picked_idx = Some(idx);
                        break;
                    }
                }
                picked_idx.and_then(|idx| guard.ephemeral.queued_backups.remove(idx))
            }
        };

        let Some(bid) = next_backup_id else {
            break;
        };

        let still_configured = {
            let guard = shared.lock_unpoisoned();
            guard.config.backup(&bid).is_some()
        };
        if !still_configured {
            continue;
        }

        if let Err(KesticServiceErr::AlreadyRunning(_)) = start_backup_async(shared, bid.as_str()) {
            // Lost the race for the destination (another start claimed it after the pick):
            // keep the backup queued; the finishing run drains the queue again.
            let mut guard = shared.lock_unpoisoned();
            if !guard.ephemeral.queued_backups.contains(&bid) && guard.config.backup(&bid).is_some()
            {
                guard.ephemeral.queued_backups.push_front(bid);
            }
            break;
        }
    }
}

/// Unlocks stale local locks on a destination repository without holding `DaemonCore` lock.
pub(crate) fn unlock_destination_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<u32, KesticServiceErr> {
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;

    let (dest, deps, mut claim_guard) = {
        let mut guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if dest.read_only {
            return Err(KesticServiceErr::ReadOnlyDestination(
                dest.id.as_str().to_string(),
            ));
        }

        if guard.is_destination_busy(&dest.id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "another run is already active on destination '{}'",
                dest.name
            )));
        }
        guard.refuse_while_meta(&dest)?;
        guard.claims.refuse_while_mounted(&dest.id)?;
        guard.refuse_while_key_flow(&dest.id)?;
        guard.claims.refuse_while_kit_testing(&dest.id)?;

        guard.claims.claiming_destinations.insert(d_id.clone());
        guard
            .claims
            .exclusive_claiming_destinations
            .insert(d_id.clone());
        (
            dest,
            guard.restic_deps(),
            DestinationClaimGuard::new(Arc::clone(shared), d_id.clone()),
        )
    };

    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let resolved_bin = probe_for_run(
        &deps.provider,
        deps.secret_store.as_ref(),
        deps.program_search_path.as_deref(),
    )
    .1?;
    run_lease.bind(&resolved_bin.binary);
    let runtime = deps.runtime(&resolved_bin);

    let classification = detect_stale_locks(&dest, &runtime, &[]).map_err(|err| match err {
        BackupRunError::Destination(d) => map_destination_err(d),
        other => KesticServiceErr::Internal(other.to_string()),
    })?;

    if !classification.active_local_locks.is_empty()
        || !classification.foreign_host_locks.is_empty()
    {
        release_unlock_claim(shared, &d_id, &mut claim_guard);
        return Err(KesticServiceErr::LockInUse(
            "repository lock belongs to an active or remote process".to_string(),
        ));
    }

    if !classification.has_stale_local_lock {
        release_unlock_claim(shared, &d_id, &mut claim_guard);
        return Ok(0);
    }

    let stale_count = u32::try_from(classification.stale_lock_ids.len()).unwrap_or(u32::MAX);
    let res = execute_unlock(&dest, &runtime, &[]).map_err(|err| match err {
        BackupRunError::Destination(d) => map_destination_err(d),
        other => KesticServiceErr::Internal(other.to_string()),
    })?;
    if res.exit_code != 0 {
        return Err(KesticServiceErr::Internal(
            res.presentation.detail_or_summary(),
        ));
    }

    release_unlock_claim(shared, &d_id, &mut claim_guard);
    Ok(stale_count)
}

fn release_unlock_claim(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    claim_guard: &mut DestinationClaimGuard,
) {
    {
        let mut guard = shared.lock_unpoisoned();
        guard.caches.dest_stale_locks.insert(d_id.clone(), 0);
        guard.release_claim(d_id, claim_guard);
    }
    drain_queued_backups_async(shared);
}

pub(in crate::service) fn unlockable_stale_lock_count(cls: &LockClassification) -> usize {
    if cls.has_stale_local_lock
        && cls.foreign_host_locks.is_empty()
        && cls.active_local_locks.is_empty()
    {
        cls.stale_lock_ids.len()
    } else {
        0
    }
}

/// Safely unmounts and powers off / ejects a removable destination via UDisks2.
pub(crate) fn eject_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<crate::dbus_api::EjectDestinationResultDto, KesticServiceErr> {
    use crate::dbus_api::EjectDestinationResultDto;
    use crate::removable_drives::{EjectError, eject_removable_destination};
    use crate::service::error::parse_destination_id;
    use crate::service::restore::runner::start_pending_restores;
    use kestic_core::model::BackupId;

    let d_id = parse_destination_id(destination_id)?;
    let (dest, monitor_bus, mut claim_guard) = {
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
        let has_queued = guard.ephemeral.queued_backups.iter().any(|bid| {
            guard
                .config
                .backup(bid)
                .is_some_and(|b| b.destination_id == d_id)
        });
        if guard.claims.has_any_activity(&d_id) || has_queued {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "destination '{}' is currently busy",
                dest.name
            )));
        }
        let claim_guard = guard.claim_exclusive_destination(shared, &dest, false)?;
        (dest, guard.monitor_bus.clone(), claim_guard)
    };

    let attempt = eject_removable_destination(&dest, &monitor_bus);
    let outcome = attempt.result.map_err(|err| match err {
        EjectError::Busy(m) => KesticServiceErr::DriveBusy(m),
        EjectError::Unreachable(m) => KesticServiceErr::DestinationUnreachable(m),
        EjectError::Failed(m) => KesticServiceErr::Internal(m),
    });

    // Release EjectDestination's own claim and clear removable state atomically in one lock
    // acquisition whenever the filesystem was unmounted (even if a later Lock/PowerOff failed).
    let status_update = {
        let mut guard = shared.lock_unpoisoned();
        guard.release_claim(&d_id, &mut claim_guard);
        if attempt.unmounted {
            let now = guard.clock.now_utc();
            guard.probes.removable_connected.insert(d_id.clone(), false);
            guard.probes.dest_uuid_mismatch.remove(&d_id);
            guard.probes.record_dest_availability(
                d_id.clone(),
                DestinationAvailabilityDto {
                    destination_id: d_id.as_str().to_string(),
                    reachable: false,
                    detail: Some("removable drive not connected".to_string()),
                    checked_at_unix: now.unix_timestamp(),
                },
            );
            let mut ds = guard.load_destination_maintenance_state(&d_id);
            ds.last_connected_at = Some(now);
            let _ = guard.store_destination_maintenance_state(&d_id, &ds);
            let backup_ids: Vec<BackupId> = guard
                .config
                .backups
                .iter()
                .filter(|b| b.destination_id == d_id)
                .map(|b| b.id.clone())
                .collect();
            for bid in backup_ids {
                guard.ephemeral.armed_on_connect.remove(&bid);
            }
            guard.ephemeral.pending_removable_safe_notice.remove(&d_id);
            Some((guard.push_tray_state(), guard.conn.clone()))
        } else {
            None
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

    if outcome.is_err() {
        start_pending_restores(shared, &d_id);
        drain_queued_backups_async(shared);
    }

    outcome.map(|o| EjectDestinationResultDto { outcome: o })
}

/// Emits `RemovableBackupFinished` when a removable destination has a pending completion notice
/// and no active/queued/armed backup, follow-up metadata work, or due maintenance remains.
pub(in crate::service) fn maybe_emit_removable_safe_notice(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
) {
    use crate::notifications::{KesticEvent, NotificationAction, send_configured_notification};
    use crate::removable_drives::is_destination_mounted_in_udisks2;
    use crate::service::schedule::is_destination_maintenance_due;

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
                    || guard.ephemeral.armed_on_connect.contains(&b.id))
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
        let has_pending_meta =
            guard.has_pending_meta_for_destination(dest_id, global_pause.as_ref(), now);
        if has_pending_meta {
            return;
        }
        if !guard.scheduled_probe_blocked(now)
            && is_destination_maintenance_due(&mut guard, &dest, now)
        {
            return;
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
    use crate::service::state::DaemonRunConfig;

    /// AC-M1-12-3: once `shutdown_flag` is set, background probe helpers and
    /// `refresh_availability_unlocked` bail early without mutating availability or setting
    /// `*_in_flight`.
    #[test]
    fn ac_m1_12_3_probes_bail_early_when_stopping() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            ..Default::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("daemon core");
        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: dir.path().join("repo"),
            },
        )
        .expect("dest");
        core.config.destinations.push(dest.clone());
        core.shutdown_flag.store(true, Ordering::SeqCst);
        let shared = Arc::new(Mutex::new(core));
        let (before_snap, before_last_check, before_dest_avail) = {
            let guard = shared.lock_unpoisoned();
            (
                guard.current_availability_snapshot(),
                guard.probes.last_availability_check,
                guard.probes.dest_availability.get(&dest.id).cloned(),
            )
        };

        let snap = refresh_availability_unlocked(&shared, true);
        assert_eq!(snap, before_snap);
        trigger_background_availability_probe(Arc::clone(&shared));
        trigger_background_source_probe(Arc::clone(&shared));

        let guard = shared.lock_unpoisoned();
        assert!(!guard.probes.availability_probe_in_flight);
        assert!(!guard.probes.source_probe_in_flight);
        assert!(!guard.probes.restic_availability_in_flight);
        assert_eq!(guard.probes.last_availability_check, before_last_check);
        assert_eq!(
            guard.probes.dest_availability.get(&dest.id).cloned(),
            before_dest_avail
        );
    }

    /// AC-M9-706-3: when a removable destination shifts to a path already claimed by another
    /// configured destination, `probe_removable_for_run` marks it unreachable/disconnected instead
    /// of reporting `reachable == true` on the stale path.
    #[test]
    fn ac_m9_706_3_probe_removable_for_run_refuses_duplicate_shift_collision() {
        use crate::removable_drives::LocalDestinationProbe;

        let dir = tempfile::tempdir().expect("tempdir");
        let old_path = dir.path().join("media/Drive/repo");
        let shifted_path = dir.path().join("media/Drive1/repo");
        std::fs::create_dir_all(&old_path).expect("mkdir old");
        std::fs::create_dir_all(&shifted_path).expect("mkdir shifted");

        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            ..Default::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("daemon core");
        let mut usb = Destination::new(
            "USB",
            DestinationKind::Local {
                path: old_path.clone(),
            },
        )
        .expect("usb");
        usb.is_removable = true;
        usb.fs_uuid = Some("uuid-collide".to_string());
        let other = Destination::new(
            "Other",
            DestinationKind::Local {
                path: shifted_path.clone(),
            },
        )
        .expect("other");
        core.config.destinations.push(usb.clone());
        core.config.destinations.push(other);
        let shared = Arc::new(Mutex::new(core));

        let probe = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: usb.id.as_str().to_string(),
                reachable: true,
                detail: None,
                checked_at_unix: 1,
            },
            is_removable: true,
            connected: true,
            uuid_mismatch: None,
            shifted_path: Some(shifted_path),
            refreshed_label: None,
        };
        let out = apply_shift_collision_check(&shared, &mut usb, probe);
        assert!(!out.availability.reachable);
        assert!(!out.connected);
        assert!(out.shifted_path.is_none());
        assert_eq!(usb.kind, DestinationKind::Local { path: old_path });
    }
}
