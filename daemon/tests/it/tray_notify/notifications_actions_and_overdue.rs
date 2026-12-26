// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Notification action buttons (`AC-M6-25-3`), close hint & persistence (`AC-M6-25-1`, `-2`,
//! `-4`), and last-success overdue body (`AC-M6-42-2`).

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, TickClock, daemon_paths, spawn_test_daemon};
use common::fakes::{StdFakes, notifications_for, wait_for_notifications};
use common::fixtures::{LocalBackupFixture, seed_local_destination};
use common::isolation::{
    isolated_kestic_helper, isolated_secret_store, latest_variant, run_isolated_test,
};
use common::po_translator::set_daemon_language;
use common::state_wait::{backup_summary, dest_summary, wait_for_state};
use common::{
    CapturedKesticSignal, CapturedNotification, KesticSignalCollector, NotificationCapture,
    invoke_notification_action,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{Backup, Destination, Run, RunStatus, Schedule, Source, TimeOfDay};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH};
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::try_poll_every;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use time::macros::datetime;
use time::{Duration as TimeDuration, OffsetDateTime};

/// 2026-12-01 11:59:30 Europe/Zurich.
const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);
/// 2026-12-01 14:00 Europe/Zurich.
const OVERDUE_NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);
const SIGNAL_WAIT: Duration = Duration::from_secs(10);
const URGENCY_NORMAL: u8 = 1;
const EXPIRE_DEFAULT: i32 = -1;
const EXPIRE_NEVER: i32 = 0;
const CLOSE_HINT: &str = "CloseHint";

fn fake_gui(root: &Path) -> (PathBuf, PathBuf) {
    let log = root.join("gui-starts.log");
    let program = root.join("fake-kestic-gui");
    write_executable(
        &program,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = secret ]; then exec \"{}\" \"$@\"; fi\nprintf 'ARG:%s\\n' \"$*\" >> \"{}\"\n",
            isolated_kestic_helper(root).display(),
            log.display()
        ),
    );
    (program, log)
}

fn gui_starts(log: &Path, count: usize) -> Vec<String> {
    let read = || -> Vec<String> {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    };
    try_poll_every(Duration::from_secs(5), Duration::from_millis(20), || {
        Some(read()).filter(|lines| lines.len() >= count)
    })
    .unwrap_or_else(read)
}

fn button_keys(n: &CapturedNotification) -> Vec<&str> {
    n.actions.iter().step_by(2).map(String::as_str).collect()
}

fn button_labels(n: &CapturedNotification) -> Vec<&str> {
    n.actions
        .iter()
        .skip(1)
        .step_by(2)
        .map(String::as_str)
        .collect()
}

fn only(capture: &NotificationCapture, event: &str) -> CapturedNotification {
    let found = wait_for_notifications(capture, event, 1, SIGNAL_WAIT);
    assert_eq!(
        found.len(),
        1,
        "exactly one `{event}` notification: {found:?}"
    );
    found.into_iter().next().expect("one notification")
}

fn add_manual(rig: &DaemonRig, name: &str) -> LocalBackupFixture {
    rig.add_backup(name, |b| {
        b.schedule = Schedule::ManualOnly;
        b.run_conditions.require_ac_power = false;
        b.run_conditions.require_network = false;
    })
}

fn run_to(rig: &DaemonRig, fx: &LocalBackupFixture, status: RunStatus) -> String {
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("manual start");
    last_run_with(rig, fx, status)
}

fn last_run_with(rig: &DaemonRig, fx: &LocalBackupFixture, status: RunStatus) -> String {
    let state = wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &fx.backup.id);
            b.active_run.is_none() && b.last_run.as_ref().is_some_and(|r| r.status() == status)
        },
    );
    let run = backup_summary(&state, &fx.backup.id)
        .last_run
        .as_ref()
        .expect("last run");
    run.id().as_str().to_string()
}

fn collector(rig: &DaemonRig) -> KesticSignalCollector {
    KesticSignalCollector::start(
        &rig.daemon.bus_name,
        KESTIC_OBJECT_PATH,
        KESTIC_INTERFACE_V1,
    )
}

fn wait_show_run(
    signals: &KesticSignalCollector,
    run_id: &str,
    fix: bool,
) -> Vec<CapturedKesticSignal> {
    signals.wait_until(SIGNAL_WAIT, |s| {
        s.iter().any(|sig| {
            matches!(sig, CapturedKesticSignal::ShowRunRequested { run_id: id, fix: f }
                if id == run_id && *f == fix)
        })
    })
}

fn window_before(
    signals: &[CapturedKesticSignal],
    is_target: impl Fn(&CapturedKesticSignal) -> bool,
) -> bool {
    let window = signals
        .iter()
        .position(|s| matches!(s, CapturedKesticSignal::ShowWindowRequested));
    let target = signals.iter().position(is_target);
    matches!((window, target), (Some(w), Some(t)) if w < t)
}

/// AC-M6-25-3 (U7, F5): a failed backup and a warning carry (a) at most two buttons; (b)
/// «Details» opens the run detail; (c) the second button is the FR-37 action or «Retry».
#[test]
fn ac_m6_25_3_failed_backup_and_warning_buttons() {
    run_isolated_test(
        "ac_m6_25_3_failed_backup_and_warning_buttons",
        "KESTIC_M6_25_3_RUN_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 90.0);
            let notif = &fakes.notif;
            let (program, log) = fake_gui(root);
            let rig = DaemonRig::start(root, &latest_variant(), "M6S25A", BEFORE_SLOT, |opts| {
                opts.gui_binary = Some(program);
            });
            let signals = collector(&rig);

            let wrong_pw = add_manual(&rig, "WrongPw");
            isolated_secret_store()
                .set_secret(
                    &wrong_pw.dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("wrong password");
            let failed_run = run_to(&rig, &wrong_pw, RunStatus::Error);
            let bus = &rig.daemon.bus_name;
            let failed = only(notif, "BackupFailed");
            assert_eq!(
                button_keys(&failed),
                vec!["details", "fix"],
                "(a)(c) wrong password: «Details» and the FR-37 action: {failed:?}"
            );
            assert_eq!(
                button_labels(&failed),
                vec!["Details", "Update Saved Password…"],
                "(c) the FR-37 action carries its label: {failed:?}"
            );

            invoke_notification_action(&fakes.notif_conn, &failed, "details");
            let seen = wait_show_run(&signals, &failed_run, false);
            assert!(
                window_before(&seen, |s| matches!(
                    s,
                    CapturedKesticSignal::ShowRunRequested { .. }
                )),
                "(b) «Details»: ShowWindowRequested before ShowRunRequested: {seen:?}"
            );
            assert_eq!(
                gui_starts(&log, 1),
                vec![format!("ARG:--bus-name {bus} --show-run {failed_run}")],
                "(b) «Details» starts the GUI on the run detail"
            );

            signals.clear();
            invoke_notification_action(&fakes.notif_conn, &failed, "fix");
            let seen = wait_show_run(&signals, &failed_run, true);
            assert!(
                window_before(&seen, |s| matches!(
                    s,
                    CapturedKesticSignal::ShowRunRequested { .. }
                )),
                "(c) FR-37 action: ShowWindowRequested before ShowRunRequested: {seen:?}"
            );
            assert_eq!(
                gui_starts(&log, 2).get(1).map(String::as_str),
                Some(format!("ARG:--bus-name {bus} --show-run {failed_run} --fix").as_str()),
                "(c) the FR-37 action starts the GUI on the run detail with the action"
            );

            signals.clear();
            let forger = zbus::block_on(zbus::Connection::session()).expect("forger connection");
            zbus::block_on(forger.emit_signal(
                Some(failed.sender.as_str()),
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "ActionInvoked",
                &(failed.id, "details"),
            ))
            .expect("emit forged ActionInvoked");
            rig.clock.wait_ticks(2);
            assert!(
                signals.snapshot().is_empty(),
                "a click not sent by the notification server is ignored: {:?}",
                signals.snapshot()
            );
            assert_eq!(
                gui_starts(&log, 2).len(),
                2,
                "no GUI start for a forged click"
            );

            notif.clear();
            let unknown = add_manual(&rig, "Unknown");
            rig.wrapper
                .fail("backup", 1, "Fatal: unexpected failure for test");
            run_to(&rig, &unknown, RunStatus::Error);
            let failed = only(notif, "BackupFailed");
            assert_eq!(
                button_keys(&failed),
                vec!["details", "retry"],
                "(a)(c) error without FR-37 action: «Details» and «Retry»: {failed:?}"
            );
            assert_eq!(
                button_labels(&failed),
                vec!["Details", "Retry"],
                "(c) the second button is «Retry»: {failed:?}"
            );
            rig.wrapper.clear_fail("backup");
            invoke_notification_action(&fakes.notif_conn, &failed, "retry");
            last_run_with(&rig, &unknown, RunStatus::Ok);

            notif.clear();
            let warn = add_manual(&rig, "Warn");
            let bad = warn.src_dir.join("unreadable.secret");
            fs::write(&bad, b"cannot read me").expect("write bad file");
            fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).expect("chmod 000");
            let warn_run = run_to(&rig, &warn, RunStatus::Warning);
            fs::set_permissions(&bad, fs::Permissions::from_mode(0o644)).expect("chmod back");
            let warning = only(notif, "BackupWarning");
            assert_eq!(
                button_keys(&warning),
                vec!["details", "fix"],
                "(a)(c) warning: «Details» and the FR-37 action: {warning:?}"
            );
            assert_eq!(
                button_labels(&warning),
                vec!["Details", "Add to Exclude Rules…"],
                "(c) warning: the FR-37 action carries its label: {warning:?}"
            );
            signals.clear();
            invoke_notification_action(&fakes.notif_conn, &warning, "fix");
            wait_show_run(&signals, &warn_run, true);

            rig.daemon.stop();
        },
    );
}

/// AC-M6-25-3 (U7, F5): an overdue backup carries (a) two buttons; (b) «Details» opens the
/// backup detail; (c) «Retry» starts the backup.
#[test]
fn ac_m6_25_3_overdue_buttons() {
    run_isolated_test(
        "ac_m6_25_3_overdue_buttons",
        "KESTIC_M6_25_3_OVERDUE_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 70.0);
            let notif = &fakes.notif;
            let (program, log) = fake_gui(root);
            let rig = DaemonRig::start(root, &latest_variant(), "M6S25O", BEFORE_SLOT, |opts| {
                opts.gui_binary = Some(program);
                opts.enable_scheduler = true;
            });
            let signals = collector(&rig);

            let late = rig.add_backup("LateBk", |_| {});
            let late_id = late.backup.id.as_str().to_string();
            rig.clock.set(datetime!(2026-12-01 11:00:05 UTC));
            wait_for_state(&rig.daemon.client, SIGNAL_WAIT, "late pending", |s| {
                backup_summary(s, &late.backup.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("on_battery")
            });
            rig.clock.set(datetime!(2026-12-02 11:00:05 UTC));
            let overdue = only(notif, "BackupOverdue");
            assert_eq!(
                button_keys(&overdue),
                vec!["details", "retry"],
                "(a)(c) overdue: «Details» and «Retry»: {overdue:?}"
            );
            assert_eq!(
                button_labels(&overdue),
                vec!["Details", "Retry"],
                "(c) overdue: the second button is «Retry»: {overdue:?}"
            );

            invoke_notification_action(&fakes.notif_conn, &overdue, "details");
            let seen = signals.wait_until(SIGNAL_WAIT, |s| {
                s.iter().any(|sig| {
                    matches!(sig, CapturedKesticSignal::ShowBackupRequested(id) if *id == late_id)
                })
            });
            assert!(
                window_before(&seen, |s| matches!(
                    s,
                    CapturedKesticSignal::ShowBackupRequested(_)
                )),
                "(b) «Details»: ShowWindowRequested before ShowBackupRequested: {seen:?}"
            );
            assert_eq!(
                gui_starts(&log, 1),
                vec![format!(
                    "ARG:--bus-name {} --show-backup {late_id}",
                    rig.daemon.bus_name
                )],
                "(b) «Details» starts the GUI on the backup detail"
            );

            invoke_notification_action(&fakes.notif_conn, &overdue, "retry");
            signals.wait_until(SIGNAL_WAIT, |s| {
                s.iter().any(|sig| {
                    matches!(sig, CapturedKesticSignal::ManualRunBlocked { backup_id, .. }
                        if *backup_id == late_id)
                })
            });
            let blocked = only(notif, "ManualRunBlocked");
            assert!(
                blocked.actions.is_empty(),
                "a refused manual start has no buttons: {blocked:?}"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-25-3 (U7, F5): a failed maintenance carries (a) only «Details», which (b) opens the
/// maintenance run's detail.
#[test]
fn ac_m6_25_3_failed_maintenance_has_details_only() {
    run_isolated_test(
        "ac_m6_25_3_failed_maintenance_has_details_only",
        "KESTIC_M6_25_3_MAINT_INNER",
        |root| {
            let fakes = StdFakes::start();
            let (program, log) = fake_gui(root);
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M6S25M",
                datetime!(2026-12-06 10:59:55 UTC),
                |opts| opts.gui_binary = Some(program),
            );
            let signals = collector(&rig);
            let fx = rig.add_backup("ManualBk", |b| b.schedule = Schedule::ManualOnly);
            run_to(&rig, &fx, RunStatus::Ok);
            rig.wrapper.fail(
                "prune",
                11,
                r#"{"message_type":"exit_error","code":11,"message":"Fatal: repository locked for test"}"#,
            );
            rig.clock.set(datetime!(2026-12-06 11:00:05 UTC));
            let state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "maintenance failed",
                |s| {
                    dest_summary(s, &fx.dest.id)
                        .last_maintenance_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                },
            );
            let maint_run = dest_summary(&state, &fx.dest.id)
                .last_maintenance_run
                .as_ref()
                .expect("maintenance run")
                .id()
                .as_str()
                .to_string();
            let failed = only(&fakes.notif, "MaintenanceFailed");
            assert_eq!(
                button_keys(&failed),
                vec!["details"],
                "(a) failed maintenance: only «Details»: {failed:?}"
            );

            invoke_notification_action(&fakes.notif_conn, &failed, "details");
            wait_show_run(&signals, &maint_run, false);
            assert_eq!(
                gui_starts(&log, 1),
                vec![format!(
                    "ARG:--bus-name {} --show-run {maint_run}",
                    rig.daemon.bus_name
                )],
                "(b) «Details» starts the GUI on the maintenance run's detail"
            );

            rig.daemon.stop();
        },
    );
}

fn assert_persistent(n: &CapturedNotification, what: &str) {
    assert_eq!(
        n.urgency,
        Some(URGENCY_NORMAL),
        "(a) {what}: urgency Normal: {n:?}"
    );
    assert_eq!(n.resident, Some(true), "(b) {what}: hint resident: {n:?}");
    assert_eq!(
        n.expire_timeout, EXPIRE_NEVER,
        "(b) {what}: does not expire after a time: {n:?}"
    );
}

fn assert_transient(n: &CapturedNotification, what: &str) {
    assert_eq!(
        n.urgency,
        Some(URGENCY_NORMAL),
        "{what}: urgency Normal: {n:?}"
    );
    assert_ne!(n.resident, Some(true), "(c) {what}: not resident: {n:?}");
    assert_eq!(
        n.expire_timeout, EXPIRE_DEFAULT,
        "(c) {what}: expires like any notification: {n:?}"
    );
}

/// AC-M6-25-2 (U7, F3): a run that ends with an error and an overdue backup notify (a) with
/// urgency `Normal` and (b) persistently; (c) a warning and a refused manual start do not stay.
#[test]
fn ac_m6_25_2_errors_and_overdue_are_persistent_other_notifications_are_not() {
    run_isolated_test(
        "ac_m6_25_2_errors_and_overdue_are_persistent_other_notifications_are_not",
        "KESTIC_M6_25_2_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 70.0);
            let notif = &fakes.notif;
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "M6S25P", BEFORE_SLOT, |opts| {
                opts.enable_scheduler = true;
            });

            let err_fx = add_manual(&rig, "ErrBk");
            isolated_secret_store()
                .set_secret(
                    &err_fx.dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("wrong password");
            run_to(&rig, &err_fx, RunStatus::Error);
            assert_persistent(&only(notif, "BackupFailed"), "failed backup");

            let late_id = rig.add_backup("LateBk", |_| {}).backup.id;
            rig.clock.set(datetime!(2026-12-01 11:00:05 UTC));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "late pending",
                |s| {
                    backup_summary(s, &late_id)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("on_battery")
                },
            );
            rig.clock.set(datetime!(2026-12-02 11:00:05 UTC));
            assert_persistent(&only(notif, "BackupOverdue"), "overdue backup");

            let warn_fx = add_manual(&rig, "WarnBk");
            let bad = warn_fx.src_dir.join("unreadable.secret");
            fs::write(&bad, b"cannot read me").expect("write bad file");
            fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).expect("chmod 000");
            run_to(&rig, &warn_fx, RunStatus::Warning);
            assert_transient(&only(notif, "BackupWarning"), "warning");
            fs::set_permissions(&bad, fs::Permissions::from_mode(0o644)).expect("chmod back");

            let gone_fx = add_manual(&rig, "GoneBk");
            fs::remove_dir_all(&gone_fx.src_dir).expect("remove source");
            rig.daemon
                .client
                .start_backup(&gone_fx.backup_id_str)
                .expect_err("a missing source refuses the start");
            assert_transient(&only(notif, "ManualRunBlocked"), "refused manual start");

            rig.daemon.stop();
        },
    );
}

/// AC-M6-25-4 (U17): with the window active, a refused manual start (a) still sends the
/// `ManualRunBlocked` notification.
#[test]
fn ac_m6_25_4_a_manual_run_blocked_notifies_while_the_window_is_active() {
    run_isolated_test(
        "ac_m6_25_4_a_manual_run_blocked_notifies_while_the_window_is_active",
        "KESTIC_M6_25_4_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 55.0);
            let notif = &fakes.notif;
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "M6S25B", BEFORE_SLOT, |_| {});
            let gone = add_manual(&rig, "Photos");
            fs::remove_dir_all(&gone.src_dir).expect("remove source");
            let on_battery = rig.add_backup("Music", |b| {
                b.schedule = Schedule::ManualOnly;
                b.run_conditions.require_ac_power = true;
            });
            rig.daemon
                .client
                .window_active(true, "backup")
                .expect("WindowActive(true)");

            for (fx, case) in [
                (&gone, "missing source"),
                (&on_battery, "unmet run condition"),
            ] {
                notif.clear();
                rig.daemon
                    .client
                    .start_backup(&fx.backup_id_str)
                    .expect_err("the start is refused");
                let sent =
                    wait_for_notifications(notif, "ManualRunBlocked", 1, Duration::from_secs(5));
                rig.clock.wait_ticks(2);
                assert_eq!(
                    notifications_for(notif, "ManualRunBlocked").len(),
                    1,
                    "(a) {case}: exactly one notification with the window active: {sent:?}"
                );
            }
            rig.daemon.stop();
        },
    );
}

fn function_body<'a>(source: &'a str, name: &str) -> &'a str {
    let start = source
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("function {name} not found"));
    let rest = &source[start..];
    let end = rest.find("\n}\n").expect("end of function");
    &rest[..end]
}

/// AC-M6-25-4 (U17): (b) the path that sends the `ManualRunBlocked` notification does not ask
/// whether the window is active.
#[test]
fn ac_m6_25_4_b_manual_run_blocked_send_path_does_not_read_window_active() {
    let source = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/service/backup/runner.rs"
    ))
    .expect("read backup/runner.rs");
    let body = function_body(&source, "notify_manual_run_blocked");
    assert!(
        body.contains("KesticEvent::ManualRunBlocked"),
        "the search looks at the send path: {body}"
    );
    assert!(
        !body.contains("window_active"),
        "(b) no WindowActive check in the send path: {body}"
    );
}

/// AC-M6-25-1 (U9, NFR-11): `WindowClosed` (a) sends exactly one notification «Kestic keeps
/// backing up in the background.» without actions; (b) a later close sends none, also after
/// restart.
#[test]
fn ac_m6_25_1_a_b_close_hint_once_also_after_a_restart() {
    run_isolated_test(
        "ac_m6_25_1_a_b_close_hint_once_also_after_a_restart",
        "KESTIC_M6_25_1_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 90.0);
            let notif = &fakes.notif;
            let variant = latest_variant();
            let sub = variant.sub("M6S25C");
            let bus = variant.bus_name("M6S25C");
            let start = || {
                let clock = Arc::new(TickClock::new(BEFORE_SLOT));
                let mut opts =
                    TestDaemonOpts::new(&sub, &bus, &variant.bin, Arc::clone(&clock) as _);
                opts.scheduler_tick_counter = Some(clock.tick_counter());
                (spawn_test_daemon(root, opts), clock)
            };
            let (daemon, clock) = start();
            let first = daemon.client.clone();
            let second = daemon.client.clone();
            let at_once = [
                thread::spawn(move || first.window_closed()),
                thread::spawn(move || second.window_closed()),
            ];
            for call in at_once {
                call.join().expect("caller").expect("WindowClosed");
            }
            let hint = only(notif, CLOSE_HINT);
            assert_eq!(
                hint.summary, "Kestic keeps backing up in the background.",
                "(a) the hint's text: {hint:?}"
            );
            assert!(hint.actions.is_empty(), "(a) no actions: {hint:?}");
            clock.wait_ticks(2);
            assert_eq!(
                notifications_for(notif, CLOSE_HINT).len(),
                1,
                "(a) two windows closing at once get one hint"
            );

            daemon.client.window_closed().expect("second WindowClosed");
            clock.wait_ticks(2);
            assert_eq!(
                notifications_for(notif, CLOSE_HINT).len(),
                1,
                "(b) no hint on the second close"
            );
            daemon.stop();

            let (daemon, clock) = start();
            daemon
                .client
                .window_closed()
                .expect("WindowClosed after a restart");
            clock.wait_ticks(2);
            assert_eq!(
                notifications_for(notif, CLOSE_HINT).len(),
                1,
                "(b) no hint after a restart"
            );
            daemon.stop();
        },
    );
}

fn days_ago(days: i64) -> OffsetDateTime {
    OVERDUE_NOW - TimeDuration::days(days)
}

fn finished_run(
    started: OffsetDateTime,
    status: RunStatus,
    make: impl FnOnce(&FakeClock) -> Run,
) -> Run {
    let clock = FakeClock::new(started);
    let mut run = make(&clock);
    clock.advance(Duration::from_secs(60));
    match status {
        RunStatus::Ok => run.finish_ok(&clock, Some(0)).expect("ok"),
        RunStatus::Warning => run.finish_warning(&clock, Some(3), None).expect("warning"),
        RunStatus::Error => run.finish_error(&clock, Some(1), None).expect("error"),
        RunStatus::Cancelled => run.finish_cancelled(&clock, None).expect("cancelled"),
        RunStatus::Interrupted => run
            .finish_interrupted(&clock, None, None)
            .expect("interrupted"),
        RunStatus::Pending => run
            .defer_to_pending(&clock, kestic_core::model::PendingReason::Queued, None)
            .expect("pending"),
        RunStatus::Running => {}
    }
    run
}

fn backup_run(backup: &Backup, started: OffsetDateTime, status: RunStatus) -> Run {
    finished_run(started, status, |c| {
        Run::new_backup(c, backup).expect("backup run")
    })
}

struct SeededOverdue {
    docs: Backup,
    photos: Backup,
}

fn seed_overdue(root: &Path, sub: &str) -> SeededOverdue {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let (dest, _password) =
        seed_local_destination(root, &latest_variant().bin, "Seeded", &repo_dir);
    let daily = |name: &str, dest: &Destination| {
        let mut backup = Backup::new(name, Source::folder(&src_dir), dest.id.clone()).expect("bk");
        backup.schedule = Schedule::Daily {
            time: TimeOfDay::NOON,
        };
        backup
    };
    let docs = daily("Docs", &dest);
    let photos = daily("Photos", &dest);
    let other = daily("Other", &dest);
    let mut cfg = AppConfig::default();
    cfg.destinations.push(dest);
    cfg.backups
        .extend([docs.clone(), photos.clone(), other.clone()]);
    save_config(&cfg_path, &cfg).expect("save config");

    let warning_start = days_ago(3) - TimeDuration::minutes(1);
    let runs = vec![
        backup_run(&docs, days_ago(6), RunStatus::Ok),
        backup_run(&docs, warning_start, RunStatus::Warning),
        backup_run(&docs, days_ago(2), RunStatus::Error),
        backup_run(
            &docs,
            days_ago(2) + TimeDuration::hours(1),
            RunStatus::Cancelled,
        ),
        backup_run(
            &docs,
            days_ago(2) + TimeDuration::hours(2),
            RunStatus::Interrupted,
        ),
        finished_run(days_ago(1), RunStatus::Ok, |c| {
            Run::new_restore(c, docs.destination_id.clone(), Some(docs.id.clone()))
                .expect("restore run")
        }),
        finished_run(days_ago(1) + TimeDuration::hours(1), RunStatus::Ok, |c| {
            Run::new_maintenance(c, docs.destination_id.clone()).expect("maintenance run")
        }),
        backup_run(&other, days_ago(1) + TimeDuration::hours(2), RunStatus::Ok),
        backup_run(&photos, days_ago(2), RunStatus::Error),
    ];
    let mut history = RunHistory::open(&state_dir).expect("open history");
    for run in &runs {
        history.upsert_run(run, &[]).expect("seed run");
    }
    for backup in [&docs, &photos] {
        let mut state = history
            .get_backup_runtime_state(&backup.id)
            .expect("runtime state");
        state.baseline_at = Some(days_ago(6));
        history
            .upsert_backup_runtime_state(&backup.id, &state)
            .expect("seed baseline");
    }
    SeededOverdue { docs, photos }
}

fn overdue_bodies(root: &Path, lang: &str) -> (String, String) {
    set_daemon_language(lang);
    let fakes = StdFakes::start_with_power(true, 40.0);
    let variant = latest_variant();
    let sub = variant.sub(&format!("M6S42N{lang}"));
    let seeded = seed_overdue(root, &sub);
    let clock = Arc::new(TickClock::new(OVERDUE_NOW));
    let bus = variant.bus_name(&format!("M6S42N{lang}"));
    let mut opts = TestDaemonOpts::new(&sub, &bus, &variant.bin, Arc::clone(&clock) as _);
    opts.scheduler_tick_counter = Some(clock.tick_counter());
    let daemon = spawn_test_daemon(root, opts);
    wait_for_notifications(&fakes.notif, "BackupOverdue", 2, Duration::from_secs(10));
    clock.set(OVERDUE_NOW + TimeDuration::hours(2));
    clock.wait_ticks(2);
    let notices = notifications_for(&fakes.notif, "BackupOverdue");
    assert_eq!(
        notices.len(),
        2,
        "{lang}: one overdue notification per backup, none again on a later tick: {notices:?}"
    );
    let body_of = |name: &str| {
        notices
            .iter()
            .find(|n| n.summary.starts_with(name))
            .unwrap_or_else(|| panic!("{lang}: overdue notification of {name}: {notices:?}"))
            .body
            .clone()
    };
    let bodies = (body_of(&seeded.docs.name), body_of(&seeded.photos.name));
    daemon.stop();
    bodies
}

/// AC-M6-42-2: the overdue notification names the last success (a), or that there never was
/// one (b), after the missed scheduled backups; in English and German.
#[test]
fn ac_m6_42_2_overdue_notification_names_last_success() {
    run_isolated_test(
        "ac_m6_42_2_overdue_notification_names_last_success",
        "KESTIC_M6_42_2_INNER",
        |root| {
            let (docs, photos) = overdue_bodies(root, "en");
            assert_eq!(
                docs, "3 scheduled backups missed\nLast successful: 3 days ago",
                "(a) en"
            );
            assert_eq!(
                photos, "6 scheduled backups missed\nNever backed up successfully",
                "(b) en"
            );
            let (docs, photos) = overdue_bodies(root, "de");
            assert_eq!(
                docs, "3 geplante Backups verpasst\nZuletzt erfolgreich: vor 3 Tagen",
                "(a) de"
            );
            assert_eq!(
                photos, "6 geplante Backups verpasst\nNoch nie erfolgreich gesichert",
                "(b) de"
            );
        },
    );
}
