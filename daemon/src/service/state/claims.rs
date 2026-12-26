// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Cohesive destination-level concurrency, run/restore/key-flow/meta/SFTP claims, and
//! compatibility matrix for [`super::DaemonCore`].

use super::{ActiveRunEntry, Interruption, RestoreClaim, SftpSetups};
use crate::dbus_api::ActiveRunProgressDto;
use crate::service::error::KesticServiceErr;
use kestic_core::model::{BackupId, Destination, DestinationId, Run, RunId, RunKind};
use kestic_core::restic::CancelHandle;
use kestic_core::restore::target::any_target_overlaps;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Tracks every in-flight run, destination claim, key-flow lock, restore target claim,
/// scheduled dispatch, metadata dispatch, connecting destination ID, and SFTP setup guard.
#[derive(Default)]
pub(in crate::service) struct DestinationClaims {
    pub(in crate::service) active_runs: HashMap<RunId, ActiveRunEntry>,
    pub(in crate::service) claiming_destinations: HashSet<DestinationId>,
    pub(in crate::service) exclusive_claiming_destinations: HashSet<DestinationId>,
    pub(in crate::service) verify_in_flight: HashMap<DestinationId, usize>,
    pub(in crate::service) ejecting_destinations: HashSet<DestinationId>,
    pub(in crate::service) key_flow_destinations: HashSet<DestinationId>,
    pub(in crate::service) kit_testing_destinations: HashSet<DestinationId>,
    pub(in crate::service) connecting_dest_ids: HashSet<DestinationId>,
    pub(in crate::service) scheduled_dispatch: HashMap<DestinationId, Option<BackupId>>,
    pub(in crate::service) meta_dispatching: HashSet<DestinationId>,
    pub(in crate::service) restore_claims: HashMap<RunId, RestoreClaim>,
    pub(in crate::service) mounted_destinations: HashSet<DestinationId>,
    pub(in crate::service) mounting_destinations: HashSet<DestinationId>,
    pub(in crate::service) sftp_setups: SftpSetups,
}

impl DestinationClaims {
    /// Whether a backup or maintenance run holds or claims `dest_id`. Restores and non-exclusive
    /// metadata runs run beside backups.
    pub(in crate::service) fn is_destination_busy(&self, dest_id: &DestinationId) -> bool {
        self.claiming_destinations.contains(dest_id)
            || self.exclusive_claiming_destinations.contains(dest_id)
            || self
                .active_runs
                .values()
                .any(|e| e.run.destination_id() == dest_id && !e.admits_backup())
    }

    /// Whether a restore runs on `dest_id`.
    pub(in crate::service) fn has_active_restore(&self, dest_id: &DestinationId) -> bool {
        self.active_runs
            .values()
            .any(|e| e.run.destination_id() == dest_id && e.is_restore())
    }

    /// Whether a restore on `dest_id` starts, waits, or runs.
    pub(in crate::service) fn has_restore_on(&self, dest_id: &DestinationId) -> bool {
        self.restore_claims
            .values()
            .any(|c| &c.destination_id == dest_id)
    }

    /// Whether any accepted restore targets `candidate` or an ancestor/descendant folder of it.
    pub(in crate::service) fn has_overlapping_restore_target(&self, candidate: &Path) -> bool {
        any_target_overlaps(
            self.restore_claims.values().map(|c| c.target.as_path()),
            candidate,
        )
    }

    /// Whether a metadata run or dispatch holds `dest_id`.
    pub(in crate::service) fn has_active_meta(&self, dest_id: &DestinationId) -> bool {
        self.meta_dispatching.contains(dest_id)
            || self
                .active_runs
                .values()
                .any(|e| e.run.destination_id() == dest_id && e.is_meta())
    }

    /// Whether anything other than a restore holds or claims `dest_id` (metadata waits).
    pub(in crate::service) fn meta_destination_busy(&self, dest_id: &DestinationId) -> bool {
        self.claiming_destinations.contains(dest_id)
            || self.exclusive_claiming_destinations.contains(dest_id)
            || self.scheduled_dispatch.contains_key(dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.meta_dispatching.contains(dest_id)
            || self
                .active_runs
                .values()
                .any(|e| e.run.destination_id() == dest_id && !e.is_restore())
    }

    /// Whether an exclusive run, exclusive preflight claim, or key flow holds `dest_id` (restores wait for it).
    pub(in crate::service) fn has_exclusive_run(&self, dest_id: &DestinationId) -> bool {
        self.exclusive_claiming_destinations.contains(dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.active_runs.values().any(|e| {
                e.run.destination_id() == dest_id
                    && (e.exclusive || matches!(e.run.kind(), RunKind::Maintenance))
            })
    }

    /// Whether a FUSE mount is active or starting on `dest_id`.
    pub(in crate::service) fn has_active_mount(&self, dest_id: &DestinationId) -> bool {
        self.mounted_destinations.contains(dest_id) || self.mounting_destinations.contains(dest_id)
    }

    /// Whether a conflicting mount, exclusive run, key flow, meta operation, or preflight claim
    /// currently prevents starting a new FUSE mount on `dest_id`.
    pub(in crate::service) fn is_busy_for_mount(&self, dest_id: &DestinationId) -> bool {
        self.has_active_mount(dest_id)
            || self.has_exclusive_run(dest_id)
            || self.has_active_meta(dest_id)
            || self.claiming_destinations.contains(dest_id)
    }

    /// Whether any run, claim, meta, restore, or mount currently uses `dest_id`.
    pub(in crate::service) fn destination_in_use(&self, dest_id: &DestinationId) -> bool {
        self.is_destination_busy(dest_id)
            || self.has_active_meta(dest_id)
            || self.has_restore_on(dest_id)
            || self.has_active_mount(dest_id)
    }

    /// Whether any active run, preflight claim, metadata dispatch/recheck, restore claim,
    /// key flow, kit test, scheduled dispatch, or read-only connection verification holds
    /// `dest_id` (feeds `DestinationSummaryDto.busy` and eject guards).
    pub(in crate::service) fn has_any_activity(&self, dest_id: &DestinationId) -> bool {
        self.destination_in_use(dest_id)
            || self
                .active_runs
                .values()
                .any(|e| e.run.destination_id() == dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.kit_testing_destinations.contains(dest_id)
            || self.scheduled_dispatch.contains_key(dest_id)
            || self.has_verify_in_flight(dest_id)
    }

    /// Marks run `run_id` as holding the exclusive lock unless a restore, meta, mount, key flow,
    /// or recovery kit test holds `dest_id`.
    pub(in crate::service) fn claim_exclusive_phase(
        &mut self,
        run_id: &RunId,
        dest_id: &DestinationId,
    ) -> bool {
        if self.has_active_restore(dest_id)
            || self.has_active_meta(dest_id)
            || self.has_active_mount(dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.kit_testing_destinations.contains(dest_id)
        {
            return false;
        }
        if let Some(entry) = self.active_runs.get_mut(run_id) {
            entry.exclusive = true;
        }
        true
    }

    /// Lets metadata run `run_id` take the exclusive lock for its `forget` when alone on `dest_id`.
    pub(in crate::service) fn claim_meta_forget(
        &mut self,
        run_id: &RunId,
        dest_id: &DestinationId,
        stopping: bool,
    ) -> bool {
        let others = self
            .active_runs
            .iter()
            .any(|(id, e)| id != run_id && e.run.destination_id() == dest_id);
        if others
            || self.claiming_destinations.contains(dest_id)
            || self.exclusive_claiming_destinations.contains(dest_id)
            || self.scheduled_dispatch.contains_key(dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.kit_testing_destinations.contains(dest_id)
            || self.has_active_mount(dest_id)
            || stopping
        {
            return false;
        }
        match self.active_runs.get_mut(run_id) {
            Some(entry) => {
                entry.exclusive = true;
                true
            }
            None => false,
        }
    }

    /// Registers `run` as an active run and returns its [`CancelHandle`].
    pub(in crate::service) fn insert_active_run(
        &mut self,
        run: &Run,
        backup_id: Option<&BackupId>,
        display_name: &str,
        progress: ActiveRunProgressDto,
    ) -> CancelHandle {
        let cancel = CancelHandle::new();
        let entry = ActiveRunEntry {
            run: run.clone(),
            backup_id: backup_id.cloned(),
            backup_name: display_name.to_string(),
            progress,
            cancel: cancel.clone(),
            interruption: None,
            exclusive: false,
        };
        self.active_runs.insert(run.id().clone(), entry);
        cancel
    }

    /// Marks every active run with `interruption` and cancels all active runs.
    pub(in crate::service) fn interrupt_and_cancel_all(&mut self, interruption: Interruption) {
        for entry in self.active_runs.values_mut() {
            entry.interruption = Some(interruption);
        }
        self.cancel_all();
    }

    /// Cancels all active runs without setting an interruption reason.
    pub(in crate::service) fn cancel_all(&self) -> bool {
        let mut any = false;
        for entry in self.active_runs.values() {
            entry.cancel.cancel();
            any = true;
        }
        any
    }

    /// Records the start of a read-only connection verification for `dest_id`.
    pub(in crate::service) fn begin_verify(&mut self, dest_id: DestinationId) {
        *self.verify_in_flight.entry(dest_id).or_insert(0) += 1;
    }

    /// Records the end of a read-only connection verification for `dest_id`.
    pub(in crate::service) fn end_verify(&mut self, dest_id: &DestinationId) {
        let count = self.verify_in_flight.get_mut(dest_id);
        debug_assert!(count.as_ref().is_some_and(|n| **n > 0));
        if let Some(n) = count {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.verify_in_flight.remove(dest_id);
            }
        }
    }

    /// Whether a read-only connection verification is currently running for `dest_id`.
    pub(in crate::service) fn has_verify_in_flight(&self, dest_id: &DestinationId) -> bool {
        self.verify_in_flight.get(dest_id).is_some_and(|&n| n > 0)
    }

    /// Number of read-only connection verifications currently running for `dest_id`.
    #[cfg(test)]
    pub(in crate::service) fn verify_in_flight_count(&self, dest_id: &DestinationId) -> usize {
        self.verify_in_flight.get(dest_id).copied().unwrap_or(0)
    }

    /// Refuses while `dest_id` (or its backing removable drive) is being ejected.
    pub(in crate::service) fn refuse_while_ejecting(
        &self,
        dest_id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        if self.ejecting_destinations.contains(dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "destination {dest_id} is currently being ejected"
            )));
        }
        Ok(())
    }

    /// Whether any active run or destination claim is still in flight (shutdown wait check).
    pub(in crate::service) fn has_in_flight_runs_or_claims(&self) -> bool {
        !self.active_runs.is_empty()
            || !self.claiming_destinations.is_empty()
            || !self.exclusive_claiming_destinations.is_empty()
            || !self.verify_in_flight.is_empty()
            || !self.mounting_destinations.is_empty()
            || !self.sftp_setups.is_empty()
    }

    /// Whether any run, claim, key flow, kit test, metadata dispatch, restore, scheduled dispatch,
    /// SFTP setup, or destination connection is active (binary-replacement re-exec check).
    pub(in crate::service) fn has_any_active_work(&self) -> bool {
        !self.active_runs.is_empty()
            || !self.claiming_destinations.is_empty()
            || !self.exclusive_claiming_destinations.is_empty()
            || !self.verify_in_flight.is_empty()
            || !self.key_flow_destinations.is_empty()
            || !self.kit_testing_destinations.is_empty()
            || !self.meta_dispatching.is_empty()
            || !self.restore_claims.is_empty()
            || !self.scheduled_dispatch.is_empty()
            || !self.connecting_dest_ids.is_empty()
            || !self.mounted_destinations.is_empty()
            || !self.mounting_destinations.is_empty()
            || !self.sftp_setups.is_empty()
    }

    /// Refuses while a restore on `dest_id` starts, waits, or runs.
    pub(in crate::service) fn refuse_while_restoring(
        &self,
        dest_id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        if self.has_restore_on(dest_id) {
            return Err(KesticServiceErr::RestoreRunning(format!(
                "a restore from destination {dest_id} runs or waits"
            )));
        }
        Ok(())
    }

    /// Refuses exclusive operations while `dest_id` is mounted or mounting via FUSE.
    pub(in crate::service) fn refuse_while_mounted(
        &self,
        dest_id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        if self.has_active_mount(dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "destination {dest_id} is currently mounted as a folder"
            )));
        }
        Ok(())
    }

    /// Refuses while a key flow changes repository keys on `dest_id`.
    pub(in crate::service) fn refuse_while_key_flow(
        &self,
        dest_id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        if self.key_flow_destinations.contains(dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "the keys of destination {dest_id} are being changed"
            )));
        }
        Ok(())
    }

    /// Refuses while a recovery kit verification (`TestRecoveryKit`) runs on `dest_id`.
    pub(in crate::service) fn refuse_while_kit_testing(
        &self,
        dest_id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        if self.kit_testing_destinations.contains(dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "the recovery kit of destination {dest_id} is being tested"
            )));
        }
        Ok(())
    }

    /// Refuses while a metadata snapshot run or dispatch holds `dest`.
    pub(in crate::service) fn refuse_while_meta(
        &self,
        dest: &Destination,
    ) -> Result<(), KesticServiceErr> {
        if self.has_active_meta(&dest.id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "the metadata snapshot of destination '{}' is being written",
                dest.name
            )));
        }
        Ok(())
    }

    /// Refuses while a backup, maintenance, adoption, or metadata run uses `dest_id`.
    pub(in crate::service) fn refuse_while_destination_active(
        &self,
        dest_id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        if self.is_destination_busy(dest_id) || self.has_active_meta(dest_id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "a run is already active on destination {dest_id}"
            )));
        }
        Ok(())
    }

    /// Records `RestoreClaim` for `run_id`.
    pub(in crate::service) fn insert_restore_claim(&mut self, run_id: RunId, claim: RestoreClaim) {
        self.restore_claims.insert(run_id, claim);
    }

    /// Releases `RestoreClaim` for `run_id`.
    pub(in crate::service) fn release_restore(&mut self, run_id: &RunId) {
        self.restore_claims.remove(run_id);
    }
}

#[cfg(test)]
mod tests;
