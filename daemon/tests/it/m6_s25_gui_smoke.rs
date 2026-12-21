// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S25 offscreen GUI smoke test against an in-process daemon on an isolated session bus: the
//! window tells the daemon when it really closes, not when Kestic quits, which shows the hint
//! that backups go on once (`AC-M6-25-1`); «Details» of an error notification opens the run
//! detail with the focus on the recovery action or the run status (`AC-M6-25-5`).

use crate::common;

use common::m3::{
    LocalBackupFixture, M3Rig, StdFakes, backup_summary, dest_summary, hold_repo_lock,
    latest_variant, notifications_for, restic_repo_cmd, settle, wait_for_notifications,
    wait_for_state,
};
use common::{CapturedNotification, invoke_notification_action, run_isolated_test};
use kestic_core::model::{RunStatus, Schedule};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, RestoreRequest, RestoreTarget,
};
use kestic_daemon::service::DaemonOutcome;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::wait::{try_poll_every, wait_until_within};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use time::macros::datetime;
use zbus::export::ordered_stream::OrderedStreamExt;

/// The explanation in «Configure Kestic», per language.
const EXPLANATION_EN: &str = "Closing the window does not quit Kestic; backups keep running. To quit, use the Kestic icon in the system tray.";
const EXPLANATION_DE: &str = "Wenn Sie das Fenster schließen, läuft Kestic weiter, auch die Backups. Zum Beenden verwenden Sie das Kestic-Symbol im Systemabschnitt.";

/// Counts the `WindowClosed` calls on the session bus with a monitor connection.
fn count_window_closed() -> Arc<Mutex<usize>> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let seen = Arc::new(Mutex::new(0));
    let ready = Arc::new(Mutex::new(false));
    let conn = zbus::block_on(zbus::connection::Builder::address(address.as_str()).build())
        .expect("connect to the bus");
    {
        let seen = Arc::clone(&seen);
        let ready = Arc::clone(&ready);
        thread::spawn(move || {
            zbus::block_on(async move {
                let rule = format!(
                    "type='method_call',interface='{KESTIC_INTERFACE_V1}',member='WindowClosed'"
                );
                conn.call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus.Monitoring"),
                    "BecomeMonitor",
                    &(vec![rule.as_str()], 0u32),
                )
                .await
                .expect("BecomeMonitor");
                *ready.lock().expect("ready flag") = true;
                let mut stream = zbus::MessageStream::from(&conn);
                while let Some(Ok(msg)) = stream.next().await {
                    if msg.header().member().is_some_and(|m| m == "WindowClosed") {
                        *seen.lock().expect("count") += 1;
                    }
                }
            });
        });
    }
    wait_until_within(Duration::from_secs(5), "monitor connection ready", || {
        *ready.lock().expect("ready flag")
    });
    seen
}

/// Runs the scene `m6-close-hint` in `lang`, closing the window as `how` says.
fn close_window(root: &Path, how: &str, lang: &str) {
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let explanation = if lang == "de" {
        EXPLANATION_DE
    } else {
        EXPLANATION_EN
    };
    SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &IsolatedEnv::adopt(root),
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        "m6-close-hint",
        "wide",
        lang,
        &format!("target/smoke-artifacts/m6-close-hint-{how}-wide-{lang}.png"),
        &[],
        &[
            ("KESTIC_SMOKE_CLOSE_HOW", how),
            ("KESTIC_SMOKE_EXPLANATION", explanation),
        ],
    );
}

/// Waits until `count` reached `expected` and checks it stays there.
fn assert_closed_calls(count: &Mutex<usize>, expected: usize, what: &str) {
    wait_until_within(Duration::from_secs(5), what, || {
        *count.lock().expect("count") >= expected
    });
    settle();
    assert_eq!(*count.lock().expect("count"), expected, "{what}");
}

/// AC-M6-25-1 (U9, NFR-11): (a) the window calls `WindowClosed` once each time it really closes,
/// by its × and by Ctrl+W and Ctrl+Q, and not when the question about unsaved changes keeps it
/// open nor when «Quit Kestic» quits Kestic; the daemon shows exactly one hint; (b) later closes show none; (c) «Configure Kestic»
/// still explains that closing the window does not quit Kestic, in German and English.
#[test]
fn ac_m6_25_1_every_real_close_reports_it_the_guard_does_not() {
    run_isolated_test(
        "ac_m6_25_1_every_real_close_reports_it_the_guard_does_not",
        "KESTIC_M6_25_1_GUI_INNER",
        |root| {
            let fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            rig.add_backup("Home", |_| {});
            let closed = count_window_closed();

            close_window(root, "guard", "en");
            assert_closed_calls(
                &closed,
                0,
                "(a) a close the guard keeps open reports nothing",
            );
            assert!(
                notifications_for(&fakes.notif, "CloseHint").is_empty(),
                "(a) no hint while the window stays open"
            );

            close_window(root, "cross", "en");
            assert_closed_calls(&closed, 1, "(a) closing by the × reports it once");
            wait_until_within(Duration::from_secs(5), "(a) the hint", || {
                !notifications_for(&fakes.notif, "CloseHint").is_empty()
            });

            for (how, lang, expected) in [("w", "en", 2), ("q", "en", 3), ("cross", "de", 4)] {
                close_window(root, how, lang);
                assert_closed_calls(
                    &closed,
                    expected,
                    &format!("(a) closing by '{how}' reports it once"),
                );
            }
            assert_eq!(
                notifications_for(&fakes.notif, "CloseHint").len(),
                1,
                "(a)(b) exactly one hint over all closes"
            );

            close_window(root, "tray-quit", "en");
            assert_eq!(
                rig.daemon.wait_stopped(Duration::from_secs(10)),
                Ok(DaemonOutcome::RanAndStopped),
                "(a) «Quit Kestic» quits the daemon"
            );
            assert_closed_calls(&closed, 4, "(a) «Quit Kestic» reports no window close");
        },
    );
}

/// Waits for the first `RegisterGui` call on the session bus: the GUI then receives signals.
fn watch_gui_registration() -> mpsc::Receiver<()> {
    let (tx_ready, rx_ready) = mpsc::channel::<()>();
    let (tx_registered, rx_registered) = mpsc::channel::<()>();
    thread::spawn(move || {
        zbus::block_on(async move {
            let conn = zbus::Connection::session()
                .await
                .expect("monitor session conn");
            let mut stream = zbus::MessageStream::from(&conn);
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::MethodCall)
                .interface(KESTIC_INTERFACE_V1)
                .member("RegisterGui")
                .build()
                .expect("match rule for RegisterGui");
            zbus::fdo::MonitoringProxy::new(&conn)
                .await
                .expect("monitoring proxy")
                .become_monitor(&[rule], 0)
                .await
                .expect("BecomeMonitor");
            tx_ready.send(()).expect("monitor ready");
            while let Some(msg) = stream.next().await {
                if msg.is_ok_and(|m| m.header().member().is_some_and(|n| n == "RegisterGui")) {
                    tx_registered.send(()).expect("report RegisterGui");
                    return;
                }
            }
        });
    });
    rx_ready
        .recv_timeout(Duration::from_secs(5))
        .expect("monitor connection ready");
    rx_registered
}

/// A backup without a schedule or run conditions.
fn add_manual(rig: &M3Rig, name: &str) -> LocalBackupFixture {
    rig.add_backup(name, |b| {
        b.schedule = Schedule::ManualOnly;
        b.run_conditions.require_ac_power = false;
        b.run_conditions.require_network = false;
    })
}

/// Starts `fx` and waits until its run failed; returns the run id.
fn failed_run(rig: &M3Rig, fx: &LocalBackupFixture) -> String {
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("manual start");
    let state = wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "failed run",
        |s| {
            let b = backup_summary(s, &fx.backup.id);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Error)
        },
    );
    backup_summary(&state, &fx.backup.id)
        .last_run
        .as_ref()
        .expect("last run")
        .id()
        .as_str()
        .to_string()
}

/// A backup whose saved password does not open its repository, and its failed run.
fn wrong_password_run(rig: &M3Rig) -> String {
    let wrong_pw = add_manual(rig, "WrongPw");
    common::isolated_secret_store()
        .set_secret(
            &wrong_pw.dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(strong_password()),
        )
        .expect("wrong password");
    failed_run(rig, &wrong_pw)
}

/// Runs the scene `m6-notify-details` for `run_id`, expecting the focus on `expect`.
fn notify_details(root: &Path, case: &str, args: &[&str], env: &[(&str, &str)]) {
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &IsolatedEnv::adopt(root),
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        "m6-notify-details",
        "wide",
        "en",
        &format!("target/smoke-artifacts/m6-notify-details-{case}-wide-en.png"),
        args,
        env,
    );
}

/// Runs the scene `m6-notify-details` in a GUI that already runs: once it registered and shows
/// the overview, the notification server reports a click on the button `key` of `notification`.
fn click_when_ready(
    root: &Path,
    fakes: &StdFakes,
    (notification, key): (&CapturedNotification, &str),
    case: &str,
    env: &[(&str, &str)],
) {
    let marker = root.join(format!("notify-details-{case}-marker"));
    let registered = watch_gui_registration();
    let (conn, waiting_for) = (&fakes.notif_conn, &marker);
    let marker_text = marker.to_string_lossy();
    let mut env = env.to_vec();
    env.push(("KESTIC_SMOKE_NOTIFY_MARKER", &marker_text));
    thread::scope(|scope| {
        let click = scope.spawn(move || {
            registered
                .recv_timeout(Duration::from_secs(60))
                .expect("the GUI registers");
            try_poll_every(Duration::from_secs(60), Duration::from_millis(50), || {
                waiting_for.exists().then_some(())
            })
            .expect("the GUI shows the overview");
            invoke_notification_action(conn, notification, key);
        });
        notify_details(root, case, &[], &env);
        click.join().expect("click thread");
    });
}

/// AC-M6-25-5 (U7, NFR-09): the run detail opened by «Details» of an error notification puts
/// the focus (a) on the recovery action of the run, here «Update Saved Password…», in a GUI the
/// daemon starts with `--show-run` and in a GUI that already runs and shows the detail of
/// another run, or on the run status when the run has no recovery action.
#[test]
fn ac_m6_25_5_details_focuses_the_recovery_action_or_the_status() {
    run_isolated_test(
        "ac_m6_25_5_details_focuses_the_recovery_action_or_the_status",
        "KESTIC_M6_25_5_GUI_INNER",
        |root| {
            let fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );

            let fix_run = wrong_password_run(&rig);
            let fix_notification =
                wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));
            let fix_notification = fix_notification
                .first()
                .expect("the error notification")
                .clone();
            notify_details(
                root,
                "fix",
                &["--show-run", &fix_run],
                &[
                    ("KESTIC_SMOKE_EXPECT_FOCUS", "fix"),
                    ("KESTIC_SMOKE_RUN_ID", &fix_run),
                ],
            );

            fakes.notif.clear();
            let unknown = add_manual(&rig, "Unknown");
            rig.wrapper
                .fail("backup", 1, "Fatal: unexpected failure for test");
            let status_run = failed_run(&rig, &unknown);
            let failed =
                wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));
            let failed = failed.first().expect("the error notification");
            click_when_ready(
                root,
                &fakes,
                (failed, "details"),
                "status",
                &[
                    ("KESTIC_SMOKE_EXPECT_FOCUS", "status"),
                    ("KESTIC_SMOKE_RUN_ID", &status_run),
                ],
            );
            click_when_ready(
                root,
                &fakes,
                (&fix_notification, "details"),
                "fix-running",
                &[
                    ("KESTIC_SMOKE_EXPECT_FOCUS", "fix"),
                    ("KESTIC_SMOKE_RUN_ID", &fix_run),
                    ("KESTIC_SMOKE_OPEN_FIRST", &status_run),
                ],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-25-3 (b) in the GUI: «Details» of the notification that a backup is overdue opens its
/// backup detail, in a GUI the daemon starts with `--show-backup` and in a GUI that already runs
/// and receives `ShowBackupRequested`.
#[test]
fn ac_m6_25_3_details_opens_the_backup_detail() {
    run_isolated_test(
        "ac_m6_25_3_details_opens_the_backup_detail",
        "KESTIC_M6_25_3_GUI_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 70.0);
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:59:30 UTC),
                |o| o.enable_scheduler = true,
            );
            let late = rig.add_backup("LateBk", |_| {});
            let late_id = late.backup.id.as_str().to_string();
            rig.clock.set(datetime!(2026-12-01 11:00:05 UTC));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "on battery",
                |s| {
                    backup_summary(s, &late.backup.id)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("on_battery")
                },
            );
            rig.clock.set(datetime!(2026-12-02 11:00:05 UTC));
            let overdue =
                wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(10));
            let overdue = overdue.first().expect("the overdue notification");

            notify_details(
                root,
                "backup-start",
                &["--show-backup", &late_id],
                &[("KESTIC_SMOKE_BACKUP_ID", &late_id)],
            );
            click_when_ready(
                root,
                &fakes,
                (overdue, "details"),
                "backup-running",
                &[("KESTIC_SMOKE_BACKUP_ID", &late_id)],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-25-3 (c) in the GUI: the FR-37 button of the notification about a wrong saved password
/// opens the dialog to update it, in a GUI the daemon starts with `--show-run <id> --fix` and in a
/// GUI that already runs and receives `ShowRunRequested` with `fix`.
#[test]
fn ac_m6_25_3_fix_opens_the_dialog_of_the_recovery_action() {
    run_isolated_test(
        "ac_m6_25_3_fix_opens_the_dialog_of_the_recovery_action",
        "KESTIC_M6_25_3_FIX_GUI_INNER",
        |root| {
            let fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let run_id = wrong_password_run(&rig);
            let failed =
                wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));
            let failed = failed.first().expect("the error notification");
            let env = [
                ("KESTIC_SMOKE_EXPECT_FOCUS", "dialog"),
                ("KESTIC_SMOKE_RUN_ID", run_id.as_str()),
            ];
            notify_details(root, "fix-start", &["--show-run", &run_id, "--fix"], &env);
            click_when_ready(root, &fakes, (failed, "fix"), "fix-click", &env);
            rig.daemon.stop();
        },
    );
}

/// Issue #735: failed Maintenance runs expose `selected_run_destination_id` and
/// `selected_run_destination_name` so `RunDetailPage` recovery actions (`unlock_repository` and
/// `update_stored_password`) and `--show-run <id> --fix` route to the run's destination instead of
/// falling through to the Log tab.
#[test]
fn issue_735_maintenance_fix_opens_recovery_target() {
    run_isolated_test(
        "issue_735_maintenance_fix_opens_recovery_target",
        "KESTIC_ISSUE_735_MAINT_FIX_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            // Sunday 2026-12-06 11:59:55 Europe/Zurich, just before the maintenance slot.
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-06 10:59:55 UTC),
                |o| o.enable_scheduler = true,
            );
            let fx = add_manual(&rig, "MaintBk");
            rig.daemon
                .client
                .start_backup(fx.backup.id.as_str())
                .expect("start backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "backup ok",
                |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            // 1. Locked repository during maintenance (`unlock_repository`) -> DestinationDetailPage.
            let mut lock_cmd = restic_repo_cmd(
                &rig.variant.bin,
                &fx.repo_dir,
                &fx.password,
                &root.join("restic-cache"),
            );
            lock_cmd.args(["check", "--read-data"]);
            let mut killed = hold_repo_lock(lock_cmd, &fx.repo_dir);
            killed.kill().expect("kill restic check");
            let _ = killed.wait();
            rig.clock.set(datetime!(2026-12-06 11:00:05 UTC));
            let state_lock = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "maintenance lock error",
                |s| {
                    dest_summary(s, &fx.dest.id)
                        .last_maintenance_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                        && dest_summary(s, &fx.dest.id).stale_lock_count >= 1
                },
            );
            let maint_lock_run = dest_summary(&state_lock, &fx.dest.id)
                .last_maintenance_run
                .as_ref()
                .expect("maintenance lock run")
                .id()
                .as_str()
                .to_string();
            let dest_id = fx.dest.id.as_str().to_string();
            let dest_name = fx.dest.name.clone();
            notify_details(
                root,
                "maint-unlock-fix",
                &["--show-run", &maint_lock_run, "--fix"],
                &[
                    ("KESTIC_SMOKE_EXPECT_FOCUS", "destination"),
                    ("KESTIC_SMOKE_RUN_ID", &maint_lock_run),
                    ("KESTIC_SMOKE_DEST_ID", &dest_id),
                    ("KESTIC_SMOKE_EXPECT_STALE_LOCK", "1"),
                ],
            );

            // 2. Wrong stored password during maintenance (`update_stored_password`) -> UpdatePasswordDialog.
            common::isolated_secret_store()
                .set_secret(
                    &fx.dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("wrong password");
            rig.clock.set(datetime!(2026-12-13 11:00:05 UTC));
            let state_pw = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "maintenance wrong password error",
                |s| {
                    dest_summary(s, &fx.dest.id)
                        .last_maintenance_run
                        .as_ref()
                        .is_some_and(|r| {
                            r.status() == RunStatus::Error && r.id().as_str() != maint_lock_run
                        })
                },
            );
            let maint_pw_run = dest_summary(&state_pw, &fx.dest.id)
                .last_maintenance_run
                .as_ref()
                .expect("maintenance pw run")
                .id()
                .as_str()
                .to_string();
            notify_details(
                root,
                "maint-pw-fix",
                &["--show-run", &maint_pw_run, "--fix"],
                &[
                    ("KESTIC_SMOKE_EXPECT_FOCUS", "dialog"),
                    ("KESTIC_SMOKE_RUN_ID", &maint_pw_run),
                    ("KESTIC_SMOKE_DEST_ID", &dest_id),
                    ("KESTIC_SMOKE_DEST_NAME", &dest_name),
                ],
            );

            rig.daemon.stop();
        },
    );
}

/// Issue #735: failed unassigned Restore runs (`RunKind::Restore { backup_id: None }`) expose
/// `error_action` and `selected_run_destination_id` so `--show-run <id> --fix` routes to
/// `DestinationDetailPage` instead of falling through to the Log tab.
#[test]
fn issue_735_unassigned_restore_fix_opens_recovery_target() {
    run_isolated_test(
        "issue_735_unassigned_restore_fix_opens_recovery_target",
        "KESTIC_ISSUE_735_RESTORE_FIX_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-06 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let fx = add_manual(&rig, "RestoreBk");
            rig.daemon
                .client
                .start_backup(fx.backup.id.as_str())
                .expect("start backup");
            let state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "backup ok",
                |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            let snapshot_id = backup_summary(&state, &fx.backup.id)
                .last_run
                .as_ref()
                .and_then(|r| r.stats())
                .and_then(|s| s.snapshot_id.as_ref())
                .expect("snapshot id")
                .as_str()
                .to_string();

            // Remove the backup so the subsequent restore has `backup_id: None`, then leave a real
            // stale lock in the repository so the restore hits exit 11 and populates
            // `stale_lock_count`.
            rig.daemon
                .client
                .remove_backup(fx.backup.id.as_str())
                .expect("remove backup");
            let mut lock_cmd = restic_repo_cmd(
                &rig.variant.bin,
                &fx.repo_dir,
                &fx.password,
                &root.join("restic-cache"),
            );
            lock_cmd.args(["check", "--read-data"]);
            let mut killed = hold_repo_lock(lock_cmd, &fx.repo_dir);
            killed.kill().expect("kill restic check");
            let _ = killed.wait();

            let dest_id = fx.dest.id.as_str().to_string();
            let restore_run_id = rig
                .daemon
                .client
                .start_restore(&RestoreRequest {
                    destination_id: dest_id.clone(),
                    snapshot_id,
                    selection: Vec::new(),
                    target: RestoreTarget::NewFolder {
                        dir: root.join("restore-target").to_string_lossy().into_owned(),
                    },
                    overwrite: Default::default(),
                    preview_id: None,
                })
                .expect("start restore");
            let failed_state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "unassigned restore lock error",
                |s| {
                    s.recent_runs.iter().any(|r| {
                        r.id().as_str() == restore_run_id && r.status() == RunStatus::Error
                    }) && dest_summary(s, &fx.dest.id).stale_lock_count >= 1
                },
            );
            assert!(
                dest_summary(&failed_state, &fx.dest.id).stale_lock_count >= 1,
                "failed restore must record stale lock count"
            );

            notify_details(
                root,
                "restore-unlock-fix",
                &["--show-run", &restore_run_id, "--fix"],
                &[
                    ("KESTIC_SMOKE_EXPECT_FOCUS", "destination"),
                    ("KESTIC_SMOKE_RUN_ID", &restore_run_id),
                    ("KESTIC_SMOKE_DEST_ID", &dest_id),
                    ("KESTIC_SMOKE_EXPECT_STALE_LOCK", "1"),
                ],
            );

            rig.daemon.stop();
        },
    );
}
