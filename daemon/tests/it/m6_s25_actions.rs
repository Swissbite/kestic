// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S25 buttons of the notifications on errors and "überfällig" (`AC-M6-25-3`): which buttons a
//! notification carries and what a click on them does in the daemon.

use crate::common;

use common::m3::{
    LocalBackupFixture, M3Rig, StdFakes, backup_summary, dest_summary, latest_variant, settle,
    wait_for_notifications, wait_for_state,
};
use common::{
    CapturedKesticSignal, CapturedNotification, KesticSignalCollector, invoke_notification_action,
    run_isolated_test,
};
use kestic_core::model::{RunStatus, Schedule};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH};
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::try_poll_every;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// 2026-12-01 11:59:30 Europe/Zurich.
const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);

const SIGNAL_WAIT: Duration = Duration::from_secs(10);

/// A program in place of the GUI that writes its arguments as `ARG:<args>` to `log`; the
/// daemon also runs it as `kestic secret get` for the repository password, which it passes on to
/// the real `kestic`.
fn fake_gui(root: &Path) -> (PathBuf, PathBuf) {
    let log = root.join("gui-starts.log");
    let program = root.join("fake-kestic-gui");
    write_executable(
        &program,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = secret ]; then exec \"{}\" \"$@\"; fi\nprintf 'ARG:%s\\n' \"$*\" >> \"{}\"\n",
            common::isolated_kestic_helper(root).display(),
            log.display()
        ),
    );
    (program, log)
}

/// The GUI starts logged so far, after waiting for at least `count` of them.
fn gui_starts(log: &Path, count: usize) -> Vec<String> {
    let read = || -> Vec<String> {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    };
    // Fewer lines within the limit are a result too: the callers check the lines.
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

fn only(capture: &common::NotificationCapture, event: &str) -> CapturedNotification {
    let found = wait_for_notifications(capture, event, 1, SIGNAL_WAIT);
    assert_eq!(
        found.len(),
        1,
        "exactly one `{event}` notification: {found:?}"
    );
    found.into_iter().next().expect("one notification")
}

fn add_manual(rig: &M3Rig, name: &str) -> LocalBackupFixture {
    rig.add_backup(name, |b| {
        b.schedule = Schedule::ManualOnly;
        b.run_conditions.require_ac_power = false;
        b.run_conditions.require_network = false;
    })
}

/// Starts `fx` and waits until its run ended with `status`; returns the run id.
fn run_to(rig: &M3Rig, fx: &LocalBackupFixture, status: RunStatus) -> String {
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("manual start");
    last_run_with(rig, fx, status)
}

fn last_run_with(rig: &M3Rig, fx: &LocalBackupFixture, status: RunStatus) -> String {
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

fn collector(rig: &M3Rig) -> KesticSignalCollector {
    KesticSignalCollector::start(
        &rig.daemon.bus_name,
        KESTIC_OBJECT_PATH,
        KESTIC_INTERFACE_V1,
    )
}

/// Waits for a `ShowRunRequested` and returns all signals; the window signal must come first.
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
/// «Details» opens the run detail (window first) and starts the GUI with `--show-run <id>` if it
/// does not run; (c) the second button is the FR-37 action, which opens the run detail with the
/// action (`--fix`), or «Erneut versuchen», which starts the backup again. A click reported by
/// anyone but the notification server does nothing.
#[test]
fn ac_m6_25_3_failed_backup_and_warning_buttons() {
    run_isolated_test(
        "ac_m6_25_3_failed_backup_and_warning_buttons",
        "KESTIC_M6_25_3_RUN_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 90.0);
            let notif = &fakes.notif;
            let (program, log) = fake_gui(root);
            let rig = M3Rig::start(root, &latest_variant(), "M6S25A", BEFORE_SLOT, |opts| {
                opts.gui_binary = Some(program);
            });
            let signals = collector(&rig);

            let wrong_pw = add_manual(&rig, "WrongPw");
            common::isolated_secret_store()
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
            settle();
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
                "(a)(c) error without FR-37 action: «Details» and «Erneut versuchen»: {failed:?}"
            );
            assert_eq!(
                button_labels(&failed),
                vec!["Details", "Retry"],
                "(c) the second button is «Erneut versuchen»: {failed:?}"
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
/// backup detail (window first) and starts the GUI with `--show-backup <id>`; (c) «Erneut
/// versuchen» starts the backup, here refused on battery, whose notification has no buttons.
#[test]
fn ac_m6_25_3_overdue_buttons() {
    run_isolated_test(
        "ac_m6_25_3_overdue_buttons",
        "KESTIC_M6_25_3_OVERDUE_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 70.0);
            let notif = &fakes.notif;
            let (program, log) = fake_gui(root);
            let rig = M3Rig::start(root, &latest_variant(), "M6S25O", BEFORE_SLOT, |opts| {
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
                "(a)(c) overdue: «Details» and «Erneut versuchen»: {overdue:?}"
            );
            assert_eq!(
                button_labels(&overdue),
                vec!["Details", "Retry"],
                "(c) overdue: the second button is «Erneut versuchen»: {overdue:?}"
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
            // Sunday 2026-12-06 11:59:55 Europe/Zurich, just before the maintenance slot.
            let rig = M3Rig::start(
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
