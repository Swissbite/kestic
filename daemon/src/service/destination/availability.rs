// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination/source availability probing, background probe workers, queue draining, and repository unlock.

use crate::dbus_api::{AvailabilitySnapshotDto, BackupAvailabilityDto, DestinationAvailabilityDto};
use crate::dbus_server::emit_status_changed;
use crate::removable_drives::{
    LocalDestinationProbe, list_removable_drives_optional, probe_local_destination,
};
use crate::service::backup::runner::start_backup_async;
use crate::service::error::{KesticServiceErr, map_destination_err};
#[cfg(test)]
pub(in crate::service) use crate::service::removable::apply_shift_collision_check;
pub(crate) use crate::service::removable::eject_destination;
pub(in crate::service) use crate::service::removable::{
    apply_removable_probe_results, apply_single_removable_probe, dispatch_uuid_mismatch_notices,
    maybe_emit_removable_safe_notice, probe_and_apply_removable_if_tracked,
    probe_matches_current_dest, probe_removable_for_run, trigger_pending_removable_reprobe,
};
use crate::service::restore::runner::start_pending_restores;
use crate::service::state::{
    AVAILABILITY_CACHE_TTL_SECS, DaemonCore, ResticDeps, STOPPING, probe_for_run,
    refresh_restic_probe_unlocked,
};
use kestic_core::backup::BackupRunError;
use kestic_core::clock::Clock;
use kestic_core::destination::{
    DEFAULT_CONNECT_TIMEOUT, preflight_availability_with_restic, preflight_check_destination,
    reachability,
};
use kestic_core::maintenance::{LockClassification, detect_stale_locks, execute_unlock};
use kestic_core::model::{Backup, Destination, DestinationId, DestinationKind};
use kestic_core::mount::{
    MountInspector, SourceCheckResult, check_source_status_with, current_home_dir,
};
use kestic_core::provider::resolve_and_check_in;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::run::history::BackoffKind;
use kestic_core::schedule::scheduler;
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
            let notices =
                apply_removable_probe_results(self, local_probes, now, allow_arming).notices;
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

    /// Validates all `dest_ids` before mutating any claim set, then acquires exclusive claims for
    /// every ID in one infallible step so no [`DestinationClaimGuard`] can drop while the
    /// `DaemonCore` mutex is held.
    pub(in crate::service) fn claim_exclusive_destinations_batch(
        &mut self,
        shared: &Arc<Mutex<DaemonCore>>,
        dest_ids: &[DestinationId],
    ) -> Result<Vec<DestinationClaimGuard>, KesticServiceErr> {
        if self.stopping() {
            return Err(KesticServiceErr::Internal(STOPPING.to_string()));
        }
        for id in dest_ids {
            if self.is_destination_busy(id) {
                let name = self
                    .config
                    .destination(id)
                    .map_or(id.as_str(), |d| d.name.as_str());
                return Err(KesticServiceErr::AlreadyRunning(format!(
                    "another run is already active on destination '{name}'"
                )));
            }
            self.claims.refuse_while_kit_testing(id)?;
        }
        let mut guards = Vec::with_capacity(dest_ids.len());
        for id in dest_ids {
            self.claims.claiming_destinations.insert(id.clone());
            self.claims
                .exclusive_claiming_destinations
                .insert(id.clone());
            guards.push(DestinationClaimGuard::new(Arc::clone(shared), id.clone()));
        }
        Ok(guards)
    }
}

impl Drop for DestinationClaimGuard {
    fn drop(&mut self) {
        if self.armed {
            {
                let mut guard = self.shared.lock_unpoisoned();
                guard.claims.claiming_destinations.remove(&self.dest_id);
                guard
                    .claims
                    .exclusive_claiming_destinations
                    .remove(&self.dest_id);
            }
            trigger_pending_removable_reprobe(&self.shared, &self.dest_id);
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

pub(in crate::service) fn collect_eligible_local_probes(
    guard: &mut DaemonCore,
    local_probes: Vec<(Destination, LocalDestinationProbe)>,
    prev_checked: &std::collections::HashMap<DestinationId, u64>,
) -> Vec<(DestinationId, LocalDestinationProbe)> {
    let mut eligible_local = Vec::new();
    for (snap_dest, probe) in local_probes {
        let expected_seq = prev_checked.get(&snap_dest.id).copied().unwrap_or(0);
        let still_current = guard
            .config
            .destinations
            .iter()
            .any(|d| probe_matches_current_dest(d, &snap_dest, &probe));
        if !still_current {
            continue;
        }
        if destination_in_use(guard, &snap_dest.id) {
            if probe.is_removable {
                guard.probes.removable_reprobe_pending.insert(snap_dest.id);
            }
            continue;
        }
        if guard.probes.dest_availability_seq(&snap_dest.id) == expected_seq {
            eligible_local.push((snap_dest.id, probe));
        }
    }
    eligible_local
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
            let eligible_local =
                collect_eligible_local_probes(&mut guard, local_probes, &prev_checked);
            notices = apply_removable_probe_results(&mut guard, eligible_local, now, true).notices;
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
                            if shared.lock_unpoisoned().stopping() {
                                return;
                            }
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
                            if guard.stopping() {
                                return;
                            }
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
        if guard.stopping() || guard.config.backups.is_empty() {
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

    let (mut dest, deps, mut claim_guard) = {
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

    let result = run_unlock_destination_body(shared, &mut dest, &deps);
    let clear_stale_locks = matches!(result, Ok(_) | Err(KesticServiceErr::LockInUse(_)));
    release_unlock_claim(shared, &d_id, &mut claim_guard, clear_stale_locks);
    result
}

fn run_unlock_destination_body(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    deps: &ResticDeps,
) -> Result<u32, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let _dir_guard =
        probe_and_apply_removable_if_tracked(shared, dest, deps.clock.now_unix_secs())?;
    let resolved_bin = probe_for_run(
        &deps.provider,
        deps.secret_store.as_ref(),
        deps.program_search_path.as_deref(),
    )
    .1?;
    run_lease.bind(&resolved_bin.binary);
    let runtime = deps.runtime(&resolved_bin);

    let classification = detect_stale_locks(dest, &runtime, &[]).map_err(|err| match err {
        BackupRunError::Destination(d) => map_destination_err(d),
        other => KesticServiceErr::Internal(other.to_string()),
    })?;

    if !classification.active_local_locks.is_empty()
        || !classification.foreign_host_locks.is_empty()
    {
        return Err(KesticServiceErr::LockInUse(
            "repository lock belongs to an active or remote process".to_string(),
        ));
    }

    if !classification.has_stale_local_lock {
        return Ok(0);
    }

    let stale_count = u32::try_from(classification.stale_lock_ids.len()).unwrap_or(u32::MAX);
    let res = execute_unlock(dest, &runtime, &[]).map_err(|err| match err {
        BackupRunError::Destination(d) => map_destination_err(d),
        other => KesticServiceErr::Internal(other.to_string()),
    })?;
    if res.exit_code != 0 {
        return Err(KesticServiceErr::Internal(
            res.presentation.detail_or_summary(),
        ));
    }
    Ok(stale_count)
}

fn release_unlock_claim(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    claim_guard: &mut DestinationClaimGuard,
    clear_stale_locks: bool,
) {
    {
        let mut guard = shared.lock_unpoisoned();
        if clear_stale_locks {
            guard.caches.dest_stale_locks.insert(d_id.clone(), 0);
        }
        guard.release_claim(d_id, claim_guard);
        if !guard.stopping() {
            guard.push_state();
        }
    }
    start_pending_restores(shared, d_id);
    drain_queued_backups_async(shared);
    maybe_emit_removable_safe_notice(shared, d_id);
    trigger_pending_removable_reprobe(shared, d_id);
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

#[cfg(test)]
mod tests;
