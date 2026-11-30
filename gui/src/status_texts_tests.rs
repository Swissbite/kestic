// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `status_texts` (kept in their own file, NFR-12 file size).

use super::*;
use kestic_core::model::*;
use time::macros::datetime;

fn sample_backup() -> Backup {
    let dest = Destination::new(
        "Vault",
        DestinationKind::Local {
            path: "/srv/vault".into(),
        },
    )
    .expect("dest");
    Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("backup")
}

/// A run of a deleted backup is titled as deleted, not with an internal ID (`dcde624u`).
#[test]
fn m3_acceptance_run_of_deleted_backup_is_titled_as_deleted() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-11-19 12:00:00 UTC));
    let run = Run::new_backup(&clock, &sample_backup()).expect("run");

    assert_eq!(
        format_run_kind_name(&run, None, "dcde624u"),
        "Deleted backup"
    );
    assert_eq!(
        format_run_kind_name(&run, Some("Documents"), "Vault"),
        "Documents"
    );
}

fn unreachable_destination() -> BackupAvailabilityDto {
    BackupAvailabilityDto {
        backup_id: "b1".to_string(),
        source_available: true,
        destination_available: false,
        available: false,
        blocked_reason: Some(BlockedReason::DestinationUnreachable),
        source_status: None,
    }
}

/// A manual-only backup with an unreachable destination never «waits» (it is never due); a
/// scheduled one does.
#[test]
fn m3_acceptance_manual_backup_with_unreachable_destination_does_not_wait() {
    let (manual, manual_icon, _) =
        unavailable_status(&Schedule::ManualOnly, &unreachable_destination());
    let (scheduled, _, _) = unavailable_status(
        &Schedule::Daily {
            hour: 12,
            minute: 0,
        },
        &unreachable_destination(),
    );

    assert_eq!(manual, "Manual only · Destination unreachable");
    assert_ne!(manual_icon, "chronometer");
    assert_eq!(scheduled, "Waiting: destination unreachable");
}

/// A successful maintenance run is shown as completed, not as «Backed up», because it backs
/// nothing up.
#[test]
fn m3_acceptance_successful_maintenance_is_completed_not_backed_up() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-11-19 12:00:00 UTC));
    let maint = Run::new_maintenance(&clock, sample_backup().destination_id).expect("run");
    let backup = Run::new_backup(&clock, &sample_backup()).expect("run");

    assert_eq!(format_run_status(&maint.kind, RunStatus::Ok).0, "Completed");
    assert_eq!(
        format_run_status(&backup.kind, RunStatus::Ok).0,
        "Backed up"
    );
}

/// A summary of `backup` that is overdue after 3 missed slots, last successful at
/// `last_success`, with `last_run` as its newest run.
fn overdue_summary(
    backup: &Backup,
    last_run: Option<&Run>,
    last_success: Option<OffsetDateTime>,
) -> BackupSummaryDto {
    serde_json::from_value(serde_json::json!({
        "backup": backup,
        "revision": "r",
        "destination_name": "Vault",
        "last_run": last_run,
        "active_run": null,
        "availability": {
            "backup_id": backup.id.as_str(),
            "source_available": true,
            "destination_available": true,
            "available": true,
            "blocked_reason": null,
        },
        "has_error": last_run.is_some_and(|r| r.status == RunStatus::Error),
        "error_kind": null,
        "is_overdue": true,
        "missed_slots_count": 3,
        "last_success_at_unix": last_success.map(OffsetDateTime::unix_timestamp),
        "error_action": null,
        "unreadable_files": [],
    }))
    .expect("summary")
}

const NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

/// AC-M6-42-2 (a): the overdue card names the last success 3 days ago.
#[test]
fn ac_m6_42_2_a_overdue_card_names_last_success() {
    let summary = overdue_summary(&sample_backup(), None, Some(NOW - time::Duration::days(3)));
    let (text, icon, _) = format_backup_status(&summary, None, NOW);
    assert_eq!(text, "Overdue (3 missed) · Last successful: 3 days ago");
    assert_eq!(icon, "alarm-symbolic");
}

/// AC-M6-42-2 (b): without a successful run the overdue card says so.
#[test]
fn ac_m6_42_2_b_overdue_card_without_success() {
    let summary = overdue_summary(&sample_backup(), None, None);
    let (text, _, _) = format_backup_status(&summary, None, NOW);
    assert_eq!(text, "Overdue (3 missed) · Never backed up successfully");
}

/// AC-M6-42-2: a card that failed keeps its «Failed» line also when overdue, as the error comes
/// first.
#[test]
fn ac_m6_42_2_failed_overdue_card_keeps_the_failed_line() {
    let backup = sample_backup();
    let clock = kestic_core::clock::FakeClock::new(NOW - time::Duration::days(1));
    let mut failed = Run::new_backup(&clock, &backup).expect("run");
    failed.status = RunStatus::Error;
    let summary = overdue_summary(&backup, Some(&failed), Some(NOW - time::Duration::days(3)));
    let (text, icon, _) = format_backup_status(&summary, None, NOW);
    assert!(text.starts_with("Failed: "), "{text}");
    assert_eq!(icon, "state-error");
}
