// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Comparing two snapshots with `restic diff --json <from> <to>`: the changed paths with the
//! kind of their change, and the counts of the statistics line.

use crate::backup::{BackupRunError, SnapshotListAccess, check_command_succeeded, run_streaming};
use crate::destination::{DEFAULT_CONNECT_TIMEOUT, preflight_check_destination};
use crate::restic::CancelHandle;
use crate::snapshot::query_list::{
    HeldResult, ListBuilder, ListEntry, ListPage, PageRequest, QueryList,
};
use kestic_i18n::codes::SnapshotChange;
use serde::{Deserialize, Serialize};

/// One changed path between two snapshots (`DiffChangeDto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffChange {
    /// Absolute path as restic reports it; a folder ends with `/`.
    pub path: String,
    pub change: SnapshotChange,
}

impl ListEntry for DiffChange {
    fn path(&self) -> &str {
        &self.path
    }

    fn kind_code(&self) -> Option<&str> {
        Some(self.change.as_str())
    }
}

/// The counts of the statistics line of `restic diff --json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffCounts {
    pub added_files: u64,
    pub removed_files: u64,
    pub changed_files: u64,
    pub bytes_added: u64,
    pub bytes_removed: u64,
}

/// The changes from one snapshot to another, sorted by path.
pub struct DiffResult {
    changes: QueryList<DiffChange>,
    /// Counts of the whole comparison, independent of any filter.
    pub counts: DiffCounts,
}

impl DiffResult {
    /// The page `request` asks for; the `kinds` filter compares [`SnapshotChange`] codes.
    pub fn page(&mut self, request: &PageRequest) -> ListPage<DiffChange> {
        self.changes.page(request)
    }

    /// All changes, held or not.
    #[cfg(test)]
    fn total(&self) -> u64 {
        self.changes.total()
    }

    /// Whether restic reported no change at all («no differences»): no change line and no
    /// added, removed or changed file in the statistics.
    pub fn identical(&self) -> bool {
        self.changes.total() == 0
            && self.counts.added_files == 0
            && self.counts.removed_files == 0
            && self.counts.changed_files == 0
    }
}

impl HeldResult for DiffResult {
    fn held_bytes(&self) -> u64 {
        self.changes.held_bytes()
    }
}

/// The kind of change of a `restic diff` modifier; `None` for a modifier without a letter
/// Kestic knows. restic combines letters for one path (`M?` is content changed with the same
/// metadata, `TU` a type change with metadata); the most telling letter decides: `?` before
/// `T` before `M`. `U` alone (only the metadata changed) appears only with `--metadata`, which
/// Kestic does not pass, and is ignored.
fn change_of_modifier(modifier: &str) -> Option<SnapshotChange> {
    match modifier {
        "+" => return Some(SnapshotChange::Added),
        "-" => return Some(SnapshotChange::Removed),
        _ => {}
    }
    [
        ('?', SnapshotChange::Bitrot),
        ('T', SnapshotChange::TypeChanged),
        ('M', SnapshotChange::Modified),
    ]
    .into_iter()
    .find(|(letter, _)| modifier.contains(*letter))
    .map(|(_, change)| change)
}

/// Arguments of `restic diff` from snapshot `from` to snapshot `to` (full IDs; `--json` comes
/// from the command spec).
pub fn diff_args(from: &str, to: &str) -> Vec<String> {
    vec![
        "diff".to_string(),
        "--no-lock".to_string(),
        from.to_string(),
        to.to_string(),
    ]
}

#[derive(Deserialize, Default)]
struct RawStats {
    #[serde(default)]
    files: u64,
    #[serde(default)]
    bytes: u64,
}

#[derive(Deserialize)]
struct RawLine {
    #[serde(default)]
    message_type: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    modifier: String,
    #[serde(default)]
    changed_files: u64,
    #[serde(default)]
    added: Option<RawStats>,
    #[serde(default)]
    removed: Option<RawStats>,
}

/// Turns the output lines of `restic diff --json` into the changes and the counts. Unknown
/// lines, message types, modifiers and fields are ignored.
pub struct DiffCollector {
    builder: ListBuilder<DiffChange>,
    counts: DiffCounts,
}

impl DiffCollector {
    /// Collects the changes; the list is dropped once it exceeds `limit_bytes`.
    pub fn new(limit_bytes: u64) -> Self {
        Self {
            builder: ListBuilder::new(limit_bytes),
            counts: DiffCounts::default(),
        }
    }

    pub fn push_line(&mut self, line: &str) {
        let Ok(raw) = serde_json::from_str::<RawLine>(line.trim()) else {
            return;
        };
        match raw.message_type.as_str() {
            "change" => {
                if let Some(change) = change_of_modifier(&raw.modifier)
                    && !raw.path.is_empty()
                {
                    self.builder.push(DiffChange {
                        path: raw.path,
                        change,
                    });
                }
            }
            "statistics" => {
                let added = raw.added.unwrap_or_default();
                let removed = raw.removed.unwrap_or_default();
                self.counts = DiffCounts {
                    added_files: added.files,
                    removed_files: removed.files,
                    changed_files: raw.changed_files,
                    bytes_added: added.bytes,
                    bytes_removed: removed.bytes,
                };
            }
            _ => {}
        }
    }

    pub fn finish(self) -> DiffResult {
        DiffResult {
            changes: self.builder.finish(),
            counts: self.counts,
        }
    }
}

/// Compares snapshot `from` with snapshot `to` (`restic diff --no-lock`), after the
/// reachability check of the destination. Both IDs must be full.
pub fn execute_diff(
    access: &SnapshotListAccess<'_>,
    from: &str,
    to: &str,
    cancel: Option<&CancelHandle>,
    limit_bytes: u64,
) -> Result<DiffResult, BackupRunError> {
    preflight_check_destination(access.destination, DEFAULT_CONNECT_TIMEOUT)?;
    let mut collector = DiffCollector::new(limit_bytes);
    let res = run_streaming(access, diff_args(from, to), cancel, &mut |line| {
        collector.push_line(line);
    })?;
    check_command_succeeded(&res)?;
    Ok(collector.finish())
}

#[cfg(test)]
mod tests;
