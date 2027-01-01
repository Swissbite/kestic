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

fn destination_summary(name: &str) -> kestic_daemon::dbus_api::DestinationSummaryDto {
    let dest = Destination::new(
        name,
        DestinationKind::Local {
            path: "/srv/vault".into(),
        },
    )
    .expect("dest");
    kestic_daemon::dbus_api::DestinationSummaryDto {
        destination: dest.clone(),
        revision: "1".to_string(),
        backup_count: 1,
        availability: kestic_daemon::dbus_api::DestinationAvailabilityDto {
            destination_id: dest.id.to_string(),
            reachable: true,
            checked_at_unix: NOW.unix_timestamp(),
            detail: None,
        },
        password_rejected: false,
        has_stale_lock: false,
        has_problem: false,
        next_prune_at_unix: None,
        next_check_at_unix: None,
        last_prune_at_unix: None,
        last_check_at_unix: None,
        last_maintenance_run: None,
        maintenance_running: false,
        pending_forget_count: 0,
        stale_lock_count: 0,
        maintenance_pending_reason: None,
        maintenance_retry_at_unix: None,
        repository_id: None,
        repository_format_version: None,
        busy: false,
        last_connected_at_unix: None,
        recovery_kit_last_tested_at_unix: None,
        uuid_mismatch: false,
    }
}

fn daemon_state(
    backups: &[BackupSummaryDto],
    destinations: &[kestic_daemon::dbus_api::DestinationSummaryDto],
) -> DaemonStateDto {
    serde_json::from_value(serde_json::json!({
        "daemon_version": "0.9.2",
        "daemon_build_commit": "",
        "has_config_file": true,
        "config_load_error": null,
        "config": kestic_core::config::AppConfig::default(),
        "restic_status": {
            "valid": true,
            "binary_path": "/usr/bin/restic",
            "version": "0.18.0",
            "error_kind": null,
            "found_version": null,
            "detail": null,
            "path_problem": null,
            "source": "automatic",
            "system": null,
            "app_managed": null,
            "offer_switch_to_system": false,
            "install_id": null
        },
        "secret_store_status": {
            "available": true,
            "locked": false,
            "detail": null
        },
        "blocking": null,
        "overall": {
            "kind": "ok",
            "tray_status": "Active",
            "overlay_icon": "",
            "failed_count": 0,
            "warning_count": 0,
            "overdue_count": 0,
            "running_count": 0,
            "waiting_count": 0,
            "paused": false,
            "now_unix": NOW.unix_timestamp(),
            "paused_since_unix": null,
            "paused_until_unix": null,
            "next_scheduled_backup_name": null,
            "next_scheduled_at_unix": null,
            "active_run_progress": null,
            "backups_have_attention": false,
            "destinations_have_attention": false
        },
        "backups": backups,
        "destinations": destinations,
        "recent_runs": [],
        "active_mounts": []
    }))
    .expect("DaemonStateDto")
}

/// AC-M19-875-1, AC-M19-875-3 (b): failed maintenance/check, password mismatch, and stale lock
/// name destination problems in the overview headline, while a missing recovery kit does not.
#[test]
fn ac_m19_875_gui_headline_counts_only_specified_destination_problems() {
    let dest = destination_summary("Vault");
    let state_missing_kit = daemon_state(&[summary("Docs", Some(NOW))], &[dest]);
    assert_eq!(
        overall_headline(&state_missing_kit),
        format!("All data backed up · last today {}", format_time_short(NOW)),
        "AC-M19-875-3(b): missing recovery kit leaves headline unchanged"
    );

    let mut failed_maint = destination_summary("Vault");
    let clock = kestic_core::clock::FakeClock::new(NOW);
    let mut run =
        kestic_core::model::Run::new_maintenance(&clock, failed_maint.destination.id.clone())
            .expect("maintenance run");
    run.finish_error(&clock, Some(1), None)
        .expect("finish error");
    failed_maint.last_maintenance_run = Some(run);
    failed_maint.has_problem = true;
    let state_check_failed = daemon_state(&[summary("Docs", Some(NOW))], &[failed_maint]);
    assert_eq!(
        overall_headline(&state_check_failed),
        "1 destination has a problem",
        "AC-M19-875-1(a): failed check/maintenance names destination problem"
    );

    let mut bad_pw = destination_summary("Remote");
    bad_pw.password_rejected = true;
    bad_pw.has_problem = true;
    let mut stale = destination_summary("NAS");
    stale.has_stale_lock = true;
    stale.has_problem = true;
    let state_two = daemon_state(&[summary("Docs", Some(NOW))], &[bad_pw, stale]);
    assert_eq!(
        overall_headline(&state_two),
        "2 destinations have a problem",
        "password mismatch and stale lock both count as destination problems"
    );
}
