// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Global/timed pause (`AC-M3-07-2`, `-3`, `-4`), sleep inhibitors and `PrepareForSleep`
//! (`AC-M3-09-1`, `-2`, `-3`), daemon-start catch-up and schedule anchoring (`AC-M3-10-1` .. `-3`,
//! `AC-M3-01-8`), manual-only overdue suppression (`AC-M6-43-2`), and scheduler regressions.

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, TickClock, daemon_paths, spawn_test_daemon};
use common::fakes::{
    DesktopFakes, FakeLogindHandle, FakePortalInhibitHandle, LockableSecretStore, StdFakes,
    fetch_dbusmenu_items, notifications_for, read_sni_string_prop, start_fake_sni_watcher,
    wait_for_notifications, wait_for_sni_service,
};
use common::fixtures::{LocalBackupFixture, connect_rest_repo, seed_local_destination};
use common::isolation::{ResticVariant, latest_variant, restic_variants_latest, run_isolated_test};
use common::restic_spy::ResticWrapper;
use common::revision::UpdateNow;
use common::state_wait::{
    assert_dbus_error_name, backup_summary, count_runs, dest_summary, executed_runs, wait_for_state,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, Destination, DestinationKind, MaintenanceEntrySchedule, MaintenanceSchedule,
    ResticProvider, Run, RunKind, RunStatus, Schedule, Source, TimeOfDay, Weekday,
};
use kestic_core::run::history::RunHistory;
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::DaemonStateDto;
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::{try_poll_every, wait_until, wait_until_within};
use std::fs;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;
use time::{Duration as TimeDuration, OffsetDateTime};

/// XDG portal inhibit flags: 4 = suspend, 8 = idle.
const PORTAL_IDLE_AND_SUSPEND: u32 = 12;
/// 2026-12-01 14:00 Europe/Zurich: the daily 12:00 slots of Nov 30 and Dec 1 were missed.
const CATCHUP_NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);
/// Saturday 2026-11-21 16:31 Europe/Zurich.
const SAT_1631: OffsetDateTime = datetime!(2026-11-21 15:31:00 UTC);
/// Saturday 2026-11-21 16:32:05 Europe/Zurich.
const SAT_1632: OffsetDateTime = datetime!(2026-11-21 15:32:05 UTC);

fn start_rig(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    start: OffsetDateTime,
    configure: impl FnOnce(&mut TestDaemonOpts<'_>),
) -> (DaemonRig, LocalBackupFixture) {
    let rig = DaemonRig::start(root, variant, base, start, configure);
    let fx = rig.add_backup("Docs", |_| {});
    // Wait for scheduler baselines before mutating clock/pause state.
    rig.clock.wait_ticks(2);
    (rig, fx)
}

/// AC-M3-07-2 (FR-13a): global pause -> (a) no scheduled run, (b) no maintenance run,
/// (c) a manual run still starts.
#[test]
fn ac_m3_07_2_global_pause_blocks_schedule_and_maintenance_but_not_manual_runs() {
    run_isolated_test(
        "ac_m3_07_2_global_pause_blocks_schedule_and_maintenance_but_not_manual_runs",
        "KESTIC_M3_07_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                // Friday 11:59:30 CET; Sunday 12:00 brings backup slots and prune/check due.
                let (rig, fx) = start_rig(
                    root,
                    &variant,
                    "M3P2",
                    datetime!(2026-12-04 10:59:30 UTC),
                    |_| {},
                );
                let client = &rig.daemon.client;
                let repo_before = rig.wrapper.started_repo_count();
                client
                    .pause_global(&PauseDuration::Indefinite)
                    .expect("PauseGlobal");

                rig.clock.set(datetime!(2026-12-06 11:00:05 UTC));
                rig.clock.wait_ticks(2);
                let paused = client.get_state().expect("GetState");
                assert!(paused.overall.paused, "{}: globally paused", variant.label);
                assert_eq!(
                    rig.wrapper.of('S', "backup").len(),
                    0,
                    "{}: (a) no scheduled backup while paused",
                    variant.label
                );
                assert_eq!(
                    executed_runs(&paused, &fx.backup.id),
                    0,
                    "{}: (a) no run recorded",
                    variant.label
                );
                assert_eq!(
                    rig.wrapper.started_repo_count(),
                    repo_before,
                    "{}: (b) no maintenance (or any other restic) process while paused: {:?}",
                    variant.label,
                    rig.wrapper.entries()
                );

                client
                    .start_backup(&fx.backup_id_str)
                    .expect("manual start");
                wait_for_state(client, Duration::from_secs(30), "manual Ok", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                assert_eq!(
                    rig.wrapper.of('S', "backup").len(),
                    1,
                    "{}: (c) the manual run started despite the pause",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-07-3 (FR-13a): pause "for 4 hours" from 10:00 -> at 14:00 (a) the pause is lifted and
/// (b) the slot missed during the pause is caught up exactly once.
#[test]
fn ac_m3_07_3_timed_pause_expires_and_missed_slot_is_caught_up_once() {
    run_isolated_test(
        "ac_m3_07_3_timed_pause_expires_and_missed_slot_is_caught_up_once",
        "KESTIC_M3_07_3_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                // 10:00 CET.
                let (rig, fx) = start_rig(
                    root,
                    &variant,
                    "M3P3",
                    datetime!(2026-12-01 09:00:00 UTC),
                    |_| {},
                );
                let client = &rig.daemon.client;
                client
                    .pause_global(&PauseDuration::Hours { hours: 4 })
                    .expect("PauseGlobal(4h)");

                // 12:30 CET: 12:00 slot passed during the pause.
                rig.clock.set(datetime!(2026-12-01 11:30:00 UTC));
                rig.clock.wait_ticks(2);
                let during = client.get_state().expect("GetState");
                assert!(
                    during.overall.paused,
                    "{}: still paused at 12:30",
                    variant.label
                );
                assert_eq!(
                    executed_runs(&during, &fx.backup.id),
                    0,
                    "{}: nothing runs during the pause",
                    variant.label
                );

                // 14:00 CET: pause over.
                rig.clock.set(datetime!(2026-12-01 13:00:05 UTC));
                let done = wait_for_state(client, Duration::from_secs(30), "catch-up Ok", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                assert!(
                    !done.overall.paused,
                    "{}: (a) pause lifted at 14:00",
                    variant.label
                );
                rig.clock.wait_ticks(2);
                let after = client.get_state().expect("GetState");
                assert_eq!(
                    executed_runs(&after, &fx.backup.id),
                    1,
                    "{}: (b) the missed slot is caught up exactly once",
                    variant.label
                );
                assert_eq!(
                    rig.wrapper.of('S', "backup").len(),
                    1,
                    "{}: (b) one restic backup process",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-07-4 (FR-13a): pause across three slots -> (a) no overdue warning during the pause,
/// (b) tray shows "Paused since ..." with SNI status `Active`, (c) after the pause only later slots
/// count towards "overdue".
#[test]
fn ac_m3_07_4_pause_over_three_slots_has_no_overdue_alert_and_counts_only_later_slots() {
    run_isolated_test(
        "ac_m3_07_4_pause_over_three_slots_has_no_overdue_alert_and_counts_only_later_slots",
        "KESTIC_M3_07_4_INNER",
        |root| {
            // On battery so that no catch-up run can start after the pause.
            let fakes = StdFakes::start_with_power(true, 50.0);
            let variant = latest_variant();
            let (rig, fx) = start_rig(
                root,
                &variant,
                "M3P4",
                datetime!(2026-12-01 09:00:00 UTC),
                |_| {},
            );
            let client = &rig.daemon.client;
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));

            client
                .pause_global(&PauseDuration::Indefinite)
                .expect("PauseGlobal");
            // Slots on Dec 1, 2, 3 (12:00 CET) pass while paused; now Dec 3 15:00 CET.
            rig.clock.set(datetime!(2026-12-03 14:00:00 UTC));
            rig.clock.wait_ticks(2);

            let paused = client.get_state().expect("GetState");
            // (a) no overdue state and no notification during the pause.
            assert!(
                !backup_summary(&paused, &fx.backup.id).is_overdue,
                "(a) not overdue while paused"
            );
            assert_eq!(
                notifications_for(&fakes.notif, "BackupOverdue").len(),
                0,
                "(a) no overdue warning during the pause: {:?}",
                fakes.notif.snapshot()
            );
            // (b) tray: status Active and "Paused since ...".
            assert_eq!(
                read_sni_string_prop(client.connection(), &sni_service, "Status"),
                "Active",
                "(b) SNI status during pause"
            );
            let menu = fetch_dbusmenu_items(client.connection(), &sni_service);
            assert!(
                menu.iter().any(|e| e.label.contains("Paused since")),
                "(b) tray menu names the pause start: {menu:?}"
            );

            // Resume Dec 3 15:00 CET: slots before this moment never count.
            client.resume_global().expect("ResumeGlobal");
            rig.clock.set(datetime!(2026-12-04 11:00:05 UTC));
            rig.clock.wait_ticks(2);
            let one_slot = client.get_state().expect("GetState");
            assert!(
                !backup_summary(&one_slot, &fx.backup.id).is_overdue,
                "(c) one slot after the pause is not overdue (three paused slots are ignored)"
            );
            assert_eq!(
                notifications_for(&fakes.notif, "BackupOverdue").len(),
                0,
                "(c) no overdue notification after the first slot following the pause"
            );
            rig.clock.set(datetime!(2026-12-05 11:00:05 UTC));
            wait_for_state(
                client,
                Duration::from_secs(10),
                "overdue after 2 slots",
                |s| backup_summary(s, &fx.backup.id).is_overdue,
            );
            wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(5));
            rig.daemon.stop();
        },
    );
}

/// AC-M3-09-1: while a run is active Kestic holds (a) a portal inhibit (idle + suspend) and
/// (b) a logind `sleep` inhibitor in `delay` mode; (c) both are released after the run ended.
#[test]
fn ac_m3_09_1_run_holds_portal_and_logind_inhibitors_and_releases_them_at_end() {
    run_isolated_test(
        "ac_m3_09_1_run_holds_portal_and_logind_inhibitors_and_releases_them_at_end",
        "KESTIC_M3_09_1_INNER",
        |root| {
            let _std_fakes = StdFakes::start();
            let logind = FakeLogindHandle::start();
            let portal = FakePortalInhibitHandle::start();
            for variant in restic_variants_latest() {
                let portal_before = portal.recorder.inhibit_count.load(Ordering::SeqCst);
                let closed_before = portal.recorder.closed_count.load(Ordering::SeqCst);
                let logind_before = logind.inhibit_call_count();
                let (rig, fx) = start_rig(
                    root,
                    &variant,
                    "M3S1",
                    datetime!(2026-12-01 10:59:30 UTC),
                    |opts| opts.enable_portal_inhibit = true,
                );
                let client = &rig.daemon.client;
                rig.wrapper.hold("backup");

                client.start_backup(&fx.backup_id_str).expect("start run");
                wait_for_state(client, Duration::from_secs(15), "running", |s| {
                    backup_summary(s, &fx.backup.id).active_run.is_some()
                });
                // (a) portal inhibit: exactly one, idle + suspend.
                wait_until("portal inhibit", || {
                    portal.recorder.inhibit_count.load(Ordering::SeqCst) > portal_before
                });
                assert_eq!(
                    portal.recorder.inhibit_count.load(Ordering::SeqCst) - portal_before,
                    1,
                    "{}: (a) one portal inhibit",
                    variant.label
                );
                assert_eq!(
                    portal.recorder.last_flags.load(Ordering::SeqCst),
                    PORTAL_IDLE_AND_SUSPEND,
                    "{}: (a) idle + suspend flags",
                    variant.label
                );
                assert_eq!(
                    portal.recorder.last_reason.lock().expect("lock").as_str(),
                    "Backing up Docs",
                    "{}: (a) the inhibit reason names the running backup",
                    variant.label
                );
                // (b) logind: one `sleep` inhibitor with mode `delay`, FD held open.
                wait_until("logind inhibitor", || {
                    logind.inhibit_call_count() > logind_before
                });
                let calls = logind.inhibit_calls();
                let call = &calls[logind_before];
                assert_eq!(call.0, "sleep", "{}: (b) what", variant.label);
                assert_eq!(call.3, "delay", "{}: (b) mode", variant.label);
                assert_eq!(
                    calls.len() - logind_before,
                    1,
                    "{}: (b) one inhibit",
                    variant.label
                );
                assert_eq!(
                    logind.open_inhibitor_count(),
                    1,
                    "{}: (b) inhibitor FD is held while running",
                    variant.label
                );

                // (c) normal end releases both.
                rig.wrapper.release("backup");
                wait_for_state(client, Duration::from_secs(30), "run Ok", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                wait_until("logind inhibitor released", || {
                    logind.open_inhibitor_count() == 0
                });
                wait_until("portal inhibit closed", || {
                    portal.recorder.closed_count.load(Ordering::SeqCst) > closed_before
                });
                assert_eq!(
                    portal.recorder.closed_count.load(Ordering::SeqCst) - closed_before,
                    1,
                    "{}: (c) portal inhibit released once",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-09-2 (lid closed): `PrepareForSleep(true)` during a run -> (a) SIGTERM to restic,
/// (b) run `unterbrochen`, (c) the `delay` inhibitor is released.
#[test]
fn ac_m3_09_2_prepare_for_sleep_terminates_restic_and_interrupts_run() {
    run_isolated_test(
        "ac_m3_09_2_prepare_for_sleep_terminates_restic_and_interrupts_run",
        "KESTIC_M3_09_2_INNER",
        |root| {
            let _std_fakes = StdFakes::start();
            let logind = FakeLogindHandle::start();
            let _portal = FakePortalInhibitHandle::start();
            for variant in restic_variants_latest() {
                let (rig, fx) = start_rig(
                    root,
                    &variant,
                    "M3S2",
                    datetime!(2026-12-01 10:59:30 UTC),
                    |opts| opts.enable_portal_inhibit = true,
                );
                let client = &rig.daemon.client;
                rig.wrapper.hold("backup");
                client.start_backup(&fx.backup_id_str).expect("start run");
                wait_for_state(client, Duration::from_secs(15), "running", |s| {
                    backup_summary(s, &fx.backup.id).active_run.is_some()
                });
                rig.wrapper
                    .wait_for('S', "backup", 1, Duration::from_secs(5));
                wait_until("logind inhibitor held", || {
                    logind.open_inhibitor_count() == 1
                });

                logind.emit_prepare_for_sleep(true);
                let state = wait_for_state(client, Duration::from_secs(15), "interrupted", |s| {
                    let b = backup_summary(s, &fx.backup.id);
                    b.active_run.is_none()
                        && b.last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Interrupted)
                });
                // (a) restic received SIGTERM.
                assert_eq!(
                    rig.wrapper.of('T', "backup").len(),
                    1,
                    "{}: (a) SIGTERM reached the restic process: {:?}",
                    variant.label,
                    rig.wrapper.entries()
                );
                // (b) run interrupted.
                let last_run = backup_summary(&state, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .expect("last_run present");
                assert_eq!(
                    last_run.status(),
                    RunStatus::Interrupted,
                    "{}: (b)",
                    variant.label
                );
                assert_eq!(
                    last_run.interruption_reason(),
                    Some(kestic_i18n::codes::InterruptionReason::Sleep),
                    "{}: (b) sleep interruption_reason",
                    variant.label
                );
                // (c) delay inhibitor released.
                wait_until("logind delay inhibitor released", || {
                    logind.open_inhibitor_count() == 0
                });
                rig.wrapper.release("backup");
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-09-3: after an interrupted run `PrepareForSleep(false)` makes the backup (a)
/// `ausstehend` and (b) it starts as soon as the run conditions are met.
#[test]
fn ac_m3_09_3_after_wake_up_interrupted_backup_is_pending_then_starts() {
    run_isolated_test(
        "ac_m3_09_3_after_wake_up_interrupted_backup_is_pending_then_starts",
        "KESTIC_M3_09_3_INNER",
        |root| {
            let std_fakes = StdFakes::start();
            let logind = FakeLogindHandle::start();
            let _portal = FakePortalInhibitHandle::start();
            for variant in restic_variants_latest() {
                std_fakes.upower.set_on_battery(false, 100.0);
                let (rig, fx) = start_rig(
                    root,
                    &variant,
                    "M3S3",
                    datetime!(2026-12-01 10:59:30 UTC),
                    |opts| opts.enable_portal_inhibit = true,
                );
                let client = &rig.daemon.client;
                rig.wrapper.hold("backup");
                client.start_backup(&fx.backup_id_str).expect("start run");
                wait_for_state(client, Duration::from_secs(15), "running", |s| {
                    backup_summary(s, &fx.backup.id).active_run.is_some()
                });
                logind.emit_prepare_for_sleep(true);
                wait_for_state(client, Duration::from_secs(15), "interrupted", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Interrupted)
                });
                rig.wrapper.release("backup");

                // Wake up while on battery: the backup waits.
                std_fakes.upower.set_on_battery(true, 60.0);
                logind.emit_prepare_for_sleep(false);
                let pending = wait_for_state(client, Duration::from_secs(10), "pending", |s| {
                    backup_summary(s, &fx.backup.id)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("on_battery")
                });
                assert!(
                    backup_summary(&pending, &fx.backup.id).active_run.is_none(),
                    "{}: (a) pending, not running",
                    variant.label
                );
                rig.clock.wait_ticks(2);
                let still = client.get_state().expect("GetState");
                assert_eq!(
                    backup_summary(&still, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::status),
                    Some(RunStatus::Interrupted),
                    "{}: (a) no run started on battery",
                    variant.label
                );

                // (b) conditions met -> starts without waiting for another slot.
                std_fakes.upower.set_on_battery(false, 100.0);
                let resumed = wait_for_state(client, Duration::from_secs(30), "resumed Ok", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                let statuses: Vec<RunStatus> = resumed
                    .recent_runs
                    .iter()
                    .filter(|r| r.backup_id() == Some(&fx.backup.id))
                    .map(kestic_core::model::Run::status)
                    .filter(|s| *s != RunStatus::Pending)
                    .collect();
                assert_eq!(
                    statuses.len(),
                    2,
                    "{}: (b) exactly one resumed run after the interrupted one: {statuses:?}",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// Lid closed during a run: a burst of UPower / NetworkManager signals must not keep
/// the system monitor from delivering `PrepareForSleep(true)`.
#[test]
fn m3_acceptance_prepare_for_sleep_arrives_after_signal_burst() {
    run_isolated_test(
        "m3_acceptance_prepare_for_sleep_arrives_after_signal_burst",
        "KESTIC_M3_ACC_SLEEP_BURST_INNER",
        |_root| {
            let std_fakes = StdFakes::start();
            let logind = FakeLogindHandle::start();
            let _portal = FakePortalInhibitHandle::start();
            let (tx, rx) = mpsc::channel();
            let monitor = kestic_daemon::monitors::SystemMonitorHandle::start(
                kestic_daemon::monitors::MonitorBusConfig {
                    use_session_bus: true,
                    ..Default::default()
                },
                tx,
                None,
            );
            // The monitor reports a power change once all its match rules are registered.
            let mut on_battery = false;
            wait_until_within(Duration::from_secs(10), "the monitor's match rules", || {
                on_battery = !on_battery;
                std_fakes.upower.set_on_battery(on_battery, 80.0);
                matches!(
                    rx.recv_timeout(Duration::from_millis(100)),
                    Ok(kestic_daemon::monitors::SystemMonitorEvent::EnvironmentChanged(_))
                )
            });

            for i in 0..300 {
                std_fakes.upower.set_on_battery(i % 2 == 0, 80.0);
            }
            logind.emit_prepare_for_sleep(true);

            let got_sleep = try_poll_every(Duration::from_secs(10), Duration::ZERO, || {
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(kestic_daemon::monitors::SystemMonitorEvent::PrepareForSleep(true)) => {
                        Some(true)
                    }
                    Ok(_) | Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => Some(false),
                }
            }) == Some(true);
            monitor.stop();

            assert!(
                got_sleep,
                "PrepareForSleep(true) must arrive within 10 s after a signal burst"
            );
        },
    );
}

struct CatchupSeed {
    backup: Backup,
    wrapper: ResticWrapper,
    stuck_run: Run,
}

/// Writes `config.toml` + `history.db` (baseline Nov 29 12:00 UTC, no success, one stuck `Running`
/// run) and initialises the repository with the real restic binary.
fn seed_overdue_backup(
    root: &Path,
    variant: &ResticVariant,
    sub: &str,
    clock: &TickClock,
) -> CatchupSeed {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("data.txt"), b"catch-up payload").expect("write src");

    let (dest, _password) = seed_local_destination(root, &variant.bin, "Seeded", &repo_dir);
    let mut backup = Backup::new("Overdue", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };

    let wrapper = ResticWrapper::create(&root.join(sub).join("wrapper"), &variant.bin);
    let mut cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: wrapper.path.clone(),
        },
        ..Default::default()
    };
    cfg.destinations.push(dest);
    cfg.backups.push(backup.clone());
    save_config(&cfg_path, &cfg).expect("save config");

    let mut history = RunHistory::open(&state_dir).expect("open history");
    let stuck_run = Run::new_backup(clock, &backup).expect("stuck run");
    history.upsert_run(&stuck_run, &[]).expect("seed stuck run");
    let mut state = history
        .get_backup_runtime_state(&backup.id)
        .expect("runtime state");
    state.baseline_at = Some(datetime!(2026-11-29 12:00:00 UTC));
    history
        .upsert_backup_runtime_state(&backup.id, &state)
        .expect("seed baseline");
    CatchupSeed {
        backup,
        wrapper,
        stuck_run,
    }
}

fn executed_catchup(state: &DaemonStateDto, seed: &CatchupSeed) -> usize {
    state
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(&seed.backup.id))
        .filter(|r| r.id() != seed.stuck_run.id() && r.status() != RunStatus::Pending)
        .count()
}

/// AC-M3-10-1 (§5.2, NFR-11): daemon start with an overdue backup and met conditions ->
/// (a) exactly one catch-up run, (b) the "overdue" notification.
#[test]
fn ac_m3_10_1_daemon_start_catches_up_overdue_backup_once_and_notifies() {
    run_isolated_test(
        "ac_m3_10_1_daemon_start_catches_up_overdue_backup_once_and_notifies",
        "KESTIC_M3_10_1_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 80.0);
            for variant in restic_variants_latest() {
                fakes.notif.clear();
                fakes.upower.set_on_battery(false, 80.0);
                let sub = variant.sub("M3T1");
                let clock = Arc::new(TickClock::new(CATCHUP_NOW));
                let seed = seed_overdue_backup(root, &variant, &sub, &clock);
                let bus = variant.bus_name("M3T1");
                let mut opts =
                    TestDaemonOpts::new(&sub, &bus, &seed.wrapper.path, Arc::clone(&clock) as _);
                opts.scheduler_tick_counter = Some(clock.tick_counter());
                let daemon = spawn_test_daemon(root, opts);
                let client = &daemon.client;

                // (a) exactly one catch-up run (not one per missed slot).
                wait_for_state(client, Duration::from_secs(30), "catch-up Ok", |s| {
                    backup_summary(s, &seed.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| {
                            r.id() != seed.stuck_run.id() && r.status() == RunStatus::Ok
                        })
                });
                clock.wait_ticks(2);
                let state = client.get_state().expect("GetState");
                assert_eq!(
                    executed_catchup(&state, &seed),
                    1,
                    "{}: (a) one run",
                    variant.label
                );
                assert_eq!(
                    seed.wrapper.of('S', "backup").len(),
                    1,
                    "{}: (a) one restic backup process",
                    variant.label
                );
                // (b) "overdue" notification, exactly once.
                wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(5));
                assert_eq!(
                    notifications_for(&fakes.notif, "BackupOverdue").len(),
                    1,
                    "{}: (b) exactly one overdue notification: {:?}",
                    variant.label,
                    fakes.notif.snapshot()
                );
                daemon.stop();
            }
        },
    );
}

/// AC-M3-10-2 (§5.2, negative): overdue backup, run condition unmet at daemon start ->
/// (a) `ausstehend` (run condition), (b) no run.
#[test]
fn ac_m3_10_2_daemon_start_with_unmet_condition_keeps_overdue_backup_pending() {
    run_isolated_test(
        "ac_m3_10_2_daemon_start_with_unmet_condition_keeps_overdue_backup_pending",
        "KESTIC_M3_10_2_INNER",
        |root| {
            let _fakes = StdFakes::start_with_power(true, 80.0);
            let variant = latest_variant();
            let sub = variant.sub("M3T2");
            let clock = Arc::new(TickClock::new(CATCHUP_NOW));
            let seed = seed_overdue_backup(root, &variant, &sub, &clock);
            let bus = variant.bus_name("M3T2");
            let mut opts =
                TestDaemonOpts::new(&sub, &bus, &seed.wrapper.path, Arc::clone(&clock) as _);
            opts.scheduler_tick_counter = Some(clock.tick_counter());
            let daemon = spawn_test_daemon(root, opts);
            let client = &daemon.client;

            // (a) pending because of the run condition (battery).
            let pending = wait_for_state(client, Duration::from_secs(10), "pending", |s| {
                backup_summary(s, &seed.backup.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("on_battery")
            });
            assert!(
                backup_summary(&pending, &seed.backup.id).is_overdue,
                "(a) the backup is overdue and waits for the run condition"
            );
            // (b) no run starts.
            clock.wait_ticks(2);
            let state = client.get_state().expect("GetState");
            assert_eq!(executed_catchup(&state, &seed), 0, "(b) no run executed");
            assert_eq!(
                seed.wrapper.of('S', "backup").len(),
                0,
                "(b) no restic backup process"
            );
            daemon.stop();
        },
    );
}

/// AC-M3-10-3 (§5.1) & AC-M1-10-2: a run still marked `läuft` in the history is set to
/// `unterbrochen` (with `finished_at` recorded) when the daemon starts, before new runs are
/// planned.
#[test]
fn ac_m3_10_3_daemon_start_marks_running_run_interrupted_before_planning() {
    run_isolated_test(
        "ac_m3_10_3_daemon_start_marks_running_run_interrupted_before_planning",
        "KESTIC_M3_10_3_INNER",
        |root| {
            // On battery so the due backup is not planned into a run that would hide the check.
            let _fakes = StdFakes::start_with_power(true, 80.0);
            let variant = latest_variant();
            let sub = variant.sub("M3T3");
            let clock = Arc::new(TickClock::new(CATCHUP_NOW));
            let seed = seed_overdue_backup(root, &variant, &sub, &clock);
            assert_eq!(seed.stuck_run.status(), RunStatus::Running, "precondition");
            let bus = variant.bus_name("M3T3");
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::new(&sub, &bus, &seed.wrapper.path, Arc::clone(&clock) as _),
            );

            let detail = daemon
                .client
                .get_run_detail(seed.stuck_run.id().as_str())
                .expect("GetRunDetail");
            assert_eq!(
                detail.run.status(),
                RunStatus::Interrupted,
                "the stuck run is interrupted at daemon start"
            );
            assert!(
                detail.run.finished_at().is_some(),
                "AC-M1-10-2: interrupted run has finished_at over D-Bus"
            );
            let persisted = RunHistory::open(&daemon.state_dir)
                .expect("open history")
                .get_run(seed.stuck_run.id())
                .expect("query")
                .expect("run persisted");
            assert_eq!(persisted.status(), RunStatus::Interrupted, "persisted");
            assert!(
                persisted.finished_at().is_some(),
                "AC-M1-10-2: interrupted run persists finished_at"
            );
            daemon.stop();
        },
    );
}

/// AC-M3-01-8 through the daemon: saved schedules count from the change.
#[test]
fn ac_m3_01_8_saved_schedules_count_from_the_change() {
    run_isolated_test(
        "ac_m3_01_8_saved_schedules_count_from_the_change",
        "KESTIC_AC_M3_01_8_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3A8",
                datetime!(2026-11-20 09:00:00 UTC),
                |_| {},
            );
            let client = &rig.daemon.client;
            let dest = rig.add_destination("Anchor Vault", |_| {});
            let no_conditions = |b: &mut Backup| {
                b.run_conditions.require_ac_power = false;
                b.run_conditions.require_network = false;
            };
            let ran = rig.add_backup_to(&dest, "Ran Friday", |b| {
                b.schedule = Schedule::Weekly {
                    weekday: Weekday::Sunday,
                    time: TimeOfDay::new(23, 0).expect("valid time"),
                };
                no_conditions(b);
            });
            let manual = rig.add_backup_to(&dest, "Manual", |b| {
                b.schedule = Schedule::ManualOnly;
                no_conditions(b);
            });
            client.start_backup(ran.id.as_str()).expect("Friday run");
            wait_for_state(client, Duration::from_secs(30), "Friday run ok", |s| {
                backup_summary(s, &ran.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            });
            rig.clock.wait_ticks(2);

            let backups_before = rig.wrapper.of('S', "backup").len();
            rig.clock.set(SAT_1631);
            let maintenance = MaintenanceSchedule {
                check: MaintenanceEntrySchedule::Daily {
                    time: TimeOfDay::new(16, 32).expect("valid time"),
                },
                ..MaintenanceSchedule::default()
            };
            client
                .update_destination_maintenance(dest.id.as_str(), &maintenance)
                .expect("save verify schedule");
            let mut changed = ran.clone();
            changed.schedule = Schedule::Daily {
                time: TimeOfDay::new(14, 0).expect("valid time"),
            };
            client.update_backup_now(&changed).expect("change schedule");
            let mut switched = manual.clone();
            switched.schedule = Schedule::Daily {
                time: TimeOfDay::NOON,
            };
            client
                .update_backup_now(&switched)
                .expect("switch from manual only");
            rig.clock.wait_ticks(2);
            assert!(
                rig.wrapper.of('S', "check").is_empty(),
                "(a) no check at 16:31: {:?}",
                rig.wrapper.entries()
            );
            assert_eq!(
                rig.wrapper.of('S', "backup").len(),
                backups_before,
                "no backup process starts right after the schedule changes"
            );
            let state = client.get_state().expect("GetState");
            assert!(
                backup_summary(&state, &ran.id).active_run.is_none(),
                "(c) changed backup does not run"
            );
            assert!(
                backup_summary(&state, &manual.id).active_run.is_none(),
                "(f) switched backup does not run"
            );

            rig.clock.set(SAT_1632);
            rig.wrapper
                .wait_for('S', "check", 1, Duration::from_secs(30));
            rig.daemon.stop();
        },
    );
}

/// AC-M6-43-2: a manual-only backup last saved ten days ago is not overdue (a), not counted in
/// the overall status (b) and gets no overdue notification (c), while a daily backup with the
/// same history does (control).
#[test]
fn ac_m6_43_2_manual_only_not_overdue_no_notification() {
    run_isolated_test(
        "ac_m6_43_2_manual_only_not_overdue_no_notification",
        "KESTIC_M6_43_2_INNER",
        |root| {
            // On battery: no seeded backup starts.
            let fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let sub = variant.sub("M6S43N");
            let (cfg_path, state_dir) = daemon_paths(root, &sub);
            let repo_dir = root.join(&sub).join("repo");
            let src_dir = root.join(&sub).join("src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            let (dest, _password) = seed_local_destination(root, &variant.bin, "Seeded", &repo_dir);
            let mut manual =
                Backup::new("Manual", Source::folder(&src_dir), dest.id.clone()).expect("manual");
            manual.schedule = Schedule::ManualOnly;
            let mut daily =
                Backup::new("Daily", Source::folder(&src_dir), dest.id.clone()).expect("daily");
            daily.schedule = Schedule::Daily {
                time: TimeOfDay::NOON,
            };
            let mut cfg = AppConfig::default();
            cfg.destinations.push(dest);
            cfg.backups.extend([manual.clone(), daily.clone()]);
            save_config(&cfg_path, &cfg).expect("save config");

            let ten_days_ago = CATCHUP_NOW - TimeDuration::days(10);
            let mut history = RunHistory::open(&state_dir).expect("open history");
            for backup in [&manual, &daily] {
                let c = FakeClock::new(ten_days_ago);
                let mut run = Run::new_backup(&c, backup).expect("run");
                c.advance(Duration::from_secs(60));
                run.finish_ok(&c, Some(0)).expect("ok");
                history.upsert_run(&run, &[]).expect("seed run");
                let mut state = history
                    .get_backup_runtime_state(&backup.id)
                    .expect("runtime state");
                state.baseline_at = Some(ten_days_ago);
                history
                    .upsert_backup_runtime_state(&backup.id, &state)
                    .expect("seed baseline");
            }

            let clock = Arc::new(TickClock::new(CATCHUP_NOW));
            let bus = variant.bus_name("M6S43N");
            let mut opts = TestDaemonOpts::new(&sub, &bus, &variant.bin, Arc::clone(&clock) as _);
            opts.scheduler_tick_counter = Some(clock.tick_counter());
            let daemon = spawn_test_daemon(root, opts);
            wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(10));
            clock.set(CATCHUP_NOW + TimeDuration::hours(2));
            clock.wait_ticks(2);
            let state = daemon.client.get_state().expect("GetState");
            assert!(
                !backup_summary(&state, &manual.id).is_overdue,
                "(a) manual-only backup is not overdue"
            );
            assert!(
                backup_summary(&state, &daily.id).is_overdue,
                "control: daily backup with the same history is overdue"
            );
            assert_eq!(
                state.overall.overdue_count, 1,
                "(b) only the daily backup counts as overdue"
            );
            let notices = notifications_for(&fakes.notif, "BackupOverdue");
            assert_eq!(
                notices.len(),
                1,
                "(c) one overdue notification in total: {notices:?}"
            );
            assert!(
                notices[0].summary.starts_with("Daily"),
                "(c) the only overdue notification is the daily backup's: {notices:?}"
            );
            daemon.stop();
        },
    );
}

#[test]
fn m3_pause_overflow_returns_invalid_input_without_panic() {
    run_isolated_test(
        "m3_pause_overflow_returns_invalid_input_without_panic",
        "KESTIC_M3_REG_PAUSE_INNER",
        |root| {
            let _sni_conn = start_fake_sni_watcher();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegPause",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                },
            );
            let client = &rig.daemon.client;
            let bid_str = rig.add_backup("PauseBk", |_| {}).backup_id_str;

            let err_global_max = client
                .pause_global(&PauseDuration::Hours { hours: u32::MAX })
                .expect_err("PauseGlobal(u32::MAX) must fail cleanly");
            assert_dbus_error_name(&err_global_max, "net.daester.Kestic.Error.InvalidInput");

            let err_global_zero = client
                .pause_global(&PauseDuration::Hours { hours: 0 })
                .expect_err("PauseGlobal(0h) must fail cleanly");
            assert_dbus_error_name(&err_global_zero, "net.daester.Kestic.Error.InvalidInput");

            let err_backup_max = client
                .pause_backup(&bid_str, &PauseDuration::Hours { hours: u32::MAX })
                .expect_err("PauseBackup(u32::MAX) must fail cleanly");
            assert_dbus_error_name(&err_backup_max, "net.daester.Kestic.Error.InvalidInput");

            let state = client
                .get_state()
                .expect("daemon remains alive after invalid pause");
            assert!(!state.overall.paused);

            rig.daemon.stop();
        },
    );
}

/// TCP listener that accepts connections but never answers until [`BlackHoleServer::respond_ok`].
struct BlackHoleServer {
    accepted: Arc<AtomicUsize>,
    streams: Arc<Mutex<Vec<TcpStream>>>,
    stop: Arc<AtomicBool>,
    port: u16,
    thread: Option<thread::JoinHandle<()>>,
}

impl BlackHoleServer {
    fn bind(port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind black-hole listener");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let accepted = Arc::new(AtomicUsize::new(0));
        let streams = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (acc_bg, streams_bg, stop_bg) = (
            Arc::clone(&accepted),
            Arc::clone(&streams),
            Arc::clone(&stop),
        );
        let thread = thread::spawn(move || {
            while !stop_bg.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        streams_bg.lock().expect("lock").push(stream);
                        acc_bg.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Self {
            accepted,
            streams,
            stop,
            port,
            thread: Some(thread),
        }
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }

    /// Answers every held connection with `200 OK`, so a pending preflight succeeds.
    fn respond_ok(&self) {
        let mut streams = self.streams.lock().expect("lock");
        for mut s in streams.drain(..) {
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .expect("write black-hole response");
            s.flush().expect("flush black-hole response");
        }
    }
}

impl Drop for BlackHoleServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.streams.lock().expect("lock").clear();
        if let Some(t) = self.thread.take() {
            t.join().expect("join black-hole thread");
        }
    }
}

/// A scheduled start whose preflight hangs on a black-holed REST destination
/// must not block the daemon main loop, so `PrepareForSleep(true)` is handled promptly.
#[test]
fn m3_hung_preflight_does_not_delay_prepare_for_sleep() {
    run_isolated_test(
        "m3_hung_preflight_does_not_delay_prepare_for_sleep",
        "KESTIC_M3_REG_SLEEP_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let logind = FakeLogindHandle::start();
            let mut rest = RestServerGuard::start_no_auth(&root.join("rest-data"));
            let rest_port = rest.port;

            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegSleep",
                datetime!(2026-12-01 10:59:00 UTC),
                |_| {},
            );
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            let local_id = rig
                .add_backup("SleepLocalBk", |b| b.schedule = Schedule::ManualOnly)
                .backup
                .id;
            let rest_dest = Destination::new(
                "SleepRest",
                DestinationKind::Rest {
                    url: rest.url.clone(),
                    username: None,
                },
            )
            .expect("rest dest");
            connect_rest_repo(client, &rig.variant.bin, &rest, &rest_dest);
            let rest_id = rig.add_backup_to(&rest_dest, "SleepRestBk", |_| {}).id;

            // Replace the REST server with a black hole (accepts, never answers).
            rest.stop();
            let black_hole = BlackHoleServer::bind(rest_port);
            assert_eq!(black_hole.port, rest_port);

            // Long-running manual backup on the local destination holds the logind delay inhibitor.
            rig.wrapper.hold("backup");
            client.start_backup(local_id.as_str()).expect("start local");
            wait_until_within(Duration::from_secs(10), "local run + inhibitor", || {
                let s = client.get_state().expect("GetState");
                backup_summary(&s, &local_id).active_run.is_some()
                    && logind.open_inhibitor_count() == 1
            });

            // REST slot becomes due -> scheduled start runs its preflight against the black hole.
            clock.set(datetime!(2026-12-01 11:00:05 UTC));
            wait_until_within(Duration::from_secs(10), "preflight hits black hole", || {
                black_hole.accepted() >= 1
            });
            // One whole tick with the preflight hung in its connection.
            clock.wait_ticks(2);

            let sleep_started = Instant::now();
            logind.emit_prepare_for_sleep(true);
            try_poll_every(Duration::from_secs(15), Duration::from_millis(20), || {
                (logind.open_inhibitor_count() == 0).then_some(())
            });
            let release_elapsed = sleep_started.elapsed();
            assert_eq!(
                logind.open_inhibitor_count(),
                0,
                "logind delay inhibitor must be released after PrepareForSleep(true)"
            );
            assert!(
                release_elapsed < Duration::from_millis(2500),
                "PrepareForSleep(true) handling was delayed by a hung preflight: {release_elapsed:?}"
            );
            let s_sleep = client.get_state().expect("GetState while sleeping");
            assert_eq!(
                backup_summary(&s_sleep, &local_id)
                    .last_run
                    .as_ref()
                    .map(kestic_core::model::Run::status),
                Some(RunStatus::Interrupted)
            );

            // The hung preflight now succeeds: the racing scheduled start must stay blocked.
            black_hole.respond_ok();
            clock.wait_ticks(2);
            let s_after = client.get_state().expect("GetState after racing start");
            assert!(
                backup_summary(&s_after, &rest_id).active_run.is_none(),
                "scheduled start racing with sleep must be blocked by sleep_in_progress"
            );
            assert_eq!(
                count_runs(&state_dir, |r| r.backup_id() == Some(&rest_id)
                    && matches!(r.status(), RunStatus::Running | RunStatus::Ok)),
                0,
                "no restic run for the racing scheduled start"
            );

            rig.wrapper.release("backup");
            rig.daemon.stop();
        },
    );
}

/// While the password store is locked, a due scheduled backup must not re-probe
/// the Secret Service (and `restic version`) on every tick.
#[test]
fn m3_locked_secret_store_does_not_reprobe_every_tick() {
    run_isolated_test(
        "m3_locked_secret_store_does_not_reprobe_every_tick",
        "KESTIC_M3_REG_LOCKED_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let store = Arc::new(LockableSecretStore::new(false));
            let locked = Arc::clone(&store.locked);
            let checks = Arc::clone(&store.availability_checks);

            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegLocked",
                datetime!(2026-12-01 10:59:55 UTC),
                |o| {
                    o.secret_store = Some(store);
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let clock = &rig.clock;
            let bid = rig.add_backup("LockedBk", |_| {}).backup.id;

            locked.store(true, Ordering::SeqCst);
            clock.set(datetime!(2026-12-01 11:00:05 UTC));
            wait_for_state(client, Duration::from_secs(15), "store locked", |s| {
                s.blocking.as_ref().map(|b| b.kind.as_str()) == Some("secret_store_locked")
            });
            let checks_after_first = checks.load(Ordering::SeqCst);
            clock.wait_ticks(3);
            assert_eq!(
                checks.load(Ordering::SeqCst),
                checks_after_first,
                "locked store must not be re-probed on every scheduler tick"
            );
            let s_locked = client.get_state().expect("GetState locked");
            assert!(backup_summary(&s_locked, &bid).last_run.is_none());

            // Store unlocked outside Kestic; the cached probe is retried after the cooldown.
            locked.store(false, Ordering::SeqCst);
            clock.advance(Duration::from_secs(61));
            let ok_state = wait_for_state(
                client,
                Duration::from_secs(20),
                "backup runs after unlock",
                |s| {
                    backup_summary(s, &bid)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            assert!(
                ok_state.blocking.is_none(),
                "blocking state clears once the store is unlocked"
            );

            rig.daemon.stop();
        },
    );
}

/// A user-cancelled scheduled backup or maintenance run counts as handling its
/// slot and must not restart on the next scheduler tick; the next regular slot runs normally.
#[test]
fn m3_user_cancel_does_not_restart_same_slot() {
    run_isolated_test(
        "m3_user_cancel_does_not_restart_same_slot",
        "KESTIC_M3_REG_CANCEL_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegCancel",
                datetime!(2026-12-01 10:59:55 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;
            let bid = rig.add_backup("CancelBk", |_| {}).backup.id;
            let maint_dest = rig.add_destination("CancelMaint", |d| {
                d.maintenance.prune = MaintenanceEntrySchedule::Daily {
                    time: TimeOfDay::new(13, 0).expect("valid time"),
                };
            });
            let is_backup_run = |r: &kestic_core::model::Run| {
                r.backup_id() == Some(&bid) && r.status() != RunStatus::Pending
            };
            let is_maint_run = |r: &kestic_core::model::Run| {
                r.kind() == RunKind::Maintenance && r.destination_id() == &maint_dest.id
            };

            // (a) Scheduled backup at 12:00 CET is cancelled by the user.
            rig.wrapper.hold("backup");
            clock.set(datetime!(2026-12-01 11:00:05 UTC));
            let running = wait_for_state(client, Duration::from_secs(15), "backup running", |s| {
                backup_summary(s, &bid).active_run.is_some()
            });
            let run_id = backup_summary(&running, &bid)
                .active_run
                .as_ref()
                .expect("active run")
                .id()
                .as_str()
                .to_string();
            client.cancel_run(&run_id).expect("cancel backup");
            wait_for_state(client, Duration::from_secs(15), "backup cancelled", |s| {
                let bs = backup_summary(s, &bid);
                bs.active_run.is_none()
                    && bs
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Cancelled)
            });
            clock.wait_ticks(3);
            assert_eq!(
                count_runs(&state_dir, is_backup_run),
                1,
                "cancelled scheduled backup must not restart on the next tick"
            );
            rig.wrapper.release("backup");

            // (b) Scheduled maintenance (prune 13:00 CET) is cancelled by the user.
            rig.wrapper.hold("prune");
            clock.set(datetime!(2026-12-01 12:00:05 UTC));
            let maint_running = wait_for_state(
                client,
                Duration::from_secs(15),
                "maintenance running",
                |s| dest_summary(s, &maint_dest.id).maintenance_running,
            );
            let maint_run_id = dest_summary(&maint_running, &maint_dest.id)
                .last_maintenance_run
                .as_ref()
                .expect("maintenance run")
                .id()
                .as_str()
                .to_string();
            client
                .cancel_run(&maint_run_id)
                .expect("cancel maintenance");
            wait_for_state(
                client,
                Duration::from_secs(15),
                "maintenance cancelled",
                |s| {
                    let ds = dest_summary(s, &maint_dest.id);
                    !ds.maintenance_running
                        && ds
                            .last_maintenance_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Cancelled)
                },
            );
            clock.wait_ticks(3);
            assert_eq!(
                count_runs(&state_dir, is_maint_run),
                1,
                "cancelled scheduled maintenance must not restart on the next tick"
            );
            rig.wrapper.release("prune");

            // (c) Next regular slots run normally.
            clock.set(datetime!(2026-12-02 11:00:05 UTC));
            wait_for_state(client, Duration::from_secs(20), "next backup slot", |s| {
                backup_summary(s, &bid)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            });
            clock.set(datetime!(2026-12-02 12:00:05 UTC));
            wait_for_state(client, Duration::from_secs(20), "next prune slot", |s| {
                dest_summary(s, &maint_dest.id)
                    .last_maintenance_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            });

            rig.daemon.stop();
        },
    );
}
