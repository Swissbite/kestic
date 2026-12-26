// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::FakeClock;
use kestic_core::model::{DestinationKind, PendingReason, Schedule, Source, TimeOfDay};
use kestic_core::run::history::{BackoffKind, BackupRuntimeState};

/// AC-M9-706-4: daemon startup clears both stale `Pending` rows and persisted backoff state
/// for `Schedule::OnConnect` backups so an interrupted prior run cannot surface a phantom
/// `PendingReasonCode::Backoff` + `pending_retry_at_unix` after restart, while leaving
/// non-`OnConnect` backups' persisted backoff intact.
#[test]
fn ac_m9_706_4_startup_clears_stale_on_connect_pending_runs_and_backoff_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config_path = dir.path().join("config.toml");
    let state_dir = dir.path().join("state");
    let usb_repo = dir.path().join("usb/repo");
    let local_repo = dir.path().join("local/repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&usb_repo).expect("mkdir usb");
    std::fs::create_dir_all(&local_repo).expect("mkdir local");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let mut usb =
        Destination::new("USB", DestinationKind::Local { path: usb_repo }).expect("usb dest");
    usb.is_removable = true;
    usb.fs_uuid = Some("uuid-restart".to_string());
    let local =
        Destination::new("Local", DestinationKind::Local { path: local_repo }).expect("local dest");

    let mut on_connect_bk = Backup::new(
        "OnConnectBk",
        Source::folder(src_dir.clone()),
        usb.id.clone(),
    )
    .expect("on_connect backup");
    on_connect_bk.schedule = Schedule::OnConnect {
        min_interval_hours: 24,
    };
    let mut daily_bk =
        Backup::new("DailyBk", Source::folder(src_dir), local.id.clone()).expect("daily");
    daily_bk.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };

    let app_cfg = AppConfig {
        destinations: vec![usb, local],
        backups: vec![on_connect_bk.clone(), daily_bk.clone()],
        ..Default::default()
    };
    save_config(&config_path, &app_cfg).expect("save config");

    let now = time::macros::datetime!(2026-12-01 12:00:00 UTC);
    let clock = FakeClock::new(now);
    let mut history = RunHistory::open(&state_dir).expect("open history");

    // Prior interrupted run + stale pending backoff row + persisted backoff state.
    let mut interrupted =
        Run::new_backup(&clock, &on_connect_bk).expect("new interrupted backup run");
    interrupted
        .finish_interrupted(&clock, None, Some(InterruptionReason::Stop))
        .expect("finish interrupted");
    history
        .upsert_run(&interrupted, &[])
        .expect("upsert interrupted");

    let stale_pending = Run::new_pending_backup(&clock, &on_connect_bk, PendingReason::Backoff)
        .expect("new pending backup run");
    history
        .upsert_run(&stale_pending, &[])
        .expect("upsert stale pending");

    let backoff_state = BackupRuntimeState {
        backoff_attempt: 2,
        backoff_until: Some(now + time::Duration::minutes(15)),
        backoff_kind: Some(BackoffKind::Lock),
        last_failure_at: Some(now),
        ..Default::default()
    };
    history
        .upsert_backup_runtime_state(&on_connect_bk.id, &backoff_state)
        .expect("persist on_connect backoff");
    history
        .upsert_backup_runtime_state(&daily_bk.id, &backoff_state)
        .expect("persist daily backoff");
    drop(history);

    // Restart daemon.
    let run_cfg = DaemonRunConfig {
        config_path: Some(config_path),
        state_dir: Some(state_dir),
        clock: Arc::new(FakeClock::new(now + time::Duration::seconds(30))),
        enable_scheduler: false,
        enable_system_monitors: false,
        ..Default::default()
    };
    let mut core = DaemonCore::new(&run_cfg).expect("restart core");

    // Stale pending run for OnConnect must be deleted.
    let has_pending = core
        .history
        .list_runs()
        .expect("list runs")
        .iter()
        .any(|r| r.is_backup_run_of(&on_connect_bk.id) && r.status() == RunStatus::Pending);
    assert!(
        !has_pending,
        "stale OnConnect Pending row must be removed on daemon startup"
    );

    // Persisted and cached backoff state for OnConnect must be cleared.
    let persisted_oc = core
        .history
        .get_backup_runtime_state(&on_connect_bk.id)
        .expect("get persisted on_connect state");
    assert_eq!(persisted_oc.backoff_attempt, 0);
    assert_eq!(persisted_oc.backoff_until, None);
    assert_eq!(persisted_oc.backoff_kind, None);
    assert_eq!(persisted_oc.last_failure_at, None);

    let cached_oc = core.load_backup_runtime_state(&on_connect_bk.id);
    assert_eq!(cached_oc.backoff_attempt, 0);
    assert_eq!(cached_oc.backoff_until, None);
    assert_eq!(cached_oc.backoff_kind, None);
    assert_eq!(cached_oc.last_failure_at, None);

    // State DTO must not surface a phantom PendingReasonCode::Backoff or retry timestamp.
    let state_dto = core.state_publication();
    let oc_summary = state_dto
        .state_dto()
        .backups
        .iter()
        .find(|b| b.backup.id == on_connect_bk.id)
        .expect("on_connect summary");
    assert_ne!(
        oc_summary.pending_primary_code,
        Some(PendingReasonCode::Backoff),
        "restarted daemon must not surface phantom Backoff for unarmed OnConnect backup"
    );
    assert!(
        !oc_summary
            .pending_reason_codes
            .contains(&PendingReasonCode::Backoff),
        "pending_reason_codes must not contain Backoff after restart"
    );
    assert_eq!(
        oc_summary.pending_retry_at_unix, None,
        "pending_retry_at_unix must be None after restart for unarmed OnConnect backup"
    );

    // Non-OnConnect backup must keep its persisted backoff state across restart.
    let persisted_daily = core
        .history
        .get_backup_runtime_state(&daily_bk.id)
        .expect("get persisted daily state");
    assert_eq!(persisted_daily.backoff_attempt, 2);
    assert_eq!(
        persisted_daily.backoff_until,
        Some(now + time::Duration::minutes(15))
    );
    assert_eq!(persisted_daily.backoff_kind, Some(BackoffKind::Lock));
    assert_eq!(persisted_daily.last_failure_at, Some(now));
}
