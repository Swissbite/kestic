// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX-Qt `RestoreBackupsModel` implementation: the backups of the restore area («Which
//! backup?») with the number of snapshots on their destination.

use crate::backend::restore::restore_cache;
use crate::i18n::tr;
use crate::models::qobject;
use crate::shared::rows::{id_at, row_of};
use crate::state_cache::shared_state;
use crate::ui_texts::{GuiText, snapshot_count_text};
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::DestinationSnapshotsDto;
use kestic_i18n::codes::ErrorKind;

model_row!(RestoreBackupRow {
    backup_id: String => "backupId",
    name: String => "name",
    subtitle: String => "subtitle",
});

#[derive(Default)]
pub struct RestoreBackupsModelRust {
    rows: Vec<RestoreBackupRow>,
}

/// Why the snapshots of a destination could not be listed; `None` when they were.
pub(super) fn destination_error_text(dto: &DestinationSnapshotsDto) -> Option<String> {
    match dto.error_kind? {
        ErrorKind::Unknown => Some(dto.error_detail.clone().unwrap_or_default()),
        kind => Some(tr(&kind.message(None, false))),
    }
}

/// Second line of a backup in the restore area: its number of snapshots, «loading», the
/// destination name before the overview is loaded, or why the destination could not be read.
fn restore_backup_subtitle(
    backup_id: &str,
    destination_name: &str,
    destination: Option<&Result<DestinationSnapshotsDto, String>>,
    overview_loading: bool,
) -> String {
    match destination {
        None if overview_loading => GuiText::LoadingSnapshots.text(),
        None => destination_name.to_string(),
        Some(Err(err)) => err.clone(),
        Some(Ok(dto)) => destination_error_text(dto).unwrap_or_else(|| {
            let count = dto
                .backups
                .iter()
                .find(|b| b.backup_id == backup_id)
                .map_or(0, |b| b.count);
            snapshot_count_text(count)
        }),
    }
}

impl RestoreBackupsModelRust {
    fn compute_rows(&self) -> Vec<RestoreBackupRow> {
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = &guard.state else {
            return Vec::new();
        };
        let cache = restore_cache().lock_unpoisoned();
        state
            .backups
            .iter()
            .map(|b| {
                let dest_id = b.backup.destination_id.as_str();
                RestoreBackupRow {
                    backup_id: b.backup.id.as_str().to_string(),
                    name: b.backup.name.clone(),
                    subtitle: restore_backup_subtitle(
                        b.backup.id.as_str(),
                        &b.destination_name,
                        cache.destinations.get(dest_id),
                        cache.is_overview_loading(),
                    ),
                }
            })
            .collect()
    }
}

impl qobject::RestoreBackupsModel {
    pub(crate) fn row_of(&self, backup_id: &QString) -> i32 {
        let id = backup_id.to_string();
        row_of(&self.rows, |r| r.backup_id == id)
    }

    pub(crate) fn id_at(&self, row: i32) -> QString {
        id_at(&self.rows, row, |r| &r.backup_id)
    }
}

list_model!(
    RestoreBackupsModel,
    RestoreBackupRow,
    same: |a, b| a.backup_id == b.backup_id,
    begin_reset: begin_reset_restore_backups,
    end_reset: end_reset_restore_backups,
    index: index_restore_backups,
    changed: data_changed_restore_backups,
);

#[cfg(test)]
mod tests;
