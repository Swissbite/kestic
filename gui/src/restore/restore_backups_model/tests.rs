// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for [`super::restore_backup_subtitle`].

use super::*;
use kestic_daemon::dbus_api::{BackupSnapshotCountDto, DestinationSnapshotsDto};

#[test]
fn subtitle_shows_destination_name_when_not_loaded_and_not_loading() {
    assert_eq!(
        restore_backup_subtitle("b1", "NAS", None, false),
        "NAS",
        "unloaded backup row shows destination name without loading"
    );
}

#[test]
fn subtitle_shows_loading_only_while_overview_loading() {
    assert_eq!(
        restore_backup_subtitle("b1", "NAS", None, true),
        GuiText::LoadingSnapshots.text(),
        "backup row shows Loading snapshots while overview is loading"
    );
}

#[test]
fn subtitle_shows_cached_snapshot_count_when_loaded() {
    let dto = Ok(DestinationSnapshotsDto {
        destination_id: "d1".to_string(),
        error_kind: None,
        error_detail: None,
        backups: vec![BackupSnapshotCountDto {
            backup_id: "b1".to_string(),
            backup_name: "Home".to_string(),
            count: 3,
            latest_time: None,
        }],
        unassigned: Vec::new(),
        orphaned: Vec::new(),
        described: Vec::new(),
    });
    assert_eq!(
        restore_backup_subtitle("b1", "NAS", Some(&dto), false),
        snapshot_count_text(3),
        "loaded backup row shows cached snapshot count"
    );
}
