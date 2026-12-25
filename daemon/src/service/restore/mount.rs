// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only FUSE mounting via `restic mount` (`MountDestination` / `UnmountDestination`).

use crate::dbus_api::{ActiveMountDto, MountDestinationResultDto};
use crate::removable_drives::RemovableDirGuard;
use crate::service::error::{KesticServiceErr, parse_destination_id};
use crate::service::removable::{
    maybe_emit_removable_safe_notice, probe_and_apply_removable_if_tracked,
    trigger_pending_removable_reprobe,
};
use crate::service::state::summary::StatePublication;
use crate::service::state::{DaemonCore, resolve_restic_recording_probe};
use kestic_core::model::DestinationId;
use kestic_core::restic::ResticFailureKind;
use kestic_core::restore::mount::{
    MountError, MountedHandle, build_mount_command_spec, cleanup_orphaned_mountpoints,
    ensure_mount_point, resolve_open_path,
};
use kestic_core::snapshot::short_id;
use kestic_core::sync::LockUnpoisoned;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

/// Active FUSE mount held by the daemon.
pub(in crate::service) struct ActiveMountEntry {
    pub(in crate::service) destination_id: DestinationId,
    pub(in crate::service) destination_name: String,
    pub(in crate::service) mount_point: PathBuf,
    pub(in crate::service) open_path: PathBuf,
    pub(in crate::service) snapshot_id: Option<String>,
    pub(in crate::service) snapshot_short_id: Option<String>,
    pub(in crate::service) mounted_at_unix: i64,
    pub(in crate::service) handle: Box<dyn MountedHandle>,
    pub(in crate::service) dead_reap_busy: bool,
    pub(in crate::service) _dir_guard: RemovableDirGuard,
}

impl ActiveMountEntry {
    pub(in crate::service) fn to_dto(&self) -> ActiveMountDto {
        ActiveMountDto {
            destination_id: self.destination_id.to_string(),
            destination_name: self.destination_name.clone(),
            mount_point: self.mount_point.to_string_lossy().into_owned(),
            open_path: self.open_path.to_string_lossy().into_owned(),
            snapshot_id: self.snapshot_id.clone(),
            snapshot_short_id: self.snapshot_short_id.clone(),
            backup_id: None,
            backup_name: None,
            mounted_at_unix: self.mounted_at_unix,
        }
    }
}

struct MountingGuard {
    shared: Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
    active: bool,
}

impl MountingGuard {
    fn new(shared: Arc<Mutex<DaemonCore>>, dest_id: DestinationId) -> Self {
        Self {
            shared,
            dest_id,
            active: true,
        }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for MountingGuard {
    fn drop(&mut self) {
        if self.active {
            let stopping = {
                let mut guard = self.shared.lock_unpoisoned();
                guard.claims.mounting_destinations.remove(&self.dest_id);
                guard.stopping()
            };
            if !stopping {
                maybe_emit_removable_safe_notice(&self.shared, &self.dest_id);
                trigger_pending_removable_reprobe(&self.shared, &self.dest_id);
            }
        }
    }
}

fn validate_snapshot_id(raw: &str) -> Result<Option<String>, KesticServiceErr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() < 8 || trimmed.len() > 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(KesticServiceErr::InvalidInput(format!(
            "invalid snapshot id '{trimmed}'"
        )));
    }
    Ok(Some(trimmed.to_ascii_lowercase()))
}

fn map_mount_error(err: MountError) -> KesticServiceErr {
    match err {
        MountError::FuseUnavailable(msg) => KesticServiceErr::FuseUnavailable(msg),
        MountError::SecretStoreLocked(msg) => KesticServiceErr::SecretStoreLocked(msg),
        MountError::RuntimeDirUnusable(msg) | MountError::InvalidInput(msg) => {
            KesticServiceErr::InvalidInput(msg)
        }
        MountError::ResticFailed { kind, detail } => match kind {
            ResticFailureKind::WrongPassword => KesticServiceErr::WrongPassword(detail),
            ResticFailureKind::BackendAuthFailed => KesticServiceErr::AuthFailed(detail),
            ResticFailureKind::DestinationUnreachable
            | ResticFailureKind::DnsResolutionFailed
            | ResticFailureKind::CertificateUntrusted
            | ResticFailureKind::RepositoryMissing => {
                KesticServiceErr::DestinationUnreachable(detail)
            }
            ResticFailureKind::RepositoryLocked => KesticServiceErr::AlreadyRunning(detail),
            ResticFailureKind::HostKeyUnknown => KesticServiceErr::HostKeyUnknown(detail),
            ResticFailureKind::HostKeyChanged => KesticServiceErr::HostKeyChanged(detail),
            _ => KesticServiceErr::Internal(detail),
        },
        MountError::Busy(msg) => KesticServiceErr::MountBusy(msg),
        MountError::Io(msg) => KesticServiceErr::Internal(msg),
    }
}

fn try_reuse_or_clear_stale_mount(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
    snapshot_id: &Option<String>,
) -> Result<Option<MountDestinationResultDto>, KesticServiceErr> {
    let alive_mount: Option<(PathBuf, MountingGuard)> = {
        let mut guard = shared.lock_unpoisoned();
        if let Some(mp) = guard
            .active_mounts
            .get_mut(dest_id)
            .and_then(|e| e.handle.is_alive().then(|| e.mount_point.clone()))
        {
            if guard.claims.mounting_destinations.contains(dest_id) {
                return Err(KesticServiceErr::AlreadyRunning(format!(
                    "destination {dest_id} is currently mounting or unmounting"
                )));
            }
            guard.claims.mounting_destinations.insert(dest_id.clone());
            Some((mp, MountingGuard::new(shared.clone(), dest_id.clone())))
        } else {
            None
        }
    };
    if let Some((mount_point, mut reuse_guard)) = alive_mount {
        // Resolve FUSE path outside DaemonCore mutex so slow FUSE never stalls the daemon.
        let open_path = resolve_open_path(&mount_point, snapshot_id.as_deref());
        let banner_open_path = resolve_open_path(&mount_point, None);
        let mut guard = shared.lock_unpoisoned();
        guard.claims.mounting_destinations.remove(dest_id);
        reuse_guard.disarm();
        if let Some(existing) = guard.active_mounts.get_mut(dest_id) {
            existing.open_path = banner_open_path;
            existing.snapshot_short_id = snapshot_id.as_deref().map(|id| short_id(id).to_string());
            existing.snapshot_id = snapshot_id.clone();
            let result = MountDestinationResultDto {
                destination_id: dest_id.to_string(),
                mount_point: existing.mount_point.to_string_lossy().into_owned(),
                open_path: open_path.to_string_lossy().into_owned(),
            };
            let publication = guard.state_publication();
            drop(guard);
            publication.publish();
            return Ok(Some(result));
        }
    }

    let stale_entry: Option<(ActiveMountEntry, MountingGuard)> = {
        let mut guard = shared.lock_unpoisoned();
        if guard
            .active_mounts
            .get_mut(dest_id)
            .is_some_and(|e| !e.handle.is_alive())
        {
            if guard.claims.mounting_destinations.contains(dest_id) {
                return Err(KesticServiceErr::AlreadyRunning(format!(
                    "destination {dest_id} is busy"
                )));
            }
            guard.claims.mounting_destinations.insert(dest_id.clone());
            guard.claims.mounted_destinations.remove(dest_id);
            guard
                .active_mounts
                .remove(dest_id)
                .map(|entry| (entry, MountingGuard::new(shared.clone(), dest_id.clone())))
        } else {
            None
        }
    };
    if let Some((mut dead, mut stale_guard)) = stale_entry {
        let unmount_res = dead.handle.unmount();
        let publication = finish_unmount_attempt(
            shared,
            dest_id,
            dead,
            &mut stale_guard,
            unmount_res,
            true,
            false,
        )?;
        publication.publish();
        maybe_emit_removable_safe_notice(shared, dest_id);
        trigger_pending_removable_reprobe(shared, dest_id);
    }
    Ok(None)
}

/// Completes a mount-removal attempt for `dest_id`: on failure while running, restores the entry
/// into `active_mounts`; on failure during shutdown, performs a lazy `unmount_for_shutdown()`
/// while keeping `mounting_destinations` held; on success, clears claims and returns a state
/// publication.
fn finish_unmount_attempt(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
    mut entry: ActiveMountEntry,
    mounting_guard: &mut MountingGuard,
    unmount_res: Result<(), MountError>,
    reinsert_mounted_claim_on_err: bool,
    remove_mounted_claim_on_ok: bool,
) -> Result<StatePublication, KesticServiceErr> {
    if let Err(err) = unmount_res {
        let mut guard = shared.lock_unpoisoned();
        guard.unmounting_mounts.remove(dest_id);
        if !guard.shutdown_flag.load(Ordering::Acquire) {
            guard.claims.mounting_destinations.remove(dest_id);
            mounting_guard.disarm();
            if reinsert_mounted_claim_on_err {
                guard.claims.mounted_destinations.insert(dest_id.clone());
            }
            guard.active_mounts.insert(dest_id.clone(), entry);
            let publication = guard.state_publication();
            drop(guard);
            publication.publish();
        } else {
            // Keep mounting_destinations held until unmount_for_shutdown() completes and the
            // open directory guard is dropped so daemon shutdown does not exit early.
            drop(guard);
            let _ = entry.handle.unmount_for_shutdown();
            drop(entry);
            shared
                .lock_unpoisoned()
                .claims
                .mounting_destinations
                .remove(dest_id);
            mounting_guard.disarm();
        }
        return Err(map_mount_error(err));
    }
    // Drop entry (closing its open RemovableDirGuard) strictly before releasing claims.
    drop(entry);
    let mut guard = shared.lock_unpoisoned();
    guard.unmounting_mounts.remove(dest_id);
    guard.claims.mounting_destinations.remove(dest_id);
    mounting_guard.disarm();
    if remove_mounted_claim_on_ok {
        guard.claims.mounted_destinations.remove(dest_id);
    }
    Ok(guard.state_publication())
}

/// Mounts a destination repository read-only via `restic mount` and returns the mountpoint and
/// folder path to open.
pub(crate) fn mount_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id_raw: &str,
    snapshot_id_raw: &str,
) -> Result<MountDestinationResultDto, KesticServiceErr> {
    let dest_id = parse_destination_id(dest_id_raw)?;
    let snapshot_id = validate_snapshot_id(snapshot_id_raw)?;

    if let Some(reused) = try_reuse_or_clear_stale_mount(shared, &dest_id, &snapshot_id)? {
        return Ok(reused);
    }

    let (mut dest, deps, runtime_dir, driver, secret_store, clock, shutdown_flag) = {
        let mut guard = shared.lock_unpoisoned();
        if guard.shutdown_flag.load(Ordering::Acquire) {
            return Err(KesticServiceErr::Internal("daemon is stopping".to_string()));
        }
        let dest = guard
            .config
            .destination(&dest_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(dest_id_raw.to_string()))?;

        if guard.claims.is_busy_for_mount(&dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "destination {dest_id} is busy"
            )));
        }

        let driver = guard.mount_driver.clone();
        driver.check_fuse_available().map_err(map_mount_error)?;
        let deps = guard.restic_deps();
        guard.claims.mounting_destinations.insert(dest_id.clone());
        (
            dest,
            deps,
            guard.runtime_dir.clone(),
            driver,
            guard.secret_store.clone(),
            guard.clock.clone(),
            guard.shutdown_flag.clone(),
        )
    };

    let mut mounting_guard = MountingGuard::new(shared.clone(), dest_id.clone());
    let dir_guard = probe_and_apply_removable_if_tracked(shared, &mut dest, clock.now_unix_secs())?;
    let mount_point =
        ensure_mount_point(runtime_dir.as_deref(), &dest_id).map_err(map_mount_error)?;
    let resolved = resolve_restic_recording_probe(shared, &deps)?;
    let spec = build_mount_command_spec(
        &resolved,
        &deps.kestic_binary,
        &dest,
        &mount_point,
        deps.ssh_config.as_deref(),
    );
    let mut handle = driver
        .start_mount(
            &spec,
            &dest,
            secret_store.as_ref(),
            &mount_point,
            &shutdown_flag,
        )
        .map_err(map_mount_error)?;
    let open_path = resolve_open_path(&mount_point, snapshot_id.as_deref());
    let banner_open_path = resolve_open_path(&mount_point, None);

    let (result, publication) = {
        let mut guard = shared.lock_unpoisoned();
        if guard.shutdown_flag.load(Ordering::Acquire) {
            drop(guard);
            let _ = handle.unmount_for_shutdown();
            drop(dir_guard);
            drop(handle);
            shared
                .lock_unpoisoned()
                .claims
                .mounting_destinations
                .remove(&dest_id);
            mounting_guard.disarm();
            return Err(KesticServiceErr::Internal("daemon is stopping".to_string()));
        }
        guard.claims.mounting_destinations.remove(&dest_id);
        mounting_guard.disarm();

        let snapshot_short_id = snapshot_id.as_deref().map(|id| short_id(id).to_string());
        let entry = ActiveMountEntry {
            destination_id: dest_id.clone(),
            destination_name: dest.name.clone(),
            mount_point: mount_point.to_path_buf(),
            open_path: banner_open_path,
            snapshot_id,
            snapshot_short_id,
            mounted_at_unix: clock.now_utc().unix_timestamp(),
            handle,
            dead_reap_busy: false,
            _dir_guard: dir_guard,
        };
        guard.active_mounts.insert(dest_id.clone(), entry);
        guard.claims.mounted_destinations.insert(dest_id);

        let dto = MountDestinationResultDto {
            destination_id: dest.id.to_string(),
            mount_point: mount_point.to_string_lossy().into_owned(),
            open_path: open_path.to_string_lossy().into_owned(),
        };
        (dto, guard.state_publication())
    };

    publication.publish();
    Ok(result)
}

fn unmount_destination_impl(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id_raw: &str,
    force: bool,
) -> Result<(), KesticServiceErr> {
    let dest_id = parse_destination_id(dest_id_raw)?;

    let mut entry = {
        let mut guard = shared.lock_unpoisoned();
        if guard.claims.mounting_destinations.contains(&dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "destination {dest_id} is currently mounting or unmounting"
            )));
        }
        let Some(entry) = guard.active_mounts.remove(&dest_id) else {
            if guard.config.destination(&dest_id).is_none() {
                return Err(KesticServiceErr::NotFound(dest_id_raw.to_string()));
            }
            return Ok(());
        };
        guard.claims.mounting_destinations.insert(dest_id.clone());
        guard
            .unmounting_mounts
            .insert(dest_id.clone(), entry.to_dto());
        entry
    };

    let mut mounting_guard = MountingGuard::new(shared.clone(), dest_id.clone());
    let unmount_res = if force {
        entry.handle.unmount_force()
    } else {
        entry.handle.unmount()
    };

    let publication = finish_unmount_attempt(
        shared,
        &dest_id,
        entry,
        &mut mounting_guard,
        unmount_res,
        false,
        true,
    )?;

    publication.publish();
    maybe_emit_removable_safe_notice(shared, &dest_id);
    trigger_pending_removable_reprobe(shared, &dest_id);
    Ok(())
}

/// Unmounts an active FUSE mount for `dest_id_raw`.
pub(crate) fn unmount_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id_raw: &str,
) -> Result<(), KesticServiceErr> {
    unmount_destination_impl(shared, dest_id_raw, false)
}

/// Forces an unmount of an active FUSE mount for `dest_id_raw`.
pub(crate) fn force_unmount_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id_raw: &str,
) -> Result<(), KesticServiceErr> {
    unmount_destination_impl(shared, dest_id_raw, true)
}

/// Removes any dead mount entries (`!handle.is_alive()`), unmounts them, and publishes state.
pub(crate) fn reap_dead_mounts(shared: &Arc<Mutex<DaemonCore>>) {
    let dead: Vec<(DestinationId, ActiveMountEntry, MountingGuard)> = {
        let mut guard = shared.lock_unpoisoned();
        let core = &mut *guard;
        let dead_ids: Vec<DestinationId> = core
            .active_mounts
            .iter_mut()
            .filter_map(|(id, entry)| {
                (!core.claims.mounting_destinations.contains(id)
                    && !entry.dead_reap_busy
                    && !entry.handle.is_alive())
                .then(|| id.clone())
            })
            .collect();
        if dead_ids.is_empty() {
            return;
        }
        let mut removed = Vec::with_capacity(dead_ids.len());
        for id in dead_ids {
            if let Some(entry) = guard.active_mounts.remove(&id) {
                guard.claims.mounting_destinations.insert(id.clone());
                guard.unmounting_mounts.insert(id.clone(), entry.to_dto());
                removed.push((id.clone(), entry, MountingGuard::new(shared.clone(), id)));
            }
        }
        removed
    };
    let mut reaped_ids = Vec::new();
    for (id, mut entry, mut reap_guard) in dead {
        let already_stopping = shared
            .lock_unpoisoned()
            .shutdown_flag
            .load(Ordering::Acquire);
        let res = if already_stopping {
            entry.handle.unmount_for_shutdown()
        } else {
            entry.handle.unmount()
        };
        let mut guard = shared.lock_unpoisoned();
        guard.unmounting_mounts.remove(&id);
        if let Err(err) = res {
            if !guard.shutdown_flag.load(Ordering::Acquire) {
                guard.claims.mounting_destinations.remove(&id);
                reap_guard.disarm();
                if matches!(err, MountError::Busy(_)) {
                    entry.dead_reap_busy = true;
                }
                guard.active_mounts.insert(id.clone(), entry);
                guard.claims.mounted_destinations.insert(id);
            } else {
                if !already_stopping {
                    drop(guard);
                    let _ = entry.handle.unmount_for_shutdown();
                    drop(entry);
                    let mut guard = shared.lock_unpoisoned();
                    guard.claims.mounted_destinations.remove(&id);
                    guard.claims.mounting_destinations.remove(&id);
                } else {
                    drop(entry);
                    guard.claims.mounted_destinations.remove(&id);
                    guard.claims.mounting_destinations.remove(&id);
                }
                reap_guard.disarm();
                reaped_ids.push(id);
            }
        } else {
            drop(entry);
            guard.claims.mounting_destinations.remove(&id);
            reap_guard.disarm();
            guard.claims.mounted_destinations.remove(&id);
            reaped_ids.push(id);
        }
    }
    if !reaped_ids.is_empty() {
        let publication = shared.lock_unpoisoned().state_publication();
        publication.publish();
        for id in &reaped_ids {
            maybe_emit_removable_safe_notice(shared, id);
            trigger_pending_removable_reprobe(shared, id);
        }
    }
}

/// Unmounts all active FUSE mounts during daemon shutdown.
pub(in crate::service) fn unmount_all_on_shutdown(shared: &Arc<Mutex<DaemonCore>>) {
    let entries: Vec<ActiveMountEntry> = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .active_mounts
            .drain()
            .map(|(_, entry)| entry)
            .collect()
    };
    for mut entry in entries {
        let _ = entry.handle.unmount_for_shutdown();
        drop(entry);
    }
    shared.lock_unpoisoned().claims.mounted_destinations.clear();
}

/// Removes empty, unmounted orphaned directories under `$XDG_RUNTIME_DIR/kestic/mounts/` at
/// daemon startup.
pub(in crate::service) fn cleanup_orphaned_mounts_on_startup(core: &DaemonCore) {
    let mountinfo = core.mount_inspector.read_mountinfo().unwrap_or_default();
    let _ = cleanup_orphaned_mountpoints(core.runtime_dir.as_deref(), &mountinfo);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac_m8_552_2_map_mount_error_maps_certificate_and_missing_repo_to_unreachable() {
        let cert_err = map_mount_error(MountError::ResticFailed {
            kind: ResticFailureKind::CertificateUntrusted,
            detail: "x509 unknown authority".to_string(),
        });
        assert!(matches!(
            cert_err,
            KesticServiceErr::DestinationUnreachable(_)
        ));

        let missing_err = map_mount_error(MountError::ResticFailed {
            kind: ResticFailureKind::RepositoryMissing,
            detail: "repository does not exist".to_string(),
        });
        assert!(matches!(
            missing_err,
            KesticServiceErr::DestinationUnreachable(_)
        ));
    }
}
