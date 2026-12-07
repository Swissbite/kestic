// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether the snapshot of a backup's last successful run is still in the destination: the
//! repository can change from outside (`restic forget` in a shell), and the history alone would
//! keep calling the backup «backed up».

use crate::model::{BackupId, DestinationId, Run, RunKind, RunStatus};
use crate::snapshot::ResticSnapshot;
use std::collections::HashMap;
use time::{Duration, OffsetDateTime};

/// How far a snapshot's time may lie outside its run and still belong to it: restic and Kestic
/// read the system clock at different moments, and the clock may be adjusted during a run.
const RUN_TIME_TOLERANCE: Duration = Duration::minutes(2);

/// The snapshot a backup's last successful run made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedSnapshot {
    pub backup_id: BackupId,
    pub destination_id: DestinationId,
    pub snapshot_id: String,
    /// Start of the run that made it.
    pub(super) run_started_at: OffsetDateTime,
    /// End of that run (its start while it has none).
    pub(super) run_finished_at: OffsetDateTime,
}

/// The snapshot recorded by the newest Ok or Warning backup run of `backup_id` (the run behind
/// `last_successful_backup_at`); `None` without such a run or when that run recorded no
/// snapshot ID.
///
/// `runs` must be ordered newest first.
fn last_successful_snapshot(runs: &[Run], backup_id: &BackupId) -> Option<ExpectedSnapshot> {
    let run = runs.iter().find(|r| {
        matches!(&r.kind, RunKind::Backup { backup_id: id } if id == backup_id)
            && matches!(r.status, RunStatus::Ok | RunStatus::Warning)
    })?;
    let id = run.stats.as_ref()?.snapshot_id.as_deref()?;
    (!id.is_empty()).then(|| ExpectedSnapshot {
        backup_id: backup_id.clone(),
        destination_id: run.destination_id.clone(),
        snapshot_id: id.to_string(),
        run_started_at: run.started_at,
        run_finished_at: run.finished_at.unwrap_or(run.started_at),
    })
}

/// Whether the snapshot `expected` is among `listed`: by its ID (which may be abbreviated), as
/// the `original` of a snapshot `restic rewrite` made from it, or as a rewritten snapshot whose
/// time lies in the run (a second rewrite names only the first rewrite as `original`, but keeps
/// the time).
fn snapshot_listed(expected: &ExpectedSnapshot, listed: &[ResticSnapshot]) -> bool {
    let id = expected.snapshot_id.as_str();
    let from = expected.run_started_at - RUN_TIME_TOLERANCE;
    let until = expected.run_finished_at + RUN_TIME_TOLERANCE;
    !id.is_empty()
        && listed.iter().any(|s| {
            s.id.starts_with(id)
                || s.original.as_deref().is_some_and(|o| o.starts_with(id))
                || (s.original.is_some()
                    && s.parsed_time().is_some_and(|t| from <= t && t <= until))
        })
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
        .filter_map(|backup_id| last_successful_snapshot(runs, backup_id))
        .filter(|e| &e.destination_id == destination)
        .collect()
}

/// The snapshot of a backup's last success is missing from its destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingLastSnapshot {
    /// Time of the newest snapshot of the backup that the list still contained; `None` when
    /// none is left.
    pub newest_existing_at: Option<OffsetDateTime>,
}

/// A missing last-success snapshot as recorded from a list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Recorded {
    destination_id: DestinationId,
    snapshot_id: String,
    missing: MissingLastSnapshot,
}

/// Last-success snapshots a snapshot list of their destination did not contain, per backup.
/// Kept in memory only: after a restart nothing counts as missing until the next list.
#[derive(Debug, Default)]
pub struct MissingSnapshots {
    by_backup: HashMap<BackupId, Recorded>,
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
            if snapshot_listed(e, &own) {
                changed |= self.by_backup.remove(&e.backup_id).is_some();
            } else {
                let missing = Recorded {
                    destination_id: e.destination_id.clone(),
                    snapshot_id: e.snapshot_id.clone(),
                    missing: MissingLastSnapshot {
                        newest_existing_at: own
                            .iter()
                            .filter_map(ResticSnapshot::parsed_time)
                            .max(),
                    },
                };
                changed |= self
                    .by_backup
                    .insert(e.backup_id.clone(), missing.clone())
                    .as_ref()
                    != Some(&missing);
            }
        }
        changed
    }

    /// Whether the snapshot of the last success of `backup_id` (newest-first `runs`) was
    /// missing from the latest list of `destination`, the backup's current destination, and
    /// what that list still held of the backup.
    pub fn missing(
        &self,
        runs: &[Run],
        backup_id: &BackupId,
        destination: &DestinationId,
    ) -> Option<MissingLastSnapshot> {
        let recorded = self.by_backup.get(backup_id)?;
        let still_last = last_successful_snapshot(runs, backup_id).is_some_and(|e| {
            e.destination_id == recorded.destination_id && e.snapshot_id == recorded.snapshot_id
        });
        (&recorded.destination_id == destination && still_last).then_some(recorded.missing)
    }
}

#[cfg(test)]
mod tests;
