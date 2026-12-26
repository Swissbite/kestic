// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::FakeClock;
use kestic_core::model::{Backup, Destination, DestinationKind, PendingReason, Source};
use time::macros::datetime;

#[test]
fn issue_376_1_backup_row_exposes_meta_pending() {
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/nas".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("b");
    let make_dto = |meta_pending: bool| -> BackupSummaryDto {
        serde_json::from_value(serde_json::json!({
            "backup": backup,
            "revision": "r1",
            "destination_name": "NAS",
            "last_run": null,
            "active_run": null,
            "availability": {
                "backup_id": backup.id.as_str(),
                "source_available": true,
                "destination_available": true,
                "available": true,
                "blocked_reason": null,
                "source_status": null
            },
            "is_overdue": false,
            "next_scheduled_at_unix": null,
            "last_success_at_unix": null,
            "has_error": false,
            "error_kind": null,
            "error_detail": null,
            "error_exit_code": null,
            "error_action": null,
            "pending_forget": false,
            "nested_warnings": [],
            "exclude_lint_warnings": [],
            "is_paused": false,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "pending_primary_code": null,
            "pending_reason_codes": [],
            "pending_retry_at_unix": null,
            "snapshot_missing": false,
            "unreadable_files": [],
            "meta_pending": meta_pending
        }))
        .expect("dto")
    };

    let now = datetime!(2026-12-01 12:00:00 UTC);
    let row_pending = build_backup_row(&make_dto(true), None, None, now, 7, true);
    assert!(row_pending.meta_pending, "(a) meta_pending=true propagates");

    let row_synced = build_backup_row(&make_dto(false), None, None, now, 7, true);
    assert!(
        !row_synced.meta_pending,
        "(a) meta_pending=false propagates"
    );
}

#[test]
fn issue_556_backup_row_exposes_last_run_id() {
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/nas".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("b");
    let clock = FakeClock::new(datetime!(2026-12-01 11:00:00 UTC));
    let run = Run::new_backup(&clock, &backup).expect("run");
    let expected_run_id = run.id().as_str().to_string();
    let pending_run =
        Run::new_pending_backup(&clock, &backup, PendingReason::DestinationUnreachable)
            .expect("pending run");
    let active_run = Run::new_backup(&clock, &backup).expect("active run");
    let expected_active_id = active_run.id().as_str().to_string();

    let make_dto = |last_run: Option<&Run>, active: Option<&Run>| -> BackupSummaryDto {
        serde_json::from_value(serde_json::json!({
            "backup": backup,
            "revision": "r1",
            "destination_name": "NAS",
            "last_run": last_run,
            "active_run": active,
            "availability": {
                "backup_id": backup.id.as_str(),
                "source_available": true,
                "destination_available": true,
                "available": true,
                "blocked_reason": null,
                "source_status": null
            },
            "is_overdue": false,
            "next_scheduled_at_unix": null,
            "last_success_at_unix": null,
            "has_error": false,
            "error_kind": null,
            "error_detail": null,
            "error_exit_code": null,
            "error_action": null,
            "pending_forget": false,
            "nested_warnings": [],
            "exclude_lint_warnings": [],
            "is_paused": false,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "pending_primary_code": null,
            "pending_reason_codes": [],
            "pending_retry_at_unix": null,
            "snapshot_missing": false,
            "unreadable_files": [],
            "meta_pending": false
        }))
        .expect("dto")
    };

    let now = datetime!(2026-12-01 12:00:00 UTC);
    let row_none = build_backup_row(&make_dto(None, None), None, None, now, 7, true);
    assert_eq!(row_none.last_run_id, "", "AC-1(a) empty when no last run");
    assert_eq!(
        row_none.active_run_id, "",
        "AC-1(a) empty when no active run"
    );

    let row_pending = build_backup_row(
        &make_dto(Some(&pending_run), None),
        None,
        None,
        now,
        7,
        true,
    );
    assert_eq!(
        row_pending.last_run_id, "",
        "AC-3 synthetic Pending run is not exposed as last_run_id"
    );

    let mut deferred_run = Run::new_backup(&clock, &backup).expect("deferred run");
    let expected_deferred_id = deferred_run.id().as_str().to_string();
    deferred_run
        .defer_to_pending(
            &FakeClock::new(datetime!(2026-12-01 11:01:00 UTC)),
            PendingReason::Backoff,
            Some(11),
        )
        .expect("defer_to_pending");
    let row_deferred = build_backup_row(
        &make_dto(Some(&deferred_run), None),
        None,
        None,
        now,
        7,
        true,
    );
    assert_eq!(
        row_deferred.last_run_id, expected_deferred_id,
        "AC-1(a) deferred Pending run with recorded execution exposes last_run_id"
    );

    let row_some = build_backup_row(&make_dto(Some(&run), None), None, None, now, 7, true);
    assert_eq!(
        row_some.last_run_id, expected_run_id,
        "AC-1(a) exposes last_run id when present"
    );

    let row_active_only =
        build_backup_row(&make_dto(None, Some(&active_run)), None, None, now, 7, true);
    assert_eq!(
        row_active_only.active_run_id, expected_active_id,
        "AC-2 exposes active_run_id when running without prior run"
    );

    let row_both = build_backup_row(
        &make_dto(Some(&run), Some(&active_run)),
        None,
        None,
        now,
        7,
        true,
    );
    assert_eq!(
        row_both.last_run_id, expected_run_id,
        "AC-2 preserves last_run_id alongside active_run_id"
    );
    assert_eq!(
        row_both.active_run_id, expected_active_id,
        "AC-2 exposes active_run_id alongside last_run_id"
    );
}

/// Issue #732 (#701): when `!daemon_reachable`, frozen live running state (`is_running`,
/// `active_run_id`, progress, `state-sync` icon) is cleared while static cached backup state
/// (`name`, `last_run_id`, prior completed status) stays intact.
#[test]
fn issue_732_unreachable_clears_frozen_running_state_while_retaining_cached_data() {
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/nas".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("b");
    let clock = FakeClock::new(datetime!(2026-12-01 11:00:00 UTC));
    let mut completed_run = Run::new_backup(&clock, &backup).expect("completed run");
    let expected_last_run_id = completed_run.id().as_str().to_string();
    completed_run.finish_ok(&clock, Some(0)).expect("finish ok");
    let active_run = Run::new_backup(&clock, &backup).expect("active run");
    let progress = ActiveRunProgressDto {
        run_id: active_run.id().as_str().to_string(),
        kind: Default::default(),
        backup_id: Some(backup.id.as_str().to_string()),
        backup_name: backup.name.clone(),
        phase: RunProgressPhase::ScanFinished,
        percent_done: 42.0,
        bytes_done: 420,
        total_bytes: 1000,
        files_done: 4,
        speed_bps: 100,
        seconds_remaining: 5,
        errors: 0,
    };

    let make_dto = |last_run: Option<&Run>, active: Option<&Run>| -> BackupSummaryDto {
        serde_json::from_value(serde_json::json!({
            "backup": backup,
            "revision": "r1",
            "destination_name": "NAS",
            "last_run": last_run,
            "active_run": active,
            "availability": {
                "backup_id": backup.id.as_str(),
                "source_available": true,
                "destination_available": true,
                "available": true,
                "blocked_reason": null,
                "source_status": null
            },
            "is_overdue": false,
            "next_scheduled_at_unix": null,
            "last_success_at_unix": null,
            "has_error": false,
            "error_kind": null,
            "error_detail": null,
            "error_exit_code": null,
            "error_action": null,
            "pending_forget": false,
            "nested_warnings": [],
            "exclude_lint_warnings": [],
            "is_paused": false,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "pending_primary_code": null,
            "pending_reason_codes": [],
            "pending_retry_at_unix": null,
            "snapshot_missing": false,
            "unreadable_files": [],
            "meta_pending": false
        }))
        .expect("dto")
    };

    let now = datetime!(2026-12-01 12:00:00 UTC);
    let dto = make_dto(Some(&completed_run), Some(&active_run));

    // (a) Reachable: live running state is shown.
    let live = build_backup_row(&dto, Some(&progress), None, now, 7, true);
    assert!(live.is_running, "(a) reachable row must be running");
    assert_eq!(live.status_icon, "state-sync", "(a) live spinner icon");
    assert!(!live.active_run_id.is_empty(), "(a) active_run_id set");
    assert!(live.active_percent > 0.0, "(a) active_percent set");
    let live_errors = build_backup_row(
        &dto,
        Some(&ActiveRunProgressDto {
            errors: 3,
            ..progress.clone()
        }),
        None,
        now,
        7,
        true,
    );
    assert_eq!(
        live_errors.status_tooltip, live_errors.status_text,
        "AC-M9-155-3 (c) running backup with live errors exposes full status in tooltip"
    );
    assert!(
        !live.active_progress_text.is_empty(),
        "(a) active_progress_text set"
    );
    let scanning_progress = ActiveRunProgressDto {
        phase: RunProgressPhase::Scanning,
        ..progress.clone()
    };
    let live_scanning = build_backup_row(&dto, Some(&scanning_progress), None, now, 7, true);
    assert!(
        live_scanning.active_scanning,
        "(a) reachable scanning row sets active_scanning"
    );
    let stale_scanning = build_backup_row(&dto, Some(&scanning_progress), None, now, 7, false);
    assert!(
        !stale_scanning.active_scanning,
        "(b) unreachable scanning row clears active_scanning"
    );

    // (b) Unreachable: frozen running indicators are cleared while static cached state stays.
    let stale = build_backup_row(&dto, Some(&progress), None, now, 7, false);
    assert!(
        !stale.is_running,
        "(b) unreachable row must clear is_running"
    );
    assert_eq!(stale.active_run_id, "", "(b) active_run_id must be cleared");
    assert_eq!(stale.active_percent, 0.0, "(b) active_percent must be 0");
    assert_eq!(
        stale.active_progress_text, "",
        "(b) active_progress_text must be cleared"
    );
    assert!(!stale.active_scanning, "(b) active_scanning must be false");
    assert_ne!(
        stale.status_icon, "state-sync",
        "(b) frozen state-sync spinner must be cleared"
    );
    assert_eq!(
        stale.status_icon, "state-ok",
        "(b) static cached status icon from prior completed run is retained"
    );
    assert_eq!(stale.name, "Documents", "(b) cached name retained");
    assert_eq!(
        stale.last_run_id, expected_last_run_id,
        "(b) cached last_run_id retained"
    );

    // (c) Unreachable when last_run itself was Running: never show state-sync or stale run id.
    let running_only = make_dto(Some(&active_run), Some(&active_run));
    let stale_no_prior = build_backup_row(&running_only, Some(&progress), None, now, 7, false);
    assert!(!stale_no_prior.is_running, "(c) is_running false");
    assert_ne!(
        stale_no_prior.status_icon, "state-sync",
        "(c) state-sync must not remain when last_run was Running"
    );
    assert_eq!(
        stale_no_prior.last_run_id, "",
        "(c) stale running last_run_id must be cleared"
    );
    assert_eq!(
        stale_no_prior.last_run_summary, "No runs yet",
        "(c) stale running last_run_summary must fall back to No runs yet"
    );
}

#[test]
fn issue_708_pending_reasons_keeps_unreachable_when_source_unavailable_is_primary() {
    let now = datetime!(2026-12-01 12:00:00 UTC);
    let dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: "/run/media/u/USB/repo".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Photos", Source::folder("/home/u/photos"), dest.id).expect("backup");
    let mut dto: BackupSummaryDto = serde_json::from_value(serde_json::json!({
        "backup": backup,
        "revision": "1",
        "destination_name": "USB",
        "last_run": null,
        "active_run": null,
        "availability": {
            "backup_id": backup.id.as_str(),
            "source_available": false,
            "destination_available": false,
            "available": false,
            "blocked_reason": "source_unavailable",
            "source_status": null
        },
        "has_error": false,
        "is_overdue": false,
        "unreadable_files": [],
        "pending_forget": false,
        "nested_warnings": [],
        "exclude_lint_warnings": [],
        "is_paused": false,
        "missed_slots_count": 0,
        "last_snapshot_missing": false,
        "has_unmet_run_condition": false,
        "unmet_run_conditions": [],
        "meta_pending": false
    }))
    .expect("dto");
    dto.pending_primary_code = Some(PendingReasonCode::SourceUnavailable);
    dto.pending_reason_codes = vec![
        PendingReasonCode::SourceUnavailable,
        PendingReasonCode::DestinationUnreachable,
    ];
    let text = pending_reasons_for_row(&dto, true, now);
    assert!(
        text.contains("destination unreachable") || text.contains("Ziel nicht erreichbar"),
        "secondary DestinationUnreachable must remain when SourceUnavailable is primary: {text}"
    );
}
