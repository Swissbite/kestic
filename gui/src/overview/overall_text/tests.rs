// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of the Overview texts: the headline when all data is backed up (M6-S43) and the
//! maintenance line.

use super::*;
use crate::time_texts::format_time_short;
use kestic_core::model::{Backup, Destination, DestinationKind, Source};
use time::OffsetDateTime;
use time::macros::datetime;

const NOW: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

fn summary(name: &str, last_success: Option<OffsetDateTime>) -> BackupSummaryDto {
    let dest = Destination::new(
        "Vault",
        DestinationKind::Local {
            path: "/srv/vault".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new(name, Source::folder("/home/u/docs"), dest.id).expect("backup");
    serde_json::from_value(serde_json::json!({
        "backup": backup,
        "revision": "r",
        "destination_name": "Vault",
        "last_run": null,
        "active_run": null,
        "availability": {
            "backup_id": backup.id.as_str(),
            "source_available": true,
            "destination_available": true,
            "available": true,
            "blocked_reason": null,
        },
        "has_error": false,
        "error_kind": null,
        "is_overdue": false,
        "missed_slots_count": 0,
        "last_success_at_unix": last_success.map(OffsetDateTime::unix_timestamp),
        "error_action": null,
        "unreadable_files": [],
    }))
    .expect("summary")
}

/// AC-M6-43-1: with two backups backed up, the headline names the older of their last
/// successes, today or yesterday with the local time; without a last success for every
/// backup there is no such headline.
#[test]
fn ac_m6_43_1_headline_names_oldest_last_success() {
    let older = NOW - time::Duration::hours(2);
    let newer = NOW - time::Duration::minutes(10);
    let both = [summary("Docs", Some(newer)), summary("Photos", Some(older))];
    assert_eq!(
        all_backed_up_headline(&both, NOW).as_deref(),
        Some(
            format!(
                "All data backed up · last today {}",
                format_time_short(older)
            )
            .as_str()
        ),
        "the oldest of the two last successes, today"
    );
    let day_before = NOW - time::Duration::days(1);
    let yesterday = [
        summary("Docs", Some(newer)),
        summary("Photos", Some(day_before)),
    ];
    assert_eq!(
        all_backed_up_headline(&yesterday, NOW).as_deref(),
        Some(
            format!(
                "All data backed up · last yesterday {}",
                format_time_short(day_before)
            )
            .as_str()
        ),
        "yesterday"
    );
    let missing = [summary("Docs", Some(newer)), summary("Photos", None)];
    assert_eq!(
        all_backed_up_headline(&missing, NOW),
        None,
        "a backup without a last success"
    );
}

fn failed(name: &str, kind: ErrorKind) -> BackupSummaryDto {
    let mut b = summary(name, Some(NOW));
    b.has_error = true;
    b.error_kind = Some(kind);
    b
}

/// AC-M6-43-3 (a): «Back Up All Now» starts a backup whose last run failed for a passing cause,
/// so only a permanent error lowers the number of backups that can start.
#[test]
fn ac_m6_43_3_hint_counts_only_permanent_errors() {
    let passing = [
        summary("Docs", Some(NOW)),
        failed("Photos", ErrorKind::Locked),
        failed("Music", ErrorKind::DestinationUnreachable),
    ];
    assert_eq!(
        back_up_all_hint_for(&passing),
        "",
        "a last run failed for a passing cause"
    );
    let permanent = [
        summary("Docs", Some(NOW)),
        failed("Photos", ErrorKind::Locked),
        failed("Music", ErrorKind::WrongPassword),
    ];
    assert_eq!(
        back_up_all_hint_for(&permanent),
        "Only 2 of 3 backups can start now.",
        "a last run failed with a wrong password"
    );
}

#[test]
fn running_maintenance_uses_maintenance_wording() {
    let now = datetime!(2026-12-06 11:00:00 UTC);
    assert_eq!(
        maintenance_status_line(true, None, None, now),
        "Maintenance running"
    );
    assert_eq!(
        maintenance_status_line(false, Some(PendingReasonCode::OnBattery), None, now),
        "Waiting: AC power"
    );
    assert_eq!(
        maintenance_status_line(false, Some(PendingReasonCode::Metered), None, now),
        "Waiting: unmetered connection"
    );
    assert_eq!(maintenance_status_line(false, None, None, now), "");
}
