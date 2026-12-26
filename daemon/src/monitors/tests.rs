// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::time::Instant;

/// A stop request ends a listener that waits in an await which never completes, for
/// example a D-Bus reply that never arrives.
#[test]
fn acceptance_stop_signal_interrupts_await_that_never_completes() {
    let stop = StopSignal::default();
    let stop_bg = stop.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = block_on(stop_bg.until_stopped(std::future::pending::<()>()));
        let _ = tx.send(res);
    });
    thread::sleep(Duration::from_millis(100));

    stop.stop();

    let res = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("until_stopped must return after stop()");
    assert_eq!(res, None);
}

/// `stop()` returns within the timeout even when the listener thread ignores the stop, so
/// the daemon does not hang in shutdown with tray and D-Bus still alive.
#[test]
fn acceptance_stop_returns_within_timeout_when_thread_ignores_stop() {
    let release = Arc::new(AtomicBool::new(false));
    let release_bg = Arc::clone(&release);
    let handle = SystemMonitorHandle::spawn(StopSignal::default(), move || {
        while !release_bg.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(20));
        }
    });

    let started = Instant::now();
    handle.stop();
    let waited = started.elapsed();
    release.store(true, Ordering::SeqCst);

    assert!(
        waited < MONITOR_STOP_TIMEOUT + Duration::from_secs(1),
        "stop() waited {waited:?}"
    );
}

/// The bounded wait in `stop()` still joins a thread that ends on its own after the stop.
#[test]
fn acceptance_stop_joins_thread_that_reacts_to_stop() {
    let stop = StopSignal::default();
    let stop_bg = stop.clone();
    let ended = Arc::new(AtomicBool::new(false));
    let ended_bg = Arc::clone(&ended);
    let handle = SystemMonitorHandle::spawn(stop, move || {
        block_on(stop_bg.until_stopped(std::future::pending::<()>()));
        ended_bg.store(true, Ordering::SeqCst);
    });

    handle.stop();

    assert!(ended.load(Ordering::SeqCst));
}
