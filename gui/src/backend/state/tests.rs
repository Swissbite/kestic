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
