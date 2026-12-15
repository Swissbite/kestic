// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

const BLOCKED: Duration = Duration::from_millis(300);
const DONE: Duration = Duration::from_secs(5);

/// AC-M5-06-8 (b): the replace lease comes only once no restic process holds a read lease.
#[test]
fn ac_m5_06_8_replace_waits_for_readers() {
    let gate: &'static ResticBinaryGate = Box::leak(Box::new(ResticBinaryGate::new()));
    let reader = gate.read();
    assert_eq!(gate.readers(), 1);
    let (sender, receiver) = mpsc::channel();
    let replacer = thread::spawn(move || {
        let lease = gate.replace_when_idle(&|| false);
        sender.send(lease.is_some()).expect("send");
    });
    assert!(
        receiver.recv_timeout(BLOCKED).is_err(),
        "the replace lease must wait while a restic process runs"
    );
    drop(reader);
    assert_eq!(receiver.recv_timeout(DONE), Ok(true));
    replacer.join().expect("replacer");
    assert_eq!(gate.readers(), 0);
}

/// AC-M5-06-8 (b): while an installation waits, other restic processes still start.
#[test]
fn ac_m5_06_8_readers_start_while_an_install_waits() {
    let gate: &'static ResticBinaryGate = Box::leak(Box::new(ResticBinaryGate::new()));
    let first = gate.read();
    let (replaced, replaced_rx) = mpsc::channel();
    let replacer = thread::spawn(move || {
        let lease = gate.replace_when_idle(&|| false);
        replaced.send(lease.is_some()).expect("send");
    });
    assert!(replaced_rx.recv_timeout(BLOCKED).is_err());
    let (started, started_rx) = mpsc::channel();
    let second = thread::spawn(move || {
        let lease = gate.read();
        started.send(()).expect("send");
        lease
    });
    assert_eq!(started_rx.recv_timeout(DONE), Ok(()));
    let second = second.join().expect("second reader");
    assert_eq!(gate.readers(), 2);
    drop(first);
    assert!(replaced_rx.recv_timeout(BLOCKED).is_err());
    drop(second);
    assert_eq!(replaced_rx.recv_timeout(DONE), Ok(true));
    replacer.join().expect("replacer");
}

/// AC-M5-06-8 (c): a restic process that wants to start during the replacement waits for it.
#[test]
fn ac_m5_06_8_reader_waits_during_replacement() {
    let gate: &'static ResticBinaryGate = Box::leak(Box::new(ResticBinaryGate::new()));
    let lease = gate.replace_when_idle(&|| false).expect("idle gate");
    let (started, started_rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let lease = gate.read();
        started.send(()).expect("send");
        drop(lease);
    });
    assert!(
        started_rx.recv_timeout(BLOCKED).is_err(),
        "a restic process must wait while the binary is replaced"
    );
    drop(lease);
    assert_eq!(started_rx.recv_timeout(DONE), Ok(()));
    reader.join().expect("reader");
}

/// A cancelled installation stops waiting and leaves the gate open.
#[test]
fn cancelled_install_stops_waiting() {
    let gate: &'static ResticBinaryGate = Box::leak(Box::new(ResticBinaryGate::new()));
    let reader = gate.read();
    let cancel: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let (sender, receiver) = mpsc::channel();
    let replacer = thread::spawn(move || {
        let lease = gate.replace_when_idle(&|| cancel.load(Ordering::SeqCst));
        sender.send(lease.is_some()).expect("send");
    });
    assert!(receiver.recv_timeout(BLOCKED).is_err());
    cancel.store(true, Ordering::SeqCst);
    assert_eq!(receiver.recv_timeout(DONE), Ok(false));
    replacer.join().expect("replacer");
    let second = gate.read();
    assert_eq!(gate.readers(), 2);
    drop((reader, second));
    assert!(gate.replace_when_idle(&|| false).is_some());
}

/// AC-M5-07-5 (c): a lease bound to the app-managed binary refuses its removal; a lease bound
/// to another binary does not.
#[test]
fn ac_m5_07_5_removal_refused_while_bound_to_the_binary() {
    let gate = ResticBinaryGate::new();
    let app = Path::new("/data/kestic/restic");
    let system = Path::new("/usr/bin/restic");

    let on_system = gate.read_for(system);
    let removal = gate.remove_if_unused(app);
    assert!(
        removal.is_some(),
        "a run on the system restic does not block"
    );
    drop(removal);

    let on_app = gate.read_for(app);
    assert!(gate.remove_if_unused(app).is_none(), "a run on it blocks");
    drop(on_app);
    drop(on_system);
    assert!(gate.remove_if_unused(app).is_some());
}

/// AC-M5-07-5 (c): a lease whose process has not resolved its binary yet counts as possibly
/// running the app-managed one; binding it to another binary frees the removal.
#[test]
fn ac_m5_07_5_unbound_lease_refuses_removal() {
    let gate = ResticBinaryGate::new();
    let app = Path::new("/data/kestic/restic");
    let mut lease = gate.read();
    assert!(gate.remove_if_unused(app).is_none());
    lease.bind(Path::new("/usr/bin/restic"));
    assert!(gate.remove_if_unused(app).is_some());
    drop(lease);
    assert_eq!(gate.readers(), 0);
}

/// AC-M5-07-5 (c): no removal while an installation replaces the binary, and a restic process
/// that starts during the removal waits for it.
#[test]
fn ac_m5_07_5_removal_and_replacement_exclude_each_other() {
    let gate: &'static ResticBinaryGate = Box::leak(Box::new(ResticBinaryGate::new()));
    let app = Path::new("/data/kestic/restic");
    let replacing = gate.replace_when_idle(&|| false).expect("replace lease");
    assert!(gate.remove_if_unused(app).is_none());
    drop(replacing);

    let removal = gate.remove_if_unused(app).expect("removal");
    let (started, started_rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let _lease = gate.read_for(Path::new("/usr/bin/restic"));
        started.send(()).expect("send");
    });
    assert!(
        started_rx.recv_timeout(BLOCKED).is_err(),
        "a restic process waits for the removal"
    );
    drop(removal);
    assert_eq!(started_rx.recv_timeout(DONE), Ok(()));
    reader.join().expect("reader");
}

/// AC-M8-552-2: `replace_when_idle_for` ignores leases bound to a different binary (e.g. system
/// `restic mount`) while still waiting on leases bound to the target binary or unbound leases.
#[test]
fn ac_m8_552_2_replace_when_idle_for_ignores_other_binaries() {
    let gate: &'static ResticBinaryGate = Box::leak(Box::new(ResticBinaryGate::new()));
    let app = Path::new("/data/kestic/restic");
    let system = Path::new("/usr/bin/restic");

    let system_lease = gate.read_for(system);
    let replace = gate
        .replace_when_idle_for(app, &|| false)
        .expect("other binary must not block app-managed replacement");
    drop(replace);

    let app_lease = gate.read_for(app);
    assert!(
        gate.replace_when_idle_for(app, &|| true).is_none(),
        "cancelled replace must stop waiting when target binary is in use"
    );
    let (sender, receiver) = mpsc::channel();
    let replacer = thread::spawn(move || {
        let lease = gate.replace_when_idle_for(app, &|| false);
        sender.send(lease.is_some()).expect("send");
    });
    assert!(receiver.recv_timeout(BLOCKED).is_err());
    drop(app_lease);
    assert_eq!(receiver.recv_timeout(DONE), Ok(true));
    replacer.join().expect("replacer");
    drop(system_lease);
}
