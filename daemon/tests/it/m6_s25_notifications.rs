// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S25 notifications: the hint on the first close of the window comes once (`AC-M6-25-1`),
//! errors and "überfällig" stay until the user closes them (`AC-M6-25-2`), and a refused manual
//! start notifies whether or not the window is active (`AC-M6-25-4`).

use crate::common;

use common::m3::{
    LocalBackupFixture, M3DaemonOpts, M3Rig, StdFakes, backup_summary, latest_variant,
    notifications_for, settle, spawn_m3_daemon, wait_for_notifications, wait_for_state,
};
use common::{CapturedNotification, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::model::{RunStatus, Schedule};
use kestic_core::restic::SECRET_KIND_REPO;
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_test_support::password::strong_password;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// 2026-12-01 11:59:30 Europe/Zurich.
const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);

/// `urgency` hint value of `Normal`.
const URGENCY_NORMAL: u8 = 1;

/// `expire_timeout` that lets the server choose when the notification goes away.
const EXPIRE_DEFAULT: i32 = -1;

/// `expire_timeout` of a notification that never expires.
const EXPIRE_NEVER: i32 = 0;

fn add_manual(rig: &M3Rig, name: &str) -> LocalBackupFixture {
    rig.add_backup(name, |b| {
        b.schedule = Schedule::ManualOnly;
        b.run_conditions.require_ac_power = false;
        b.run_conditions.require_network = false;
    })
}

fn run_to(rig: &M3Rig, fx: &LocalBackupFixture, status: RunStatus) {
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("manual start");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &fx.backup.id);
            b.active_run.is_none() && b.last_run.as_ref().is_some_and(|r| r.status() == status)
        },
    );
}

fn only(capture: &common::NotificationCapture, event: &str) -> CapturedNotification {
    let found = wait_for_notifications(capture, event, 1, Duration::from_secs(10));
    assert_eq!(
        found.len(),
        1,
        "exactly one `{event}` notification: {found:?}"
    );
    found.into_iter().next().expect("one notification")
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
/// urgency `Normal` and (b) persistently (hint `resident`, no expiry); (c) a warning and a
/// refused manual start do not stay.
#[test]
fn ac_m6_25_2_errors_and_overdue_are_persistent_other_notifications_are_not() {
    run_isolated_test(
        "ac_m6_25_2_errors_and_overdue_are_persistent_other_notifications_are_not",
        "KESTIC_M6_25_2_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 70.0);
            let notif = &fakes.notif;
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "M6S25P", BEFORE_SLOT, |opts| {
                opts.enable_scheduler = true;
            });

            let err_fx = add_manual(&rig, "ErrBk");
            common::isolated_secret_store()
                .set_secret(
                    err_fx.dest.id.as_str(),
                    SECRET_KIND_REPO,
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
                        .map(|c| c.as_str())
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
/// `ManualRunBlocked` notification, for a missing source and for an unmet run condition.
#[test]
fn ac_m6_25_4_a_manual_run_blocked_notifies_while_the_window_is_active() {
    run_isolated_test(
        "ac_m6_25_4_a_manual_run_blocked_notifies_while_the_window_is_active",
        "KESTIC_M6_25_4_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 55.0);
            let notif = &fakes.notif;
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "M6S25B", BEFORE_SLOT, |_| {});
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
                settle();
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

/// The body of the function `name` in `source`, from its signature to the closing brace at the
/// start of a line.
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

/// Event id of the hint on the first close of the window.
const CLOSE_HINT: &str = "CloseHint";

/// AC-M6-25-1 (U9, NFR-11): `WindowClosed` (a) sends exactly one notification «Kestic keeps
/// backing up in the background.» without actions, also when two windows close at once; (b) a
/// later close sends none, also after the daemon restarted.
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
                spawn_m3_daemon(
                    root,
                    M3DaemonOpts::new(
                        &sub,
                        &bus,
                        &variant.bin,
                        Arc::new(FakeClock::new(BEFORE_SLOT)) as _,
                    ),
                )
            };
            let daemon = start();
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
            settle();
            assert_eq!(
                notifications_for(notif, CLOSE_HINT).len(),
                1,
                "(a) two windows closing at once get one hint"
            );

            daemon.client.window_closed().expect("second WindowClosed");
            settle();
            assert_eq!(
                notifications_for(notif, CLOSE_HINT).len(),
                1,
                "(b) no hint on the second close"
            );
            daemon.stop();

            let daemon = start();
            daemon
                .client
                .window_closed()
                .expect("WindowClosed after a restart");
            settle();
            assert_eq!(
                notifications_for(notif, CLOSE_HINT).len(),
                1,
                "(b) no hint after a restart"
            );
            daemon.stop();
        },
    );
}
