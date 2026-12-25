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
        errors: 0,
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

    // Simulate NameOwnerChanged arriving while GetState was in flight.
    mark_unreachable_in(&mut state_cache, "daemon gone".to_string(), false, true);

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
    assert!(
        !state_cache.first_fetch_pending,
        "first_fetch_pending must be cleared on stale initial Ok"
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

    // Delayed initial GetState error from epoch_before must also clear first_fetch_pending.
    state_cache.first_fetch_pending = true;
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

    // Older failed GetState in current epoch must not block a strictly newer Ok recovery.
    let current_epoch = state_cache.reachability_epoch;
    assert!(apply_fetch_error_to(
        &mut state_cache,
        "older err".to_string(),
        current_epoch,
        2,
    ));
    assert!(
        apply_fetched_state_to(
            &mut state_cache,
            minimal_daemon_state("fresh"),
            current_epoch,
            3,
        )
        .is_some(),
        "newer GetState Ok in same epoch must recover reachability"
    );
    assert!(state_cache.daemon_reachable);

    // A strictly newer concurrent Ok in the same epoch must also apply.
    assert!(
        apply_fetched_state_to(
            &mut state_cache,
            minimal_daemon_state("newer"),
            current_epoch,
            5,
        )
        .is_some(),
        "newer concurrent Ok in same epoch must apply"
    );
    assert_eq!(
        state_cache
            .state
            .as_ref()
            .map(|s| s.daemon_version.as_str()),
        Some("newer")
    );

    // An older concurrent Ok or Err in the same epoch must be ignored.
    assert!(
        apply_fetched_state_to(
            &mut state_cache,
            minimal_daemon_state("older"),
            current_epoch,
            4,
        )
        .is_none(),
        "older concurrent GetState reply must not overwrite newer state"
    );
    assert!(
        !apply_fetch_error_to(&mut state_cache, "timeout".to_string(), current_epoch, 4),
        "older concurrent GetState error in same epoch must be ignored"
    );
    assert!(
        state_cache.daemon_reachable,
        "daemon_reachable must stay true after older error"
    );
    assert!(
        state_cache.daemon_error.is_none(),
        "daemon_error must remain None after older error"
    );
    assert_eq!(
        state_cache
            .state
            .as_ref()
            .map(|s| s.daemon_version.as_str()),
        Some("newer")
    );

    // An older in-flight Ok arriving after a newer Err in the same epoch must be ignored.
    assert!(apply_fetch_error_to(
        &mut state_cache,
        "newer err".to_string(),
        current_epoch,
        7,
    ));
    assert!(
        apply_fetched_state_to(
            &mut state_cache,
            minimal_daemon_state("older-after-err"),
            current_epoch,
            6,
        )
        .is_none(),
        "older Ok arriving after newer Err in same epoch must not restore reachability"
    );
    assert!(!state_cache.daemon_reachable);
    assert_eq!(
        state_cache
            .state
            .as_ref()
            .map(|s| s.daemon_version.as_str()),
        Some("newer")
    );
}

/// Issue #732 (#701): `last_state_at` is updated only when `state.blocking.is_none()` so live
/// `secret_store_locked` / `restic_unavailable` states do not stamp or overwrite the last
/// unblocked snapshot timestamp.
#[test]
fn issue_732_last_state_at_updates_only_when_unblocked() {
    use kestic_daemon::dbus_api::BlockingStateDto;
    use kestic_i18n::codes::BlockingKind;

    let mut state_cache = crate::state_cache::SharedGuiState::new_for_test();
    let epoch = state_cache.reachability_epoch;

    // (a) Initial blocked state must not populate last_state_at.
    let mut locked = minimal_daemon_state("locked");
    locked.blocking = Some(BlockingStateDto {
        kind: BlockingKind::SecretStoreLocked,
    });
    assert!(apply_fetched_state_to(&mut state_cache, locked, epoch, 1).is_some());
    assert!(
        state_cache.last_state_at.is_none(),
        "(a) blocked state must not set last_state_at"
    );

    // (b) Unblocked state populates last_state_at.
    let ok = minimal_daemon_state("ok");
    assert!(apply_fetched_state_to(&mut state_cache, ok, epoch, 2).is_some());
    assert!(
        state_cache.last_state_at.is_some(),
        "(b) unblocked state must populate last_state_at"
    );

    // (c) Subsequent blocked state must preserve the earlier unblocked timestamp.
    let prior_ts = datetime!(2026-11-20 08:00:00 UTC);
    state_cache.last_state_at = Some(prior_ts);
    let mut restic_missing = minimal_daemon_state("restic-missing");
    restic_missing.blocking = Some(BlockingStateDto {
        kind: BlockingKind::ResticUnavailable,
    });
    assert!(apply_fetched_state_to(&mut state_cache, restic_missing, epoch, 3).is_some());
    assert_eq!(
        state_cache.last_state_at,
        Some(prior_ts),
        "(c) subsequent blocked state must preserve prior unblocked last_state_at"
    );
}
