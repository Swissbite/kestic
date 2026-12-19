// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `daemon_client` (kept in their own file, NFR-12 file size).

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

fn progress_of(run: &Run, percent_done: f64) -> ActiveRunProgressDto {
    ActiveRunProgressDto {
        run_id: run.id().as_str().to_string(),
        kind: Default::default(),
        backup_id: None,
        backup_name: String::new(),
        phase: Default::default(),
        percent_done,
        bytes_done: 0,
        total_bytes: 0,
        files_done: 0,
        speed_bps: 0,
        seconds_remaining: 0,
    }
}

/// M4-S05, a restore beside a backup (AC-M4-05-9): a state refresh, whose overall progress is
/// the backup's, (a) keeps the progress of the running restore as it was, (b) adds the
/// backup's, and (c) drops the progress of a run that ended.
#[test]
fn m4_s05_restore_progress_survives_a_state_refresh_beside_a_backup() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-11-23 12:00:00 UTC));
    let backup_run = |status| {
        let mut run = Run::new_backup(&clock, &sample_backup()).expect("run");
        if status == RunStatus::Ok {
            run.finish_ok(&clock, Some(0)).expect("ok");
        }
        run
    };
    let restore = Run::new_restore(&clock, sample_backup().destination_id, None).expect("run");
    let running_backup = backup_run(RunStatus::Running);
    let ended = backup_run(RunStatus::Ok);
    let mut progress = HashMap::from([
        (
            restore.id().as_str().to_string(),
            progress_of(&restore, 40.0),
        ),
        (ended.id().as_str().to_string(), progress_of(&ended, 100.0)),
    ]);

    retain_active_progress(
        &mut progress,
        &[],
        &[running_backup.clone(), restore.clone(), ended.clone()],
        Some(&progress_of(&running_backup, 5.0)),
    );

    assert_eq!(
        progress.get(restore.id().as_str()).map(|p| p.percent_done),
        Some(40.0),
        "(a)"
    );
    assert_eq!(
        progress
            .get(running_backup.id().as_str())
            .map(|p| p.percent_done),
        Some(5.0),
        "(b)"
    );
    assert!(!progress.contains_key(ended.id().as_str()), "(c)");
}

fn minimal_daemon_state(version: &str) -> kestic_daemon::dbus_api::DaemonStateDto {
    serde_json::from_value(serde_json::json!({
        "daemon_version": version,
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
            "tray_status": "Passive",
            "overlay_icon": "",
            "failed_count": 0,
            "warning_count": 0,
            "overdue_count": 0,
            "running_count": 0,
            "waiting_count": 0,
            "paused": false,
            "now_unix": 0,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "next_scheduled_backup_name": null,
            "next_scheduled_at_unix": null,
            "active_run_progress": null,
            "backups_have_attention": false,
            "destinations_have_attention": false
        },
        "backups": [],
        "destinations": [],
        "recent_runs": [],
        "active_mounts": []
    }))
    .expect("deserialize DaemonStateDto")
}

/// Issue #718: a `GetState` reply that was already in flight when `NameOwnerChanged` marked the
/// daemon unreachable must not overwrite `daemon_reachable` back to `true`, while a reply
/// belonging to the current reachability epoch applies normally.
#[test]
fn stale_get_state_does_not_override_unreachable_epoch() {
    let mut state_cache = crate::state_cache::SharedGuiState::new_for_test();
    let epoch_before = state_cache.reachability_epoch;

    // Simulate NameOwnerChanged arriving while GetState was in flight.
    state_cache.reachability_epoch = state_cache.reachability_epoch.wrapping_add(1);
    state_cache.daemon_reachable = false;
    state_cache.daemon_error = Some("daemon gone".to_string());

    let applied_stale = apply_fetched_state_to(
        &mut state_cache,
        minimal_daemon_state("stale"),
        epoch_before,
    );
    assert!(
        applied_stale.is_none(),
        "stale GetState reply from earlier epoch must be ignored"
    );
    assert!(
        !state_cache.daemon_reachable,
        "daemon_reachable must remain false after stale reply"
    );
    assert!(
        state_cache.state.is_none(),
        "stale state must not be cached"
    );

    let current_epoch = state_cache.reachability_epoch;
    let applied_fresh = apply_fetched_state_to(
        &mut state_cache,
        minimal_daemon_state("fresh"),
        current_epoch,
    );
    assert!(
        applied_fresh.is_some(),
        "GetState reply from current epoch must be applied"
    );
    assert!(
        state_cache.daemon_reachable,
        "daemon_reachable must become true for current epoch"
    );
    assert_eq!(
        state_cache
            .state
            .as_ref()
            .map(|s| s.daemon_version.as_str()),
        Some("fresh")
    );
}
