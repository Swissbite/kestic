// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Short-lived, in-memory workflow state for [`super::DaemonCore`]: pending old-daily-key offers,
//! dry-run & retention previews, snapshot queries, restic installations, pending restores, and the
//! queued backup FIFO.

use crate::service::backup::previews::PreviewEntry;
use crate::service::destination::connect::OldDailyKeyOffer;
use crate::service::foreign_cleanup::ForeignCleanupPreviewEntry;
use crate::service::restic_install::{InstallMap, LeftoverSweep};
use crate::service::restore::runner::PendingRestore;
use crate::service::restore::snapshot_queries::SharedResult;
use crate::service::snapshot_delete::DeletePreviewEntry;
use kestic_core::backup::{BackupDryRunResult, ForgetPreviewResult};
use kestic_core::model::{BackupId, DestinationId, OfferToken, RunId};
use kestic_core::snapshot::query_list::{QueryLimits, QueryStore};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use time::OffsetDateTime;

/// Ephemeral in-memory workflow state owned by `DaemonCore`.
pub(in crate::service) struct EphemeralWorkflows {
    /// Short-lived single-use offers to remove an old everyday key after connecting with a
    /// recovery passphrase.
    pub(in crate::service) old_daily_key_offers: BTreeMap<OfferToken, OldDailyKeyOffer>,
    pub(in crate::service) dry_runs: HashMap<String, PreviewEntry<BackupDryRunResult>>,
    pub(in crate::service) retention_previews: HashMap<String, PreviewEntry<ForgetPreviewResult>>,
    pub(in crate::service) delete_previews: HashMap<String, DeletePreviewEntry>,
    pub(in crate::service) foreign_cleanup_previews: HashMap<String, ForeignCleanupPreviewEntry>,
    pub(in crate::service) snapshot_queries: QueryStore<SharedResult>,
    /// Installations of the restic managed by Kestic by `install_id`.
    pub(in crate::service) restic_installs: InstallMap,
    /// Removal of what an interrupted installation of an earlier daemon left behind.
    pub(in crate::service) install_leftovers: LeftoverSweep,
    /// Restores waiting for maintenance of their destination to end.
    pub(in crate::service) pending_restores: Vec<PendingRestore>,
    pub(in crate::service) queued_backups: VecDeque<BackupId>,
    /// `OnConnect` backups armed by a `disconnected -> connected` transition, mapped to the
    /// `armed_at` timestamp used as a stable `due_slot` across transient backoff retries.
    pub(in crate::service) armed_on_connect: HashMap<BackupId, OffsetDateTime>,
    /// Removable destinations waiting to emit `RemovableBackupFinished` once active/queued
    /// backups and follow-up work on that destination finish.
    pub(in crate::service) pending_removable_safe_notice: HashSet<DestinationId>,
}

impl EphemeralWorkflows {
    /// Creates an empty ephemeral workflow store configured with `query_limits`.
    pub(in crate::service) fn new(query_limits: QueryLimits) -> Self {
        Self {
            old_daily_key_offers: BTreeMap::new(),
            dry_runs: HashMap::new(),
            retention_previews: HashMap::new(),
            delete_previews: HashMap::new(),
            foreign_cleanup_previews: HashMap::new(),
            snapshot_queries: QueryStore::new(query_limits),
            restic_installs: HashMap::new(),
            install_leftovers: LeftoverSweep::default(),
            pending_restores: Vec::new(),
            queued_backups: VecDeque::new(),
            armed_on_connect: HashMap::new(),
            pending_removable_safe_notice: HashSet::new(),
        }
    }

    /// Drops expired old-daily-key offers (zeroizing their recovery passphrases on drop).
    pub(in crate::service) fn prune_expired_offers(&mut self, now: OffsetDateTime) {
        self.old_daily_key_offers
            .retain(|_, offer| offer.expires_at > now);
    }

    /// Drops all old-daily-key offers belonging to `dest_id`.
    pub(in crate::service) fn clear_offers_for(&mut self, dest_id: &DestinationId) {
        self.old_daily_key_offers
            .retain(|_, offer| &offer.dest_id != dest_id);
    }

    /// Enqueues `backup_id` at the tail if not already queued.
    pub(in crate::service) fn enqueue_backup(&mut self, backup_id: BackupId) {
        if !self.queued_backups.contains(&backup_id) {
            self.queued_backups.push_back(backup_id);
        }
    }

    /// Removes `backup_id` from the queue if present.
    pub(in crate::service) fn remove_queued_backup(&mut self, backup_id: &BackupId) {
        self.queued_backups.retain(|id| id != backup_id);
    }

    /// Removes and returns the pending restore for `run_id`, if any.
    pub(in crate::service) fn take_pending_restore(
        &mut self,
        run_id: &RunId,
    ) -> Option<PendingRestore> {
        let pos = self
            .pending_restores
            .iter()
            .position(|p| p.run.id() == run_id)?;
        Some(self.pending_restores.remove(pos))
    }
}

#[cfg(test)]
mod tests;
