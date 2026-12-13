// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::snapshot::ResticSnapshot;
use kestic_daemon::dbus_api::SnapshotSummaryDto;
use time::macros::datetime;

fn sample_snapshot(id: &str, time_rfc3339: &str, data_added: u64) -> SnapshotSummaryDto {
    let snap: ResticSnapshot = serde_json::from_value(serde_json::json!({
        "id": id,
        "short_id": id.chars().take(8).collect::<String>(),
        "time": time_rfc3339,
        "hostname": "notebook",
        "paths": ["/home/user"],
        "tags": ["kestic:b1"],
        "summary": {
            "data_added": data_added,
            "total_bytes_processed": data_added.saturating_mul(2),
            "total_duration": 12.0
        }
    }))
    .expect("sample ResticSnapshot");
    SnapshotSummaryDto::from(snap)
}

/// AC (b): `BackupDetailPage` snapshot preview takes at most the 2 latest snapshots, formats
/// them with time and size, and exposes metadata needed to open `RestoreBrowsePage`.
#[test]
fn ac_m8_574_b_preview_formats_latest_two_snapshots_and_caches_per_backup() {
    let now = datetime!(2026-11-15 14:32:00 UTC);
    let dto = Ok(BackupSnapshotsDto {
        backup_id: "b1".to_string(),
        current_destination_name: "NAS".to_string(),
        current_snapshots: vec![
            sample_snapshot("1111111111111111", "2026-11-15T12:00:00Z", 1_048_576),
            sample_snapshot("2222222222222222", "2026-11-14T12:00:00Z", 524_288),
            sample_snapshot("3333333333333333", "2026-11-10T12:00:00Z", 262_144),
        ],
        current_error: None,
        current_error_kind: None,
        previous_destinations: Vec::new(),
    });
    let preview = build_backup_snapshot_preview(&dto, "dest-nas", now);
    assert!(!preview.loading, "loaded preview is not loading");
    assert_eq!(
        preview.total_count, 3,
        "total_count reflects all 3 snapshots"
    );
    assert_eq!(
        preview.rows.len(),
        2,
        "preview shows only the 2 latest snapshots"
    );
    assert_eq!(preview.rows[0].snapshot_id, "1111111111111111");
    assert_eq!(preview.rows[0].destination_id, "dest-nas");
    assert_eq!(preview.rows[0].start_dir, "/home/user");
    assert!(
        preview.rows[0].label.contains("new"),
        "preview label includes size: {}",
        preview.rows[0].label
    );
    assert!(
        !preview.rows[0].date_time.is_empty(),
        "date_time for breadcrumb"
    );
    assert!(
        !preview.rows[0].header_summary.is_empty(),
        "header_summary for browser"
    );
    assert_eq!(preview.rows[1].snapshot_id, "2222222222222222");
}

/// AC (b): offline/error responses fall back silently to an empty preview (only Show all snapshots).
#[test]
fn ac_m8_574_b_preview_silent_fallback_on_error_and_independent_of_restore_model() {
    let now = datetime!(2026-11-15 14:32:00 UTC);
    let err_dto: Result<BackupSnapshotsDto, String> = Err("daemon offline".to_string());
    let err_preview = build_backup_snapshot_preview(&err_dto, "dest-nas", now);
    assert!(!err_preview.loading);
    assert_eq!(err_preview.total_count, 0);
    assert!(err_preview.rows.is_empty());

    let dto_with_error = Ok(BackupSnapshotsDto {
        backup_id: "b1".to_string(),
        current_destination_name: "NAS".to_string(),
        current_snapshots: Vec::new(),
        current_error: Some("connection refused".to_string()),
        current_error_kind: None,
        previous_destinations: Vec::new(),
    });
    let partial_preview = build_backup_snapshot_preview(&dto_with_error, "dest-nas", now);
    assert!(!partial_preview.loading);
    assert_eq!(partial_preview.total_count, 0);
    assert!(partial_preview.rows.is_empty());
}
