// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S25 offscreen GUI smoke test against an in-process daemon on an isolated session bus: the
//! window tells the daemon when it really closes, not when Kestic quits, which shows the hint
//! that backups go on once (`AC-M6-25-1`).

mod common;

use common::m3::{M3Rig, StdFakes, latest_variant, notifications_for, settle};
use common::run_isolated_test;
use kestic_daemon::dbus_api::{KESTIC_BUS_NAME, KESTIC_INTERFACE_V1};
use kestic_daemon::service::DaemonOutcome;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::wait::wait_until_within;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use time::macros::datetime;
use zbus::export::ordered_stream::OrderedStreamExt;

/// The explanation in «Configure Kestic», per language.
const EXPLANATION_EN: &str = "Closing the window does not quit Kestic; backups keep running. To quit, use the Kestic icon in the system tray.";
const EXPLANATION_DE: &str = "Wenn Sie das Fenster schliessen, läuft Kestic weiter, auch die Backups. Zum Beenden verwenden Sie das Kestic-Symbol im Systemabschnitt.";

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
