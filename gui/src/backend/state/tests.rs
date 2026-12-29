// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    format_blocking_message, is_daemon_usable, overall_display_state, should_retain_cached_state,
};
use time::OffsetDateTime;

/// AC-M7-701-1 (a), (b): When the background service becomes unreachable after receiving valid
/// unblocked daemon state (`last_state_at`), cached state remains readable instead of being wiped
/// and `blocking_message` includes a localized stale timestamp («As of: %1»). Live blocking
/// banners (`secret_store_locked`, `restic_unavailable`) while reachable omit the stale marker.
#[test]
fn ac_m7_701_1_stale_marker_and_cached_state_retention() {
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_300).expect("now");
    let last_state_at = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("last");

    // (a) Cached state is retained whenever a prior valid state exists, even when unreachable.
    assert!(
        should_retain_cached_state(false, true),
        "(a) cached state must remain readable when daemon is unreachable"
    );
    assert!(
        !should_retain_cached_state(false, false),
        "(a) no cached state to retain before first fetch"
    );

    // (b) Without last_state_at, base message is returned unchanged.
    assert_eq!(
        format_blocking_message("The background service is not running.", true, None, now),
        "The background service is not running.",
        "(b) without last_state_at no stale marker is appended"
    );

    // (b) With stale=true and last_state_at (5 minutes ago), «As of: 5 minutes ago» is appended.
    let msg = format_blocking_message(
        "The background service is not running.",
        true,
        Some(last_state_at),
        now,
    );
    assert!(
        msg.contains("The background service is not running."),
        "(b) base blocking message missing: {msg}"
    );
    assert!(
        msg.contains("As of: 5 minutes ago"),
        "(b) stale timestamp missing: {msg}"
    );

    // (c) Issue #732 (#701): With stale=false (live secret_store_locked / restic_unavailable),
    // no stale «As of: %1» marker is appended even when last_state_at is known.
    let live_locked = format_blocking_message(
        "The password store (KWallet) is locked.",
        false,
        Some(last_state_at),
        now,
    );
    assert_eq!(
        live_locked, "The password store (KWallet) is locked.",
        "(c) live blocking banner must not append stale timestamp"
    );
}

/// Issue #732 (#701): `daemon_usable` stays false when unreachable or starting (`daemon_starting`)
/// and is true only when the daemon is reachable and not in a daemon-blocking state.
#[test]
fn issue_732_daemon_usable_blocks_starting_and_unreachable() {
    assert!(is_daemon_usable(true, ""), "(a) reachable + unblocked");
    assert!(
        is_daemon_usable(true, "secret_store_locked"),
        "(a) reachable + secret_store_locked"
    );
    assert!(
        is_daemon_usable(true, "restic_unavailable"),
        "(a) reachable + restic_unavailable"
    );
    assert!(
        !is_daemon_usable(false, "daemon_starting"),
        "(b) unreachable + daemon_starting"
    );
    assert!(
        !is_daemon_usable(true, "daemon_starting"),
        "(b) daemon_starting must never be usable"
    );
    assert!(
        !is_daemon_usable(false, "daemon_unreachable"),
        "(b) unreachable + daemon_unreachable"
    );
    assert!(
        !is_daemon_usable(false, ""),
        "(b) initial fetch before daemon reachable"
    );
}

/// Issue #732 (#701): when `!reachable`, frozen `OverallStatusKind::Running` (`state-sync`) visuals
/// are cleared while static cached state (such as `Ok` or `Error`) stays intact.
#[test]
fn issue_732_overall_display_clears_frozen_running_when_unreachable() {
    let make_state =
        |kind: &str, failed_count: usize, running_count: usize, with_progress: bool| {
            let progress = with_progress.then(|| {
                serde_json::json!({
                    "run_id": "run-1",
                    "kind": "backup",
                    "backup_id": "b-1",
                    "backup_name": "Documents",
                    "phase": "scan_finished",
                    "percent_done": 42.0,
                    "bytes_done": 420,
                    "total_bytes": 1000,
                    "files_done": 4,
                    "speed_bps": 100,
                    "seconds_remaining": 5
                })
            });
            serde_json::from_value::<kestic_daemon::dbus_api::DaemonStateDto>(serde_json::json!({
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
                    "kind": kind,
                    "tray_status": "Active",
                    "overlay_icon": "",
                    "failed_count": failed_count,
                    "warning_count": 0,
                    "overdue_count": 0,
                    "running_count": running_count,
                    "waiting_count": 0,
                    "paused": false,
                    "now_unix": 1796126400,
                    "paused_since_unix": null,
                    "paused_until_unix": null,
                    "next_scheduled_backup_name": null,
                    "next_scheduled_at_unix": null,
                    "active_run_progress": progress,
                    "backups_have_attention": failed_count > 0,
                    "destinations_have_attention": false
                },
                "backups": [],
                "destinations": [],
                "recent_runs": [],
                "active_mounts": []
            }))
            .expect("DaemonStateDto")
        };

    // (a) Running state while reachable shows live spinner.
    let running = make_state("running", 0, 1, true);
    let (_, _, live_icon, _) = overall_display_state(&running, true);
    assert_eq!(live_icon, "state-sync", "(a) reachable running icon");

    // (b) Running state while unreachable clears state-sync and active progress.
    let (stale_headline, stale_subtitle, stale_icon, _) = overall_display_state(&running, false);
    assert_ne!(
        stale_icon, "state-sync",
        "(b) frozen state-sync must be cleared when unreachable"
    );
    assert!(
        !stale_headline.contains("42%"),
        "(b) frozen progress headline must be cleared: {stale_headline}"
    );
    assert_eq!(
        stale_subtitle, "",
        "(b) frozen progress subtitle must be cleared"
    );

    // (c) Error state with concurrent active run clears live progress subtitle when unreachable
    // while retaining the cached error icon and headline.
    let err_running = make_state("error", 1, 1, true);
    let (live_err_headline, live_err_subtitle, live_err_icon, _) =
        overall_display_state(&err_running, true);
    assert_eq!(live_err_icon, "state-error", "(c) reachable error icon");
    assert!(
        live_err_subtitle.contains("42%"),
        "(c) reachable error+running must show live progress subtitle: {live_err_subtitle}"
    );
    let (stale_err_headline, stale_err_subtitle, stale_err_icon, _) =
        overall_display_state(&err_running, false);
    assert_eq!(
        stale_err_icon, "state-error",
        "(c) unreachable preserves error icon"
    );
    assert_eq!(
        stale_err_headline, live_err_headline,
        "(c) unreachable preserves error headline"
    );
    assert_eq!(
        stale_err_subtitle, "",
        "(c) unreachable clears frozen active progress subtitle"
    );

    // (d) Static cached non-running state is preserved verbatim when unreachable.
    let ok = make_state("ok", 0, 0, false);
    assert_eq!(
        overall_display_state(&ok, false),
        overall_display_state(&ok, true),
        "(d) non-running cached state remains identical when unreachable"
    );
}

fn make_backup_summary(
    name: &str,
    manual: bool,
    last_success: Option<i64>,
) -> kestic_daemon::dbus_api::BackupSummaryDto {
    let mut backup = kestic_core::model::Backup::new(
        name,
        kestic_core::model::Source::folder("/tmp/src"),
        kestic_core::model::DestinationId::generate().expect("dest id"),
    )
    .expect("backup");
    if manual {
        backup.schedule = kestic_core::model::Schedule::ManualOnly;
    }
    serde_json::from_value(serde_json::json!({
        "backup": backup,
        "revision": "rev-1",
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
        "last_success_at_unix": last_success,
        "error_action": null,
        "unreadable_files": [],
    }))
    .expect("BackupSummaryDto")
}

fn make_dest_summary(
    name: &str,
    failed_maint: bool,
    has_stale_lock: bool,
) -> kestic_daemon::dbus_api::DestinationSummaryDto {
    let dest = kestic_core::model::Destination::new(
        name,
        kestic_core::model::DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("dest");
    let last_maintenance_run = failed_maint.then(|| {
        let clock = kestic_core::clock::FakeClock::new(
            OffsetDateTime::from_unix_timestamp(1_796_126_400).expect("ts"),
        );
        let mut run = kestic_core::model::Run::new_maintenance(&clock, dest.id.clone())
            .expect("maintenance run");
        run.finish_error(&clock, Some(1), None)
            .expect("finish error");
        run
    });
    kestic_daemon::dbus_api::DestinationSummaryDto {
        destination: dest.clone(),
        revision: "rev-1".to_string(),
        backup_count: 1,
        availability: kestic_daemon::dbus_api::DestinationAvailabilityDto {
            destination_id: dest.id.to_string(),
            reachable: true,
            checked_at_unix: 1_796_126_400,
            detail: None,
        },
        password_rejected: false,
        has_stale_lock,
        has_problem: failed_maint || has_stale_lock,
        next_prune_at_unix: None,
        next_check_at_unix: None,
        last_prune_at_unix: None,
        last_check_at_unix: None,
        last_maintenance_run,
        maintenance_running: false,
        pending_forget_count: 0,
        stale_lock_count: usize::from(has_stale_lock),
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

fn make_overall_state_dto(
    kind: &str,
    blocking: Option<&serde_json::Value>,
    failed_count: usize,
    overdue_count: usize,
    with_progress: bool,
    backups: &[kestic_daemon::dbus_api::BackupSummaryDto],
    destinations: &[kestic_daemon::dbus_api::DestinationSummaryDto],
) -> kestic_daemon::dbus_api::DaemonStateDto {
    let progress = with_progress.then(|| {
        serde_json::json!({
            "run_id": "run-1",
            "kind": "backup",
            "backup_id": "b-1",
            "backup_name": "Documents",
            "phase": "scan_finished",
            "percent_done": 42.0,
            "bytes_done": 420,
            "total_bytes": 1000,
            "files_done": 4,
            "speed_bps": 100,
            "seconds_remaining": 5
        })
    });
    serde_json::from_value(serde_json::json!({
        "daemon_version": "0.10.3",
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
        "blocking": blocking,
        "overall": {
            "kind": kind,
            "tray_status": "Passive",
            "overlay_icon": "",
            "failed_count": failed_count,
            "warning_count": 0,
            "overdue_count": overdue_count,
            "running_count": usize::from(with_progress),
            "waiting_count": 0,
            "paused": false,
            "now_unix": 1796126400,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "next_scheduled_backup_name": null,
            "next_scheduled_at_unix": null,
            "active_run_progress": progress,
            "backups_have_attention": failed_count > 0 || overdue_count > 0,
            "destinations_have_attention": destinations.iter().any(|d| d.has_problem)
        },
        "backups": backups,
        "destinations": destinations,
        "recent_runs": [],
        "active_mounts": []
    }))
    .expect("DaemonStateDto")
}

/// AC-M19-875-1, AC-M19-875-2, AC-M19-875-3: `overall_display_state` shows `state-warning` /
/// `neutral` (never `state-ok`) whenever `destination_problems > 0` without a higher-precedence
/// condition (`Blocked`, `Error`, `Overdue`), both while reachable (even with a stale cached kind)
/// and in the offline fallback (with `kind == Running` or non-`Running` + `active_run_progress`),
/// while leaving healthy / missing-kit-only states untouched.
#[test]
fn ac_m19_875_overall_display_destination_problem_visual() {
    let ok_backup = || make_backup_summary("Docs", false, Some(1_796_126_000));
    let manual_backup = || make_backup_summary("Docs", true, Some(1_796_126_000));
    let failed_dest = || make_dest_summary("Vault", true, false);
    let stale_lock_dest = || make_dest_summary("NAS", false, true);
    let kit_missing_dest = || make_dest_summary("KitMissing", false, false);
    let locked_blocking = || serde_json::json!({ "kind": "secret_store_locked", "detail": null });

    // AC-M19-875-1 (a): reachable state with destination problem shows warning visual even if
    // cached `overall.kind` is stale (`ok` / `manual_only`) or already `warning`.
    for kind in ["warning", "ok", "manual_only"] {
        let state =
            make_overall_state_dto(kind, None, 0, 0, false, &[ok_backup()], &[failed_dest()]);
        let (headline, _, icon, color) = overall_display_state(&state, true);
        assert_eq!(headline, "1 destination has a problem", "kind={kind}");
        assert_eq!(icon, "state-warning", "kind={kind} must show state-warning");
        assert_ne!(icon, "state-ok", "kind={kind} must not show state-ok");
        assert_eq!(color, "neutral", "kind={kind} must use neutral color");
    }

    // AC-M19-875-1 (b): offline fallback with cached Running, stale Ok, or stale Paused + active
    // progress and destination problem (failed maintenance or stale lock) shows warning visual.
    for (kind, dest, backups, label) in [
        ("running", failed_dest(), vec![ok_backup()], "running+maint"),
        (
            "running",
            stale_lock_dest(),
            vec![manual_backup()],
            "running+lock",
        ),
        ("running", failed_dest(), vec![], "running+no_backups"),
        ("ok", failed_dest(), vec![ok_backup()], "stale_ok+progress"),
        (
            "paused",
            failed_dest(),
            vec![ok_backup()],
            "stale_paused+progress",
        ),
    ] {
        let state = make_overall_state_dto(kind, None, 0, 0, true, &backups, &[dest]);
        let (headline, subtitle, icon, color) = overall_display_state(&state, false);
        assert_eq!(
            headline, "1 destination has a problem",
            "offline {label}: headline"
        );
        assert_eq!(subtitle, "", "offline {label}: subtitle cleared");
        assert_eq!(icon, "state-warning", "offline {label}: icon");
        assert_eq!(color, "neutral", "offline {label}: color");
    }

    // AC-M19-875-2: Blocked, Error, and Overdue override destination_problems in both reachable
    // (even with stale kind=ok) and offline fallback (kind=running).
    let blocked_val = locked_blocking();
    for (reachable, kind, progress) in [(true, "ok", false), (false, "running", true)] {
        let blocked_state = make_overall_state_dto(
            kind,
            Some(&blocked_val),
            0,
            0,
            progress,
            &[ok_backup()],
            &[failed_dest()],
        );
        let (_, _, icon, color) = overall_display_state(&blocked_state, reachable);
        assert_eq!(
            (icon, color),
            ("state-error", "negative"),
            "AC-M19-875-2: Blocked overrides destination_problems (reachable={reachable})"
        );

        let err_state =
            make_overall_state_dto(kind, None, 1, 0, progress, &[ok_backup()], &[failed_dest()]);
        let (err_headline, _, err_icon, err_color) = overall_display_state(&err_state, reachable);
        assert_eq!(err_headline, "1 backup failed");
        assert_eq!(
            (err_icon, err_color),
            ("state-error", "negative"),
            "AC-M19-875-2: Error overrides destination_problems (reachable={reachable})"
        );

        let overdue_state =
            make_overall_state_dto(kind, None, 0, 1, progress, &[ok_backup()], &[failed_dest()]);
        let (ov_headline, _, ov_icon, ov_color) = overall_display_state(&overdue_state, reachable);
        assert_eq!(ov_headline, "1 backup overdue");
        assert_eq!(
            (ov_icon, ov_color),
            ("alarm-symbolic", "negative"),
            "AC-M19-875-2: Overdue overrides destination_problems (reachable={reachable})"
        );
    }

    // AC-M19-875-3: healthy destination with missing recovery kit only stays Ok / ManualOnly.
    let ok_state = make_overall_state_dto(
        "ok",
        None,
        0,
        0,
        false,
        &[ok_backup()],
        &[kit_missing_dest()],
    );
    let (_, _, ok_icon, ok_color) = overall_display_state(&ok_state, true);
    assert_eq!((ok_icon, ok_color), ("state-ok", "positive"));

    let manual_state = make_overall_state_dto(
        "manual_only",
        None,
        0,
        0,
        false,
        &[manual_backup()],
        &[kit_missing_dest()],
    );
    let (_, _, manual_icon, manual_color) = overall_display_state(&manual_state, true);
    assert_eq!((manual_icon, manual_color), ("state-information", "text"));
}
