// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether the snapshot of a backup's last successful run is still in the destination: the
//! repository can change from outside (`restic forget` in a shell), and the history alone would
//! keep calling the backup «backed up».

use crate::model::{BackupId, DestinationId, Run, RunKind, RunStatus};
use crate::snapshot::ResticSnapshot;
use std::collections::HashMap;

/// Destination and snapshot ID recorded by the newest Ok or Warning backup run of `backup_id`
/// (the run behind `last_successful_backup_at`); `None` without such a run or when that run
/// recorded no snapshot ID.
///
/// `runs` must be ordered newest first.
pub fn last_successful_snapshot<'a>(
    runs: &'a [Run],
    backup_id: &BackupId,
) -> Option<(&'a DestinationId, &'a str)> {
    let run = runs.iter().find(|r| {
        matches!(&r.kind, RunKind::Backup { backup_id: id } if id == backup_id)
            && matches!(r.status, RunStatus::Ok | RunStatus::Warning)
    })?;
    let id = run.stats.as_ref()?.snapshot_id.as_deref()?;
    Some((&run.destination_id, id))
}

/// Whether `snapshot_id` is among `listed`: as a snapshot ID (`snapshot_id` may be abbreviated)
/// or as the `original` of a snapshot `restic rewrite` made from it.
pub fn snapshot_listed(snapshot_id: &str, listed: &[ResticSnapshot]) -> bool {
    !snapshot_id.is_empty()
        && listed.iter().any(|s| {
            s.id.starts_with(snapshot_id)
                || s.original
                    .as_deref()
                    .is_some_and(|o| o.starts_with(snapshot_id))
        })
}

/// The snapshot of a backup's last success to look for in a snapshot list of its destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedSnapshot {
    pub backup_id: BackupId,
    pub snapshot_id: String,
}

/// The snapshots to look for when the list of `destination` is read: for each of `backups`, the
/// snapshot of its last success, if that run wrote to `destination`.
pub fn expected_snapshots<'a>(
    runs: &[Run],
    backups: impl IntoIterator<Item = &'a BackupId>,
    destination: &DestinationId,
) -> Vec<ExpectedSnapshot> {
    backups
        .into_iter()
        .filter_map(|backup_id| {
            let (dest, snapshot_id) = last_successful_snapshot(runs, backup_id)?;
            (dest == destination).then(|| ExpectedSnapshot {
                backup_id: backup_id.clone(),
                snapshot_id: snapshot_id.to_string(),
            })
        })
        .collect()
}

/// Last-success snapshots a snapshot list of their destination did not contain, per backup.
/// Kept in memory only: after a restart nothing counts as missing until the next list.
#[derive(Debug, Default)]
pub struct MissingSnapshots {
    by_backup: HashMap<BackupId, String>,
}

impl MissingSnapshots {
    /// Records which of `expected` are not in `listed`, counting only the snapshots assigned to
    /// their backup (`configured`: IDs of the configured backups); returns whether anything
    /// changed.
    pub fn record(
        &mut self,
        expected: &[ExpectedSnapshot],
        listed: &[ResticSnapshot],
        configured: &[&str],
    ) -> bool {
        let mut changed = false;
        for e in expected {
            let own: Vec<ResticSnapshot> = listed
                .iter()
                .filter(|s| s.assigned_backup(configured) == Some(e.backup_id.as_str()))
                .cloned()
                .collect();
            if snapshot_listed(&e.snapshot_id, &own) {
                changed |= self.by_backup.remove(&e.backup_id).is_some();
            } else {
                changed |= self
                    .by_backup
                    .insert(e.backup_id.clone(), e.snapshot_id.clone())
                    .as_ref()
                    != Some(&e.snapshot_id);
            }
        }
        changed
    }

    /// Whether the snapshot of the last success of `backup_id` (newest-first `runs`) was
    /// missing from the latest list of its destination.
    pub fn is_missing(&self, runs: &[Run], backup_id: &BackupId) -> bool {
        self.by_backup.get(backup_id).is_some_and(|missing| {
            last_successful_snapshot(runs, backup_id).is_some_and(|(_, id)| id == missing)
        })
    }
}

#[cfg(test)]
mod tests;
