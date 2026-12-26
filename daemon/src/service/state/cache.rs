// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! In-memory write-through caches for per-backup runtime state, per-destination maintenance
//! state, runs, unreadable items, stale locks, missing snapshots, global pause, and availability /
//! restic-secret probe results.

use super::{AVAILABILITY_CACHE_TTL_SECS, BLOCKING_PROBE_RETRY_SECS, DaemonCore, ProbeTuple};
use crate::dbus_api::DestinationAvailabilityDto;
use kestic_core::config::AppConfig;
use kestic_core::model::{BackupId, DestinationId, Run, RunId, RunStatus};
use kestic_core::mount::SourceCheckResult;
use kestic_core::run::history::{
    BackupRuntimeState, DestinationMaintenanceState, HistoryError, PauseState, RunHistory,
    last_successful_backup_at,
};
use kestic_core::snapshot::presence::MissingSnapshots;
use std::collections::{HashMap, HashSet};
use time::{Duration, OffsetDateTime};

/// Write-through in-memory caches for runs, per-backup runtime state, per-destination
/// maintenance state, global pause, unreadable log items, stale lock counts, and missing
/// last-success snapshots.
#[derive(Default)]
pub(in crate::service) struct StateCaches {
    pub(in crate::service) runs: Vec<Run>,
    pub(in crate::service) backup_states: HashMap<BackupId, BackupRuntimeState>,
    pub(in crate::service) dest_states: HashMap<DestinationId, DestinationMaintenanceState>,
    pub(in crate::service) global_pause: Option<PauseState>,
    /// Unreadable items of finished backup runs, parsed from their logs outside the `DaemonCore`
    /// lock so state building never reads log files.
    pub(in crate::service) run_unreadable: HashMap<RunId, Vec<String>>,
    pub(in crate::service) dest_stale_locks: HashMap<DestinationId, usize>,
    /// Last-success snapshots the latest snapshot list of their destination did not contain.
    pub(in crate::service) missing_snapshots: MissingSnapshots,
}

impl StateCaches {
    /// Returns the most recent finished (neither `Pending` nor `Running`) backup run of `backup_id`.
    pub(in crate::service) fn last_finished_backup_run(
        &self,
        backup_id: &BackupId,
    ) -> Option<&Run> {
        self.runs.iter().find(|r| {
            r.is_backup_run_of(backup_id)
                && !matches!(r.status(), RunStatus::Pending | RunStatus::Running)
        })
    }

    /// Initializes caches from startup history and logs.
    pub(in crate::service) fn new(
        runs: Vec<Run>,
        run_unreadable: HashMap<RunId, Vec<String>>,
    ) -> Self {
        Self {
            runs,
            backup_states: HashMap::new(),
            dest_states: HashMap::new(),
            global_pause: None,
            run_unreadable,
            dest_stale_locks: HashMap::new(),
            missing_snapshots: MissingSnapshots::default(),
        }
    }

    /// Loads cached state rows for all configured backups/destinations and the global pause.
    pub(in crate::service) fn load_from_history(
        &mut self,
        history: &RunHistory,
        config: &AppConfig,
    ) {
        self.backup_states.clear();
        self.dest_states.clear();
        for backup in &config.backups {
            if let Ok(rs) = history.get_backup_runtime_state(&backup.id) {
                self.backup_states.insert(backup.id.clone(), rs);
            }
        }
        for dest in &config.destinations {
            if let Ok(ds) = history.get_destination_maintenance_state(&dest.id) {
                self.dest_states.insert(dest.id.clone(), ds);
            }
        }
        self.global_pause = history.get_global_pause().ok().flatten();
    }

    /// Returns the runtime state of `backup_id` (cache; falls back to SQLite on a miss).
    pub(in crate::service) fn backup_runtime_state(
        &self,
        history: &RunHistory,
        backup_id: &BackupId,
    ) -> BackupRuntimeState {
        match self.backup_states.get(backup_id) {
            Some(rs) => rs.clone(),
            None => history
                .get_backup_runtime_state(backup_id)
                .unwrap_or_default(),
        }
    }

    /// Like [`Self::backup_runtime_state`], but populates the cache on a miss.
    pub(in crate::service) fn load_backup_runtime_state(
        &mut self,
        history: &RunHistory,
        backup_id: &BackupId,
    ) -> BackupRuntimeState {
        if let Some(rs) = self.backup_states.get(backup_id) {
            return rs.clone();
        }
        let rs = history
            .get_backup_runtime_state(backup_id)
            .unwrap_or_default();
        self.backup_states.insert(backup_id.clone(), rs.clone());
        rs
    }

    /// Persists `rs` for `backup_id` (write-through; skipped when unchanged).
    pub(in crate::service) fn store_backup_runtime_state(
        &mut self,
        history: &RunHistory,
        backup_id: &BackupId,
        rs: &BackupRuntimeState,
    ) -> Result<(), HistoryError> {
        if self.backup_states.get(backup_id) == Some(rs) {
            return Ok(());
        }
        history.upsert_backup_runtime_state(backup_id, rs)?;
        self.backup_states.insert(backup_id.clone(), rs.clone());
        Ok(())
    }

    /// Returns whether `backup_id` has a pending `forget` («forget offen»).
    pub(in crate::service) fn is_pending_forget(
        &self,
        history: &RunHistory,
        backup_id: &BackupId,
    ) -> bool {
        match self.backup_states.get(backup_id) {
            Some(rs) => rs.pending_forget,
            None => history.is_pending_forget(backup_id).unwrap_or(false),
        }
    }

    /// Sets or clears the persistent `pending_forget` flag (write-through).
    pub(in crate::service) fn set_pending_forget(
        &mut self,
        history: &RunHistory,
        backup_id: &BackupId,
        pending: bool,
    ) -> Result<(), HistoryError> {
        history.set_pending_forget(backup_id, pending)?;
        let mut rs = self.load_backup_runtime_state(history, backup_id);
        rs.pending_forget = pending;
        self.backup_states.insert(backup_id.clone(), rs);
        Ok(())
    }

    /// Removes the cached and persisted state row of a deleted backup.
    pub(in crate::service) fn clear_backup_state(
        &mut self,
        history: &RunHistory,
        backup_id: &BackupId,
    ) -> Result<(), HistoryError> {
        self.backup_states.remove(backup_id);
        history.clear_backup_state(backup_id)
    }

    /// Returns the maintenance state of `dest_id` (cache; falls back to SQLite on a miss).
    pub(in crate::service) fn destination_maintenance_state(
        &self,
        history: &RunHistory,
        dest_id: &DestinationId,
    ) -> DestinationMaintenanceState {
        match self.dest_states.get(dest_id) {
            Some(ds) => ds.clone(),
            None => history
                .get_destination_maintenance_state(dest_id)
                .unwrap_or_default(),
        }
    }

    /// Like [`Self::destination_maintenance_state`], but populates the cache on a miss.
    pub(in crate::service) fn load_destination_maintenance_state(
        &mut self,
        history: &RunHistory,
        dest_id: &DestinationId,
    ) -> DestinationMaintenanceState {
        if let Some(ds) = self.dest_states.get(dest_id) {
            return ds.clone();
        }
        let ds = history
            .get_destination_maintenance_state(dest_id)
            .unwrap_or_default();
        self.dest_states.insert(dest_id.clone(), ds.clone());
        ds
    }

    /// Persists `ds` for `dest_id` (write-through; skipped when unchanged).
    pub(in crate::service) fn store_destination_maintenance_state(
        &mut self,
        history: &RunHistory,
        dest_id: &DestinationId,
        ds: &DestinationMaintenanceState,
    ) -> Result<(), HistoryError> {
        if self.dest_states.get(dest_id) == Some(ds) {
            return Ok(());
        }
        history.upsert_destination_maintenance_state(dest_id, ds)?;
        self.dest_states.insert(dest_id.clone(), ds.clone());
        Ok(())
    }

    /// Removes the cached and persisted state row of a deleted destination.
    pub(in crate::service) fn clear_destination_state(
        &mut self,
        history: &RunHistory,
        dest_id: &DestinationId,
    ) -> Result<(), HistoryError> {
        self.dest_states.remove(dest_id);
        history.clear_destination_state(dest_id)
    }

    /// Persists the global pause (write-through).
    pub(in crate::service) fn set_global_pause(
        &mut self,
        history: &RunHistory,
        pause: Option<&PauseState>,
    ) -> Result<(), HistoryError> {
        history.set_global_pause(pause)?;
        self.global_pause = pause.cloned();
        Ok(())
    }

    /// Whether the run cache holds a `Pending` backup entry for `backup_id`.
    pub(in crate::service) fn has_pending_backup_run(&self, backup_id: &BackupId) -> bool {
        self.runs
            .iter()
            .any(|r| r.is_backup_run_of(backup_id) && r.status() == RunStatus::Pending)
    }

    /// Upserts `run` into SQLite and keeps the sorted in-memory `runs` cache synchronized.
    pub(in crate::service) fn upsert_run(
        &mut self,
        history: &mut RunHistory,
        run: &Run,
        secrets: &[&str],
    ) -> Result<(), HistoryError> {
        history.upsert_run(run, secrets)?;
        if let Some(existing) = self
            .runs
            .iter_mut()
            .find(|r| r.id() == run.id() && r.started_at() == run.started_at())
        {
            *existing = run.clone();
            return Ok(());
        }
        self.runs.retain(|r| r.id() != run.id());
        let insert_idx = self
            .runs
            .iter()
            .position(|r| r.started_at() <= run.started_at())
            .unwrap_or(self.runs.len());
        self.runs.insert(insert_idx, run.clone());
        Ok(())
    }

    /// Deletes pending backup runs for `backup_id` from SQLite and the `runs` cache.
    pub(in crate::service) fn delete_pending_runs(
        &mut self,
        history: &RunHistory,
        backup_id: &BackupId,
    ) -> Result<(), HistoryError> {
        if !self.has_pending_backup_run(backup_id) {
            return Ok(());
        }
        history.delete_pending_runs_for_backup(backup_id)?;
        self.runs
            .retain(|r| !(r.is_backup_run_of(backup_id) && r.status() == RunStatus::Pending));
        Ok(())
    }

    /// Timestamp of the last successful backup run of `backup_id` from the `runs` cache.
    pub(in crate::service) fn last_successful_backup_at(
        &self,
        backup_id: &BackupId,
    ) -> Option<OffsetDateTime> {
        last_successful_backup_at(&self.runs, backup_id)
    }
}

/// Cached availability and restic / password-store probe results owned by [`DaemonCore`].
pub(in crate::service) struct ProbeCache {
    pub(in crate::service) last_availability_check: Option<OffsetDateTime>,
    pub(in crate::service) dest_availability: HashMap<DestinationId, DestinationAvailabilityDto>,
    dest_availability_seq: HashMap<DestinationId, u64>,
    dest_probe_write_seq: HashMap<DestinationId, u64>,
    pub(in crate::service) source_availability: HashMap<BackupId, SourceCheckResult>,
    pub(in crate::service) availability_probe_in_flight: bool,
    /// The background check of the destinations only restic can reach is running.
    pub(in crate::service) restic_availability_in_flight: bool,
    pub(in crate::service) restic_availability_rerun: bool,
    pub(in crate::service) restic_availability_generation: u64,
    pub(in crate::service) sync_availability_generation: u64,
    pub(in crate::service) availability_probe_started_at: Option<OffsetDateTime>,
    pub(in crate::service) availability_probe_generation: u64,
    pub(in crate::service) source_probe_in_flight: bool,
    pub(in crate::service) source_probe_started_at: Option<OffsetDateTime>,
    pub(in crate::service) source_probe_generation: u64,
    pub(in crate::service) cached_probe: ProbeTuple,
    pub(in crate::service) blocking_probe_retry_at: Option<OffsetDateTime>,
    /// Last known connected/mounted state per removable destination (for edge-triggered arming).
    pub(in crate::service) removable_connected: HashMap<DestinationId, bool>,
    /// Destinations where a filesystem with a different `fs_uuid` is currently mounted.
    pub(in crate::service) dest_uuid_mismatch: HashSet<DestinationId>,
    /// Observed filesystem UUID for each destination currently in `dest_uuid_mismatch`.
    pub(in crate::service) dest_uuid_mismatch_found: HashMap<DestinationId, String>,
    /// Removable destinations whose mount-change/wake probe was skipped while in use and should
    /// be re-probed once the active run releases the destination.
    pub(in crate::service) removable_reprobe_pending: HashSet<DestinationId>,
    /// Generation counter preventing out-of-order mount-change probes from regressing state.
    pub(in crate::service) mount_probe_generation: u64,
    pub(in crate::service) last_applied_mount_generation: u64,
}

impl ProbeCache {
    pub(in crate::service) fn record_dest_availability(
        &mut self,
        id: DestinationId,
        dto: DestinationAvailabilityDto,
    ) {
        let seq = self.dest_availability_seq.entry(id.clone()).or_insert(0);
        *seq = seq.wrapping_add(1);
        let write_seq = self.dest_probe_write_seq.entry(id.clone()).or_insert(0);
        *write_seq = write_seq.wrapping_add(1);
        self.dest_availability.insert(id, dto);
    }

    /// Updates cached availability for a non-arming probe without advancing `dest_availability_seq`,
    /// so an in-flight arming probe (`handle_mount_changed` / `refresh_availability_unlocked`) is
    /// not discarded as stale.
    pub(in crate::service) fn update_dest_availability_preserving_seq(
        &mut self,
        id: DestinationId,
        dto: DestinationAvailabilityDto,
    ) {
        let write_seq = self.dest_probe_write_seq.entry(id.clone()).or_insert(0);
        *write_seq = write_seq.wrapping_add(1);
        self.dest_availability.insert(id, dto);
    }

    pub(in crate::service) fn remove_dest_availability(&mut self, id: &DestinationId) {
        let seq = self.dest_availability_seq.entry(id.clone()).or_insert(0);
        *seq = seq.wrapping_add(1);
        let write_seq = self.dest_probe_write_seq.entry(id.clone()).or_insert(0);
        *write_seq = write_seq.wrapping_add(1);
        self.dest_availability.remove(id);
        self.removable_connected.remove(id);
        self.dest_uuid_mismatch.remove(id);
        self.dest_uuid_mismatch_found.remove(id);
        self.removable_reprobe_pending.remove(id);
    }

    pub(in crate::service) fn dest_availability_seq(&self, id: &DestinationId) -> u64 {
        self.dest_availability_seq.get(id).copied().unwrap_or(0)
    }

    pub(in crate::service) fn dest_probe_write_seq(&self, id: &DestinationId) -> u64 {
        self.dest_probe_write_seq.get(id).copied().unwrap_or(0)
    }

    pub(in crate::service) fn new(cached_probe: ProbeTuple) -> Self {
        Self {
            last_availability_check: None,
            dest_availability: HashMap::new(),
            dest_availability_seq: HashMap::new(),
            dest_probe_write_seq: HashMap::new(),
            source_availability: HashMap::new(),
            availability_probe_in_flight: false,
            restic_availability_in_flight: false,
            restic_availability_rerun: false,
            restic_availability_generation: 0,
            sync_availability_generation: 0,
            availability_probe_started_at: None,
            availability_probe_generation: 0,
            source_probe_in_flight: false,
            source_probe_started_at: None,
            source_probe_generation: 0,
            cached_probe,
            blocking_probe_retry_at: None,
            removable_connected: HashMap::new(),
            dest_uuid_mismatch: HashSet::new(),
            dest_uuid_mismatch_found: HashMap::new(),
            removable_reprobe_pending: HashSet::new(),
            mount_probe_generation: 0,
            last_applied_mount_generation: 0,
        }
    }

    /// Stores a fresh probe result; a blocking result arms the scheduled re-probe cooldown
    /// ([`BLOCKING_PROBE_RETRY_SECS`]), a clean result clears it.
    pub(in crate::service) fn record_probe(&mut self, probe: ProbeTuple, now: OffsetDateTime) {
        self.blocking_probe_retry_at = if probe.2.is_some() {
            Some(now + Duration::seconds(BLOCKING_PROBE_RETRY_SECS))
        } else {
            None
        };
        self.cached_probe = probe;
    }

    /// Whether an availability probe should run at `now` (`force` or strictly past
    /// [`AVAILABILITY_CACHE_TTL_SECS`] since `last_availability_check`).
    pub(in crate::service) fn availability_refresh_due(
        &self,
        now: OffsetDateTime,
        force: bool,
    ) -> bool {
        force
            || match self.last_availability_check {
                None => true,
                Some(prev) => (now - prev) > Duration::seconds(AVAILABILITY_CACHE_TTL_SECS),
            }
    }

    /// Whether scheduled starts must wait because the last probe found a blocking state and its
    /// re-probe cooldown is still running.
    pub(in crate::service) fn scheduled_probe_blocked(&self, now: OffsetDateTime) -> bool {
        self.cached_probe.2.is_some() && self.blocking_probe_retry_at.is_some_and(|t| now < t)
    }
}

impl DaemonCore {
    pub(super) fn load_state_caches(&mut self) {
        self.caches.load_from_history(&self.history, &self.config);
    }

    pub(in crate::service) fn backup_runtime_state(
        &self,
        backup_id: &BackupId,
    ) -> BackupRuntimeState {
        self.caches.backup_runtime_state(&self.history, backup_id)
    }

    pub(in crate::service) fn load_backup_runtime_state(
        &mut self,
        backup_id: &BackupId,
    ) -> BackupRuntimeState {
        self.caches
            .load_backup_runtime_state(&self.history, backup_id)
    }

    pub(in crate::service) fn store_backup_runtime_state(
        &mut self,
        backup_id: &BackupId,
        rs: &BackupRuntimeState,
    ) -> Result<(), HistoryError> {
        self.caches
            .store_backup_runtime_state(&self.history, backup_id, rs)
    }

    pub(in crate::service) fn is_pending_forget_cached(&self, backup_id: &BackupId) -> bool {
        self.caches.is_pending_forget(&self.history, backup_id)
    }

    pub(in crate::service) fn set_pending_forget_cached(
        &mut self,
        backup_id: &BackupId,
        pending: bool,
    ) -> Result<(), HistoryError> {
        self.caches
            .set_pending_forget(&self.history, backup_id, pending)
    }

    pub(in crate::service) fn clear_backup_state_cached(
        &mut self,
        backup_id: &BackupId,
    ) -> Result<(), HistoryError> {
        self.caches.clear_backup_state(&self.history, backup_id)
    }

    pub(in crate::service) fn destination_maintenance_state(
        &self,
        dest_id: &DestinationId,
    ) -> DestinationMaintenanceState {
        self.caches
            .destination_maintenance_state(&self.history, dest_id)
    }

    pub(in crate::service) fn load_destination_maintenance_state(
        &mut self,
        dest_id: &DestinationId,
    ) -> DestinationMaintenanceState {
        self.caches
            .load_destination_maintenance_state(&self.history, dest_id)
    }

    pub(in crate::service) fn store_destination_maintenance_state(
        &mut self,
        dest_id: &DestinationId,
        ds: &DestinationMaintenanceState,
    ) -> Result<(), HistoryError> {
        self.caches
            .store_destination_maintenance_state(&self.history, dest_id, ds)
    }

    pub(in crate::service) fn clear_destination_state_cached(
        &mut self,
        dest_id: &DestinationId,
    ) -> Result<(), HistoryError> {
        self.caches.clear_destination_state(&self.history, dest_id)
    }

    pub(in crate::service) fn global_pause_cached(&self) -> Option<PauseState> {
        self.caches.global_pause.clone()
    }

    pub(in crate::service) fn set_global_pause_cached(
        &mut self,
        pause: Option<&PauseState>,
    ) -> Result<(), HistoryError> {
        self.caches.set_global_pause(&self.history, pause)
    }
}

#[cfg(test)]
mod tests;
