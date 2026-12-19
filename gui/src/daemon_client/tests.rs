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

/// AC-M7-701-1 (Issue #718): a `GetState` reply or error that was already in flight when
/// `NameOwnerChanged` (or a concurrent `GetState` failure/recovery) changed the reachability
/// state or a newer fetch was already applied must not overwrite the newer state.
#[test]
fn stale_get_state_does_not_override_unreachable_epoch() {
    let mut state_cache = crate::state_cache::SharedGuiState::new_for_test();
    let prior_ts = datetime!(2026-11-23 12:00:00 UTC);
    state_cache.daemon_reachable = true;
    state_cache.state = Some(minimal_daemon_state("prior"));
    state_cache.last_state_at = Some(prior_ts);
    let epoch_before = state_cache.reachability_epoch;
    let seq_before = 1;

    // Simulate NameOwnerChanged / concurrent failure arriving while GetState was in flight.
    mark_unreachable_in(&mut state_cache, "daemon gone".to_string(), false);

    let applied_stale = apply_fetched_state_to(
        &mut state_cache,
        minimal_daemon_state("stale"),
        epoch_before,
        seq_before,
    );
    assert!(
        applied_stale.is_none(),
        "stale GetState reply from earlier epoch must be ignored"
    );
    assert!(
        !state_cache.daemon_reachable,
        "daemon_reachable must remain false after stale reply"
    );
    assert_eq!(
        state_cache
            .state
            .as_ref()
            .map(|s| s.daemon_version.as_str()),
        Some("prior"),
        "cached state must remain intact after stale reply"
    );
    assert_eq!(
        state_cache.last_state_at,
        Some(prior_ts),
        "last_state_at must remain intact after stale reply"
    );

    // Delayed initial GetState error from epoch_before must clear first_fetch_pending without
    // overriding the newer unreachable state.
    assert!(
        !apply_fetch_error_to(
            &mut state_cache,
            "no reply".to_string(),
            epoch_before,
            seq_before
        ),
        "stale GetState error from earlier epoch must be ignored"
    );
    assert!(
        !state_cache.first_fetch_pending,
        "first_fetch_pending must be cleared when initial GetState fails"
    );

    // Recovery in the current epoch, followed by a delayed error from that same epoch before
    // recovery, must keep daemon_reachable == true.
    let recovery_epoch = state_cache.reachability_epoch;
    let applied_fresh = apply_fetched_state_to(
        &mut state_cache,
        minimal_daemon_state("fresh"),
        recovery_epoch,
        2,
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

    let post_recovery_epoch = state_cache.reachability_epoch;
    assert!(
        !apply_fetch_error_to(
            &mut state_cache,
            "ServiceUnknown".to_string(),
            recovery_epoch,
            1
        ),
        "delayed GetState error from before recovery must not revert daemon_reachable"
    );
    assert!(
        state_cache.daemon_reachable,
        "daemon_reachable must stay true after delayed pre-recovery error"
    );
    assert!(
        state_cache.daemon_error.is_none(),
        "daemon_error must remain None after stale error"
    );
    assert_eq!(
        state_cache.reachability_epoch, post_recovery_epoch,
        "reachability_epoch must remain unchanged after stale error"
    );

    // An older concurrent Ok reply in the same epoch must not overwrite a newer Ok state.
    assert!(
        apply_fetched_state_to(
            &mut state_cache,
            minimal_daemon_state("newer"),
            post_recovery_epoch,
            4,
        )
        .is_some()
    );
    assert!(
        apply_fetched_state_to(
            &mut state_cache,
            minimal_daemon_state("older"),
            post_recovery_epoch,
            3,
        )
        .is_none(),
        "older concurrent GetState reply must not overwrite newer state"
    );
    assert_eq!(
        state_cache
            .state
            .as_ref()
            .map(|s| s.daemon_version.as_str()),
        Some("newer")
    );
}
