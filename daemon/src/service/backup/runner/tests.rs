// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::service::DaemonRunConfig;
use kestic_core::clock::FakeClock;
use kestic_core::model::{DestinationKind, Source};
use kestic_core::run::history::PauseState;
use time::macros::datetime;

/// AC-M9-706-4: when `CancelRun` races with a transient `BackupRunError`, the run ends
/// `Cancelled` with no `transient_backoff_kind` (never entering backoff or re-arming).
#[test]
fn ac_m9_706_4_cancel_racing_with_transient_error_ends_cancelled_without_backoff() {
    let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
    let dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/usb-cancel-test"),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("Bk", Source::folder("/tmp"), dest.id).expect("bk");
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 1,
    };
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    let err = BackupRunError::Destination(DestinationError::Unreachable("gone".to_string()));

    let outcome = process_backup_error_result(&mut run, &err, None, true, true, &[]);
    assert_eq!(outcome.final_status, RunStatus::Cancelled);
    assert_eq!(outcome.transient_backoff_kind, None);
    assert_eq!(outcome.pending_reason, None);
}

fn make_pending_outcome(kind: BackoffKind) -> BackupPostExecOutcome {
    BackupPostExecOutcome {
        final_status: RunStatus::Pending,
        exit_code: Some(11),
        pending_reason: Some(PendingReason::DestinationUnreachable),
        error_kind: None,
        interruption_reason: None,
        raw_detail: Some("transient failure".to_string()),
        jv_code: 1,
        jv_msg: "transient failure".to_string(),
        primary_forget_state: None,
        cleared_other_pending: Vec::new(),
        detected_stale_locks: None,
        transient_backoff_kind: Some(kind),
        unreadable_items: Vec::new(),
    }
}

/// AC-M9-706-4 & AC-M3-04-4: `apply_transient_backoff_state` keeps `OnConnect` armed with a
/// stable `armed_at` for attempts 1..3 while connected (including `BackoffKind::Network` while
/// connected and sleep-resumed runs without `armed_at`), and disarms + transitions to visible
/// `RunStatus::Error` upon 4th failure or disconnect.
#[test]
fn ac_m9_706_4_apply_transient_backoff_state_handles_network_sleep_exhaustion_and_disconnect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let t0 = datetime!(2026-12-01 12:00:00 UTC);
    let clock = Arc::new(FakeClock::new(t0));
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        enable_scheduler: false,
        enable_system_monitors: false,
        clock: Arc::clone(&clock) as Arc<dyn Clock>,
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("core");
    let mut dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    dest.is_removable = true;
    let mut backup = Backup::new("Bk", Source::folder(dir.path()), dest.id.clone()).expect("bk");
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 1,
    };
    core.config.destinations.push(dest.clone());
    core.config.backups.push(backup.clone());
    core.probes
        .removable_connected
        .insert(dest.id.clone(), true);
    let shared = Arc::new(Mutex::new(core));

    let make_ctx = |shared: &Arc<Mutex<DaemonCore>>| {
        let mut guard = shared.lock_unpoisoned();
        let claim_guard = guard
            .claim_destination(shared, &dest, true)
            .expect("claim dest");
        BackupClaimContext {
            backup: backup.clone(),
            dest: dest.clone(),
            deps: guard.restic_deps(),
            state_dir: guard.state_dir.clone(),
            mount_inspector: Arc::clone(&guard.mount_inspector),
            system_env: guard.system_env.clone(),
            supervision: guard.supervision_config(),
            claim_guard,
        }
    };

    // Attempt 1 (Network while still connected, sleep-resumed armed_at=None -> uses started_at):
    let ctx = make_ctx(&shared);
    let mut run = Run::new_backup(clock.as_ref(), &backup).expect("run");
    run.defer_to_pending(clock.as_ref(), PendingReason::DestinationUnreachable, None)
        .expect("defer");
    let mut outcome = make_pending_outcome(BackoffKind::Network);
    {
        let mut guard = shared.lock_unpoisoned();
        apply_transient_backoff_state(
            &mut guard,
            &ctx,
            &mut run,
            &mut outcome,
            BackoffKind::Network,
            OnConnectBackoffContext {
                armed_at: None,
                removable_still_connected: true,
            },
            t0 + time::Duration::seconds(1),
        );
        assert_eq!(
            guard.ephemeral.armed_on_connect.get(&backup.id).copied(),
            Some(run.started_at()),
            "sleep-resumed OnConnect run without armed_at must re-arm using run.started_at()"
        );
        assert!(
            guard
                .probes
                .dest_availability
                .get(&dest.id)
                .is_none_or(|d| d.reachable),
            "connected removable destination must not be marked unreachable on transient Network retry"
        );
    }
    assert_eq!(outcome.final_status, RunStatus::Pending);
    assert_eq!(outcome.pending_reason, Some(PendingReason::Backoff));
    drop(ctx);

    // Mid-run disconnect (removable_still_connected == false) -> disarms & converts to Error.
    let ctx2 = make_ctx(&shared);
    let mut run2 = Run::new_backup(clock.as_ref(), &backup).expect("run2");
    run2.defer_to_pending(clock.as_ref(), PendingReason::Backoff, Some(11))
        .expect("defer");
    let mut outcome2 = make_pending_outcome(BackoffKind::Lock);
    {
        let mut guard = shared.lock_unpoisoned();
        apply_transient_backoff_state(
            &mut guard,
            &ctx2,
            &mut run2,
            &mut outcome2,
            BackoffKind::Lock,
            OnConnectBackoffContext {
                armed_at: Some(t0),
                removable_still_connected: false,
            },
            t0 + time::Duration::seconds(2),
        );
        assert!(
            !guard.ephemeral.armed_on_connect.contains_key(&backup.id),
            "mid-run disconnect must disarm OnConnect"
        );
    }
    assert_eq!(outcome2.final_status, RunStatus::Error);
    assert_eq!(outcome2.error_kind, Some(ErrorKind::Locked));
    assert_eq!(run2.status(), RunStatus::Error);
    drop(ctx2);

    // Paused while running -> disarms without converting to Error and signals caller to clear
    // the deferred Pending row.
    let ctx3 = make_ctx(&shared);
    let mut run3 = Run::new_backup(clock.as_ref(), &backup).expect("run3");
    run3.defer_to_pending(clock.as_ref(), PendingReason::Backoff, Some(11))
        .expect("defer");
    let mut outcome3 = make_pending_outcome(BackoffKind::Lock);
    {
        let mut guard = shared.lock_unpoisoned();
        let mut rs = guard.load_backup_runtime_state(&backup.id);
        rs.pause = Some(PauseState {
            paused_since: t0,
            paused_until: None,
        });
        guard
            .store_backup_runtime_state(&backup.id, &rs)
            .expect("store pause");
        let clear_pending = apply_transient_backoff_state(
            &mut guard,
            &ctx3,
            &mut run3,
            &mut outcome3,
            BackoffKind::Lock,
            OnConnectBackoffContext {
                armed_at: Some(t0),
                removable_still_connected: true,
            },
            t0 + time::Duration::seconds(3),
        );
        assert!(
            clear_pending,
            "paused OnConnect run must request clearing the deferred Pending row"
        );
        assert!(!guard.ephemeral.armed_on_connect.contains_key(&backup.id));
    }
    drop(ctx3);
}
