// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX-Qt `RestoreGroupsModel` implementation: the further snapshots of the restore area
//! («Other snapshots»): unassigned snapshots, orphaned backups and backups that are not
//! configured here, each over all destinations.

use super::restore_backups_model::destination_error_text;
use crate::backend::restore::{restore_cache, without_own_backup};
use crate::i18n::{i18n, i18np};
use crate::state_cache::shared_state;
use crate::ui_texts::{GuiText, snapshot_count_text};
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QVariant};
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::DestinationSnapshotsDto;
use std::collections::HashMap;

/// A group of further snapshots; its code is the `group` of the snapshot list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SnapshotGroup {
    /// Snapshots without a unique Kestic tag.
    Unassigned,
    /// Snapshots of a backup that neither the configuration nor a metadata snapshot knows.
    Orphaned,
    /// Snapshots of a backup that is not configured here but described by a metadata snapshot.
    Described,
}

impl SnapshotGroup {
    pub(super) fn parse(code: &str) -> Option<Self> {
        match code {
            "unassigned" => Some(Self::Unassigned),
            "orphaned" => Some(Self::Orphaned),
            "described" => Some(Self::Described),
            _ => None,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::Unassigned => "unassigned",
            Self::Orphaned => "orphaned",
            Self::Described => "described",
        }
    }

    /// Name of the group in the restore area; also the title of its snapshot list.
    fn name(self) -> String {
        match self {
            Self::Unassigned => i18n("Unassigned").to_string(),
            Self::Orphaned => i18n("Orphaned").to_string(),
            Self::Described => i18n("Backups not configured here").to_string(),
        }
    }

    fn icon_name(self) -> &'static str {
        match self {
            Self::Unassigned => "dialog-question-symbolic",
            Self::Orphaned => "dialog-warning-symbolic",
            Self::Described => "dialog-information-symbolic",
        }
    }

    /// Number of entries the group shows in one destination: snapshots for unassigned ones,
    /// backups otherwise.
    fn count_in(self, dto: &DestinationSnapshotsDto) -> usize {
        match self {
            Self::Unassigned => dto.unassigned.len(),
            Self::Orphaned => dto.orphaned.len(),
            Self::Described => dto.described.len(),
        }
    }

    fn count_text(self, count: usize) -> String {
        match self {
            Self::Unassigned => i18np(
                "%1 snapshot without a unique Kestic tag",
                "%1 snapshots without a unique Kestic tag",
                count,
                &[],
            ),
            Self::Orphaned => i18np(
                "%1 backup without description",
                "%1 backups without description",
                count,
                &[],
            ),
            Self::Described => i18np(
                "%1 backup with description",
                "%1 backups with description",
                count,
                &[],
            ),
        }
    }

    /// The second line of the group's row: what its term means.
    fn explanation(self) -> String {
        match self {
            Self::Unassigned => {
                i18n("Snapshots without a unique Kestic tag, e.g. from a script").to_string()
            }
            Self::Orphaned => {
                i18n("Kestic snapshots of a backup that no longer exists anywhere").to_string()
            }
            Self::Described => {
                i18n("Backups of other computers that you can take over").to_string()
            }
        }
    }
}

model_row!(RestoreGroupRow {
    group: String => "group",
    name: String => "name",
    subtitle: String => "subtitle",
    explanation: String => "explanation",
    icon_name: String => "iconName",
});

#[derive(Default)]
pub struct RestoreGroupsModelRust {
    rows: Vec<RestoreGroupRow>,
}

/// What one destination answered: its ID, its listing (`None`: not answered yet) and the names
/// of its backups that are not configured here.
struct LoadedDestination<'a> {
    listed: Option<&'a Result<DestinationSnapshotsDto, String>>,
    names: Option<&'a HashMap<String, String>>,
}

/// The `group` code of the snapshot list for the backup `backup_id` of another computer on
/// destination `dest_id`.
fn described_backup_code(dest_id: &str, backup_id: &str) -> String {
    format!("described:{dest_id}:{backup_id}")
}

/// The rows of «Other snapshots» for the destinations `loaded`, in the order of the
/// configuration. Without destinations there are none. A group shows only when it has entries,
/// or while that is not known yet: during loading, or when a destination could not be listed.
/// Backups not configured here only show when there are some; while `without_own_backup`, each
/// of them is a row of its own at the top, with its name and computer.
fn group_rows(loaded: &[LoadedDestination<'_>], without_own_backup: bool) -> Vec<RestoreGroupRow> {
    if loaded.is_empty() {
        return Vec::new();
    }
    let loading = loaded.iter().any(|d| d.listed.is_none());
    let listed: Vec<(&DestinationSnapshotsDto, Option<&HashMap<String, String>>)> = loaded
        .iter()
        .filter_map(|d| match d.listed {
            Some(Ok(dto)) if dto.error_kind.is_none() => Some((dto, d.names)),
            _ => None,
        })
        .collect();
    let failure = loaded
        .iter()
        .filter_map(|d| d.listed)
        .find_map(failure_text);
    let count = |group: SnapshotGroup| listed.iter().map(|(dto, _)| group.count_in(dto)).sum();
    let mut rows = Vec::new();
    if without_own_backup && !loading {
        rows.extend(described_backup_rows(&listed));
    }
    for group in [
        SnapshotGroup::Unassigned,
        SnapshotGroup::Orphaned,
        SnapshotGroup::Described,
    ] {
        let n: usize = count(group);
        let subtitle = if loading {
            GuiText::LoadingSnapshots.text()
        } else if n > 0 {
            group.count_text(n)
        } else if let Some(text) = &failure {
            text.clone()
        } else {
            continue;
        };
        if group == SnapshotGroup::Described && (loading || n == 0 || without_own_backup) {
            continue;
        }
        rows.push(RestoreGroupRow {
            group: group.code().to_string(),
            name: group.name(),
            subtitle,
            explanation: group.explanation(),
            icon_name: group.icon_name().to_string(),
        });
    }
    rows
}

fn check_overview_row() -> RestoreGroupRow {
    RestoreGroupRow {
        group: "check_overview".to_string(),
        name: GuiText::CheckOtherSnapshots.text(),
        subtitle: GuiText::CheckOtherSnapshotsSubtitle.text(),
        explanation: String::new(),
        icon_name: "view-refresh-symbolic".to_string(),
    }
}

fn compute_group_rows(
    loaded: &[LoadedDestination<'_>],
    without_own_backup: bool,
    overview_loading: bool,
) -> Vec<RestoreGroupRow> {
    if loaded.is_empty() {
        return Vec::new();
    }
    if !overview_loading && loaded.iter().any(|d| d.listed.is_none()) {
        let cached: Vec<LoadedDestination<'_>> = loaded
            .iter()
            .filter(|d| d.listed.is_some())
            .map(|d| LoadedDestination {
                listed: d.listed,
                names: d.names,
            })
            .collect();
        let mut rows = group_rows(&cached, without_own_backup);
        rows.push(check_overview_row());
        return rows;
    }
    group_rows(loaded, without_own_backup)
}

/// One row per backup of another computer in the destinations `listed`, named after its
/// metadata snapshot.
fn described_backup_rows(
    listed: &[(&DestinationSnapshotsDto, Option<&HashMap<String, String>>)],
) -> Vec<RestoreGroupRow> {
    listed
        .iter()
        .flat_map(|(dto, names)| {
            dto.described.iter().filter(|d| d.count > 0).map(move |d| {
                let name = names
                    .and_then(|n| n.get(&d.backup_id))
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .unwrap_or_else(|| i18n("Backup without a readable description").to_string());
                let subtitle = match d.latest_hostname.as_deref().filter(|h| !h.is_empty()) {
                    Some(host) => i18np(
                        "%1 snapshot from computer ‘%2’",
                        "%1 snapshots from computer ‘%2’",
                        d.count,
                        &[host],
                    ),
                    None => snapshot_count_text(d.count),
                };
                RestoreGroupRow {
                    group: described_backup_code(&dto.destination_id, &d.backup_id),
                    name,
                    subtitle,
                    explanation: GuiText::BackupNotConfiguredHere.text(),
                    icon_name: SnapshotGroup::Described.icon_name().to_string(),
                }
            })
        })
        .collect()
}

/// Why a destination could not be listed; `None` when it was.
fn failure_text(result: &Result<DestinationSnapshotsDto, String>) -> Option<String> {
    match result {
        Err(err) => Some(err.clone()),
        Ok(dto) => destination_error_text(dto),
    }
}

impl RestoreGroupsModelRust {
    fn compute_rows(&self) -> Vec<RestoreGroupRow> {
        let dest_ids: Vec<String> =
            shared_state()
                .lock_unpoisoned()
                .state
                .as_ref()
                .map_or_else(Vec::new, |s| {
                    s.config
                        .destinations
                        .iter()
                        .map(|d| d.id.as_str().to_string())
                        .collect()
                });
        let without_own = without_own_backup();
        let cache = restore_cache().lock_unpoisoned();
        let loaded: Vec<LoadedDestination<'_>> = dest_ids
            .iter()
            .map(|id| LoadedDestination {
                listed: cache.destinations.get(id),
                names: cache.described_names.get(id),
            })
            .collect();
        compute_group_rows(&loaded, without_own, cache.is_overview_loading())
    }
}

list_model!(
    RestoreGroupsModel,
    RestoreGroupRow,
    same: |a, b| a.group == b.group,
    begin_reset: begin_reset_restore_groups,
    end_reset: end_reset_restore_groups,
    index: index_restore_groups,
    changed: data_changed_restore_groups,
);

#[cfg(test)]
mod tests;
