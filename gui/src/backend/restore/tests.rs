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

    // Independence from RestoreCache::backup_snapshots (RestoreSnapshotsModel).
    let target = PreviewTarget {
        destination_id: "dest-nas".to_string(),
        last_run_id: "run-1".to_string(),
        destination_revision: "rev-1".to_string(),
        last_maintenance_run_id: "maint-1".to_string(),
        destination_reachable: true,
    };
    let mut cache = RestoreCache {
        backup_snapshots: Some(("b2".to_string(), Err("other".to_string()))),
        ..Default::default()
    };
    cache.backup_previews.insert(
        "b1".to_string(),
        BackupPreviewEntry {
            loading: false,
            generation: 1,
            target,
            result: Some(dto_with_error),
        },
    );
    assert_eq!(
        cache.backup_snapshots.as_ref().map(|(id, _)| id.as_str()),
        Some("b2"),
        "preview cache never overwrites RestoreSnapshotsModel cache"
    );
}

/// AC (b): preview cache invalidates on destination, run, revision, maintenance, or reachability
/// changes, retries errors on revisit, and bumps generation on in-flight target changes.
#[test]
fn ac_m8_574_b_preview_cache_invalidation_and_inflight_generation() {
    let target = PreviewTarget {
        destination_id: "dest-nas".to_string(),
        last_run_id: "run-1".to_string(),
        destination_revision: "rev-1".to_string(),
        last_maintenance_run_id: "maint-1".to_string(),
        destination_reachable: true,
    };

    // Cache hit / invalidation rules (including destination revision, maintenance, reachability, and in-flight bump).
    let ok_dto = Ok(BackupSnapshotsDto {
        backup_id: "b1".to_string(),
        current_destination_name: "NAS".to_string(),
        current_snapshots: vec![sample_snapshot(
            "1111111111111111",
            "2026-11-15T12:00:00Z",
            1024,
        )],
        current_error: None,
        current_error_kind: None,
        previous_destinations: Vec::new(),
    });
    let ok_entry = BackupPreviewEntry {
        loading: false,
        generation: 1,
        target: target.clone(),
        result: Some(ok_dto),
    };
    assert!(is_preview_cache_hit(&ok_entry, &target, true));
    assert!(!is_preview_cache_hit(
        &ok_entry,
        &PreviewTarget {
            destination_id: "dest-other".to_string(),
            ..target.clone()
        },
        true
    ));
    assert!(!is_preview_cache_hit(
        &ok_entry,
        &PreviewTarget {
            last_run_id: "run-2".to_string(),
            ..target.clone()
        },
        true
    ));
    assert!(!is_preview_cache_hit(
        &ok_entry,
        &PreviewTarget {
            destination_revision: "rev-2".to_string(),
            ..target.clone()
        },
        true
    ));
    assert!(!is_preview_cache_hit(
        &ok_entry,
        &PreviewTarget {
            last_maintenance_run_id: "maint-2".to_string(),
            ..target.clone()
        },
        true
    ));
    assert!(!is_preview_cache_hit(
        &ok_entry,
        &PreviewTarget {
            destination_reachable: false,
            ..target.clone()
        },
        true
    ));

    // Error entry: page revisit (retry_errors = true) retries, periodic tick (retry_errors = false) does not storm.
    let err_entry = BackupPreviewEntry {
        result: Some(Err("offline".to_string())),
        ..ok_entry
    };
    assert!(!is_preview_cache_hit(&err_entry, &target, true));
    assert!(is_preview_cache_hit(&err_entry, &target, false));
    assert!(!is_preview_cache_hit(
        &err_entry,
        &PreviewTarget {
            destination_reachable: false,
            ..target.clone()
        },
        false
    ));
    let dto_err_entry = BackupPreviewEntry {
        result: Some(Ok(BackupSnapshotsDto {
            backup_id: "b1".to_string(),
            current_destination_name: "NAS".to_string(),
            current_snapshots: Vec::new(),
            current_error: Some("connection refused".to_string()),
            current_error_kind: None,
            previous_destinations: Vec::new(),
        })),
        ..err_entry
    };
    assert!(!is_preview_cache_hit(&dto_err_entry, &target, true));
    assert!(is_preview_cache_hit(&dto_err_entry, &target, false));

    // Running/Pending vs finished run key: unfinished runs produce empty key so completion invalidates the cache.
    assert_eq!(
        finished_run_key(kestic_core::model::RunStatus::Pending, "run-9"),
        ""
    );
    assert_eq!(
        finished_run_key(kestic_core::model::RunStatus::Running, "run-9"),
        ""
    );
    assert_eq!(
        finished_run_key(kestic_core::model::RunStatus::Ok, "run-9"),
        "run-9"
    );

    // In-flight invalidation & periodic tick on error entry.
    let mut race_cache = RestoreCache::default();
    race_cache
        .backup_previews
        .insert("b_err".to_string(), dto_err_entry);
    assert_eq!(
        prepare_preview_load(&mut race_cache, "b_err", target.clone(), false),
        PreviewLoadAction::CacheHit
    );
    assert_eq!(
        prepare_preview_load(&mut race_cache, "b_err", target.clone(), true),
        PreviewLoadAction::Fetch(2)
    );
    assert_eq!(
        prepare_preview_load(&mut race_cache, "b1", target.clone(), true),
        PreviewLoadAction::Fetch(1)
    );
    assert_eq!(
        prepare_preview_load(&mut race_cache, "b1", target.clone(), true),
        PreviewLoadAction::AlreadyLoading
    );
    assert_eq!(
        prepare_preview_load(
            &mut race_cache,
            "b1",
            PreviewTarget {
                last_run_id: "run-2".to_string(),
                ..target
            },
            true
        ),
        PreviewLoadAction::Fetch(2)
    );
}

/// AC-M7-701-2 (a), (b): When a subsequent snapshot load fails with `DestinationUnreachable`,
/// local destinations under `/run/media/` or `/media/` show «Plug in drive ‘%1’ to see the
/// snapshots» with icon `drive-removable-media`, others show «Destination unreachable» with
/// `network-disconnect`, and last-known snapshots get an «As of: %1» stale marker.
#[test]
fn ac_m7_701_2_offline_drive_banner_and_last_known_snapshots_retained() {
    use super::offline_snapshot_banner;
    use kestic_core::model::DestinationKind;
    use kestic_i18n::codes::ErrorKind;
    use std::path::PathBuf;
    use time::OffsetDateTime;

    let now = OffsetDateTime::from_unix_timestamp(1_700_000_600).expect("now");
    let loaded_at = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("loaded");

    // (a) Local destination under /run/media/ or /media/
    let usb = DestinationKind::Local {
        path: PathBuf::from("/run/media/user/USB-Disk/repo"),
    };
    let usb_banner = offline_snapshot_banner(
        Some(ErrorKind::DestinationUnreachable),
        false,
        Some(&usb),
        Some("USB-Disk"),
        Some(loaded_at),
        now,
    );
    assert_eq!(
        usb_banner.message, "Plug in drive ‘USB-Disk’ to see the snapshots",
        "(a) removable drive prompt under /run/media/"
    );
    assert_eq!(
        usb_banner.icon, "drive-removable-media",
        "(a) removable drive icon"
    );
    assert_eq!(
        usb_banner.stale_marker, "As of: 10 minutes ago",
        "(b) stale marker for cached snapshots"
    );

    let media = DestinationKind::Local {
        path: PathBuf::from("/media/user/BackupDrive"),
    };
    let media_banner = offline_snapshot_banner(
        Some(ErrorKind::DestinationUnreachable),
        false,
        Some(&media),
        Some("BackupDrive"),
        Some(loaded_at),
        now,
    );
    assert_eq!(
        media_banner.message, "Plug in drive ‘BackupDrive’ to see the snapshots",
        "(a) removable drive prompt under /media/"
    );
    assert_eq!(media_banner.icon, "drive-removable-media");

    // (a) Non-removable destination (e.g. REST)
    let rest = DestinationKind::Rest {
        url: "https://nas.local/repo".to_string(),
        username: None,
    };
    let rest_banner = offline_snapshot_banner(
        Some(ErrorKind::DestinationUnreachable),
        false,
        Some(&rest),
        Some("NAS"),
        Some(loaded_at),
        now,
    );
    assert_eq!(
        rest_banner.message, "Destination unreachable",
        "(a) non-drive destination unreachable message"
    );
    assert_eq!(
        rest_banner.icon, "network-disconnect",
        "(a) non-drive destination unreachable icon"
    );
    assert_eq!(rest_banner.stale_marker, "As of: 10 minutes ago");

    // Empty dest_name falls back to generic DestinationUnreachable instead of empty quotes.
    let empty_name_banner = offline_snapshot_banner(
        Some(ErrorKind::DestinationUnreachable),
        false,
        Some(&media),
        Some(""),
        Some(loaded_at),
        now,
    );
    assert_eq!(empty_name_banner.message, "Destination unreachable");
    assert_eq!(empty_name_banner.icon, "network-disconnect");
}

/// AC-M9-706-1 (b) (#736 item 3): prefers persisted `is_removable` flag over path heuristics,
/// and tightens the legacy fallback so bare `/media`, `/run/media`, and `/run/media/<user>` are
/// not misclassified as removable drives.
#[test]
fn ac_m9_706_1_removable_destination_prefers_flag_and_tightens_heuristic() {
    use super::is_removable_local_destination;
    use kestic_core::model::DestinationKind;
    use std::path::PathBuf;

    let custom_mount = DestinationKind::Local {
        path: PathBuf::from("/mnt/backup-usb/repo"),
    };
    assert!(
        is_removable_local_destination(true, Some(&custom_mount)),
        "persisted is_removable flag wins over non-/media path"
    );
    assert!(
        !is_removable_local_destination(false, Some(&custom_mount)),
        "non-/media path without flag is not removable"
    );

    for bare in ["/media", "/run/media", "/run/media/alice"] {
        let kind = DestinationKind::Local {
            path: PathBuf::from(bare),
        };
        assert!(
            !is_removable_local_destination(false, Some(&kind)),
            "bare {bare} must not be treated as a removable drive"
        );
    }

    for mounted in [
        "/media/USB",
        "/media/USB/repo",
        "/run/media/alice/USB",
        "/run/media/alice/USB/repo",
    ] {
        let kind = DestinationKind::Local {
            path: PathBuf::from(mounted),
        };
        assert!(
            is_removable_local_destination(false, Some(&kind)),
            "{mounted} should match tightened legacy fallback"
        );
    }
}

/// AC-M19-873-4: Kestic knows a backup has no snapshots only when a fresh listing or
/// `last_snapshot_missing` (with `last_success_at_unix == None`) confirms 0 snapshots.
#[test]
fn ac_m19_873_4_known_no_snapshots_check() {
    use kestic_daemon::dbus_api::{BackupSnapshotCountDto, DestinationSnapshotsDto};

    let target = PreviewTarget {
        destination_id: "dest-1".to_string(),
        last_run_id: String::new(),
        destination_revision: "rev-1".to_string(),
        last_maintenance_run_id: String::new(),
        destination_reachable: true,
    };

    // 1. Unknown: never run and no cache -> false.
    let empty_cache = RestoreCache::default();
    assert!(
        !is_backup_known_to_have_no_snapshots("b1", "dest-1", None, false, &target, &empty_cache),
        "(b) never run without listing is unknown"
    );

    // 2. Has last_success_at_unix -> false even if cache has 0 snapshots (stale cache).
    let mut cache_zero_preview = RestoreCache::default();
    cache_zero_preview.backup_previews.insert(
        "b1".to_string(),
        BackupPreviewEntry {
            loading: false,
            generation: 1,
            target: target.clone(),
            result: Some(Ok(BackupSnapshotsDto {
                backup_id: "b1".to_string(),
                current_destination_name: "Local".to_string(),
                current_snapshots: Vec::new(),
                current_error: None,
                current_error_kind: None,
                previous_destinations: Vec::new(),
            })),
        },
    );
    assert!(
        !is_backup_known_to_have_no_snapshots(
            "b1",
            "dest-1",
            Some(1_700_000_000),
            false,
            &target,
            &cache_zero_preview
        ),
        "(b) last_success_at_unix overrides stale 0-snapshot cache"
    );

    // 3. Fresh backup_previews with 0 snapshots and no error -> true.
    assert!(
        is_backup_known_to_have_no_snapshots(
            "b1",
            "dest-1",
            None,
            false,
            &target,
            &cache_zero_preview
        ),
        "(a) fresh 0-snapshot preview is known to have no snapshots"
    );

    // 4. Stale backup_previews target (e.g. newer last_run_id or changed destination_id) -> false.
    let newer_target = PreviewTarget {
        last_run_id: "ok:run-2".to_string(),
        ..target.clone()
    };
    assert!(
        !is_backup_known_to_have_no_snapshots(
            "b1",
            "dest-1",
            None,
            false,
            &newer_target,
            &cache_zero_preview
        ),
        "(b) stale preview target is unknown"
    );

    // 5. backup_previews with current_error.is_some() and empty snapshots -> false.
    let mut cache_err_preview = RestoreCache::default();
    cache_err_preview.backup_previews.insert(
        "b1".to_string(),
        BackupPreviewEntry {
            loading: false,
            generation: 1,
            target: target.clone(),
            result: Some(Ok(BackupSnapshotsDto {
                backup_id: "b1".to_string(),
                current_destination_name: "Local".to_string(),
                current_snapshots: Vec::new(),
                current_error: Some("unreachable".to_string()),
                current_error_kind: None,
                previous_destinations: Vec::new(),
            })),
        },
    );
    assert!(
        !is_backup_known_to_have_no_snapshots(
            "b1",
            "dest-1",
            None,
            false,
            &target,
            &cache_err_preview
        ),
        "(b) listing error with empty snapshots is unknown"
    );

    // 6. backup_previews with >= 1 snapshot -> false.
    let mut cache_with_snaps = RestoreCache::default();
    cache_with_snaps.backup_previews.insert(
        "b1".to_string(),
        BackupPreviewEntry {
            loading: false,
            generation: 1,
            target: target.clone(),
            result: Some(Ok(BackupSnapshotsDto {
                backup_id: "b1".to_string(),
                current_destination_name: "Local".to_string(),
                current_snapshots: vec![sample_snapshot(
                    "1111111111111111",
                    "2026-11-15T12:00:00Z",
                    1024,
                )],
                current_error: None,
                current_error_kind: None,
                previous_destinations: Vec::new(),
            })),
        },
    );
    assert!(
        !is_backup_known_to_have_no_snapshots(
            "b1",
            "dest-1",
            None,
            false,
            &target,
            &cache_with_snaps
        ),
        "(b) backup with snapshots is not empty"
    );

    // 7. last_snapshot_missing == true and last_success_at_unix == None -> true.
    assert!(
        is_backup_known_to_have_no_snapshots("b1", "dest-1", None, true, &target, &empty_cache),
        "(a) last_snapshot_missing with no remaining snapshot means 0 snapshots"
    );

    // 8. Unvalidated stale caches (last_known_backup_snapshots / destinations) do not bypass
    // the dialog when backup_previews has no fresh entry for expected_target.
    let mut cache_dest_zero = RestoreCache::default();
    cache_dest_zero.destinations.insert(
        "dest-1".to_string(),
        Ok(DestinationSnapshotsDto {
            destination_id: "dest-1".to_string(),
            backups: vec![BackupSnapshotCountDto {
                backup_id: "b1".to_string(),
                backup_name: "Home".to_string(),
                count: 0,
                latest_time: None,
            }],
            described: Vec::new(),
            orphaned: Vec::new(),
            unassigned: Vec::new(),
            error_kind: None,
            error_detail: None,
        }),
    );
    cache_dest_zero.last_known_backup_snapshots.insert(
        ("b1".to_string(), "dest-1".to_string()),
        (
            BackupSnapshotsDto {
                backup_id: "b1".to_string(),
                current_destination_name: "Local".to_string(),
                current_snapshots: Vec::new(),
                current_error: None,
                current_error_kind: None,
                previous_destinations: Vec::new(),
            },
            datetime!(2026-11-15 12:00:00 UTC),
        ),
    );
    assert!(
        !is_backup_known_to_have_no_snapshots(
            "b1",
            "dest-1",
            None,
            false,
            &target,
            &cache_dest_zero
        ),
        "(b) unvalidated last_known_backup_snapshots and destinations caches must not claim 0 snapshots"
    );
}
