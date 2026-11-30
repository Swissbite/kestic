// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of the Overview headline when all data is backed up (M6-S43).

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
