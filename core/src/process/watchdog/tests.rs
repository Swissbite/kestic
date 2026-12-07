// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_test_support::process::{catches_sigterm, is_process_alive};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::io::Read;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

fn read_pid(path: &Path) -> u32 {
    wait_until_within(Duration::from_secs(5), "child pid file", || {
        fs::read_to_string(path).is_ok_and(|s| s.trim().parse::<u32>().is_ok())
    });
    fs::read_to_string(path)
        .expect("child pid")
        .trim()
        .parse()
        .expect("parse child pid")
}

/// #485-1b: `Watchdog` sends graceful `SIGTERM` only to the child PID so its transport child
/// stays alive during the grace period, then `SIGKILL`s the whole group when grace expires.
#[test]
fn watchdog_sigterm_targets_child_only_and_sigkill_ends_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let child_pid_file = dir.path().join("child.pid");
    let child_term = dir.path().join("child.term");
    let parent_term = dir.path().join("parent.term");
    let script = format!(
        "sh -c 'trap \"echo C > {ct}\" TERM; echo $$ > {cp}; while :; do sleep 0.05; done' & \
         trap 'echo P > {pt}' TERM; while :; do sleep 0.05; done",
        ct = child_term.display(),
        cp = child_pid_file.display(),
        pt = parent_term.display(),
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let child = Arc::new(Mutex::new(cmd.spawn().expect("spawn group leader")));
    let parent_pid = child.lock_unpoisoned().id();
    let child_pid = read_pid(&child_pid_file);
    wait_until_within(Duration::from_secs(5), "both trap SIGTERM", || {
        catches_sigterm(parent_pid) && catches_sigterm(child_pid)
    });

    let watchdog = Watchdog::start(
        Arc::clone(&child),
        Duration::from_millis(200),
        Duration::from_millis(800),
    );
    wait_until_within(Duration::from_secs(5), "parent got SIGTERM", || {
        parent_term.exists()
    });
    // quiet window: verify no SIGTERM reached the child process before grace expires
    thread::sleep(Duration::from_millis(250));
    assert!(
        !child_term.exists() && is_process_alive(child_pid),
        "#485-1b: Watchdog SIGTERM must not signal child process before grace expires"
    );

    let status = wait_shared(&child).expect("wait after SIGKILL");
    assert_eq!(
        status.signal(),
        Some(9),
        "#485-1b: parent ended by SIGKILL after grace"
    );
    assert!(watchdog.stop(), "#485-1b: watchdog reports timeout");
    wait_until_within(Duration::from_secs(5), "child killed by SIGKILL", || {
        !is_process_alive(child_pid)
    });
}

/// AC-M6-36-3 / #485-1b: `Watchdog` `SIGKILL` escalation reaches a child in its own process group
/// (such as `rclone` started by `restic`) by killing descendants before killing the group leader.
#[test]
fn watchdog_sigkill_ends_child_in_separate_process_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let child_pid_file = dir.path().join("setsid.pid");
    let ready_file = dir.path().join("parent.ready");
    let script = format!(
        "trap '' TERM; \
         setsid sh -c 'trap \"\" TERM; echo $$ > {cp}; while :; do sleep 0.05; done' & \
         : > {ready}; while :; do sleep 0.05; done",
        cp = child_pid_file.display(),
        ready = ready_file.display(),
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let child = Arc::new(Mutex::new(cmd.spawn().expect("spawn group leader")));
    wait_until_within(Duration::from_secs(5), "parent trap installed", || {
        ready_file.exists()
    });
    let separate_pid = read_pid(&child_pid_file);
    assert!(is_process_alive(separate_pid), "precondition: child alive");

    let watchdog = Watchdog::start(
        Arc::clone(&child),
        Duration::from_millis(150),
        Duration::from_millis(300),
    );
    let status = wait_shared(&child).expect("wait after SIGKILL");
    assert_eq!(
        status.signal(),
        Some(9),
        "AC-M6-36-3: parent ended by SIGKILL"
    );
    assert!(watchdog.stop(), "AC-M6-36-3: watchdog reports timeout");
    wait_until_within(
        Duration::from_secs(5),
        "separate-pgid child killed by SIGKILL",
        || !is_process_alive(separate_pid),
    );
}

/// #485-1b: if the leader exits on `SIGTERM` while a child in its process group still holds
/// stdout open (as in `probe_sftp_writable`), `Watchdog` still kills the process group at grace
/// expiry so the blocking reader unblocks instead of hanging.
#[test]
fn watchdog_sigkill_unblocks_pipe_when_leader_exited_on_sigterm() {
    let dir = tempfile::tempdir().expect("tempdir");
    let child_pid_file = dir.path().join("holder.pid");
    let script = format!(
        "trap 'exit 0' TERM; \
         sh -c 'echo $$ > {cp}; exec sleep 60' & \
         while :; do sleep 0.05; done",
        cp = child_pid_file.display(),
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut spawned = cmd.spawn().expect("spawn leader");
    let mut stdout = spawned.stdout.take().expect("stdout");
    let parent_pid = spawned.id();
    let child = Arc::new(Mutex::new(spawned));
    let holder_pid = read_pid(&child_pid_file);
    wait_until_within(Duration::from_secs(5), "leader traps SIGTERM", || {
        catches_sigterm(parent_pid)
    });

    let started = Instant::now();
    let watchdog = Watchdog::start(
        Arc::clone(&child),
        Duration::from_millis(200),
        Duration::from_millis(300),
    );
    let mut buf = Vec::new();
    stdout
        .read_to_end(&mut buf)
        .expect("stdout closes once holder is killed");
    let elapsed = started.elapsed();
    let status = wait_shared(&child).expect("reap leader");
    assert!(
        status.success(),
        "#485-1b: leader exited cleanly on SIGTERM"
    );
    assert!(watchdog.stop(), "#485-1b: watchdog fired");
    assert!(
        elapsed < Duration::from_secs(5),
        "#485-1b: blocking stdout reader unblocked at grace expiry (took {elapsed:?})"
    );
    wait_until_within(Duration::from_secs(5), "pipe-holding child killed", || {
        !is_process_alive(holder_pid)
    });
}

/// #485-1b: if the leader exits *before* `limit` while a child in its process group still holds
/// stdout open, `Watchdog` kills the process group immediately at `limit` (without sleeping
/// `grace`) so blocking callers (such as `probe_sftp_writable`) do not hang forever.
#[test]
fn watchdog_sigkill_unblocks_pipe_when_leader_exited_before_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let child_pid_file = dir.path().join("early_holder.pid");
    let script = format!(
        "sh -c 'echo $$ > {cp}; exec sleep 60' & \
         while [ ! -s '{cp}' ]; do sleep 0.01; done; \
         exit 1",
        cp = child_pid_file.display(),
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut spawned = cmd.spawn().expect("spawn leader");
    let mut stdout = spawned.stdout.take().expect("stdout");
    let leader_pid = spawned.id();
    let child = Arc::new(Mutex::new(spawned));
    let holder_pid = read_pid(&child_pid_file);
    wait_until_within(Duration::from_secs(5), "leader exited", || {
        !is_process_alive(leader_pid)
    });

    let started = Instant::now();
    let watchdog = Watchdog::start(
        Arc::clone(&child),
        Duration::from_millis(200),
        Duration::from_secs(5),
    );
    let mut buf = Vec::new();
    stdout
        .read_to_end(&mut buf)
        .expect("stdout closes once early holder is killed");
    let elapsed = started.elapsed();
    let status = wait_shared(&child).expect("reap leader");
    assert_eq!(
        status.code(),
        Some(1),
        "#485-1b: leader exit code preserved"
    );
    assert!(
        !watchdog.stop(),
        "#485-1b: watchdog did not stop the already-exited leader"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "#485-1b: early-exit holder killed immediately at limit without waiting grace (took {elapsed:?})"
    );
    wait_until_within(Duration::from_secs(5), "early holder killed", || {
        !is_process_alive(holder_pid)
    });
}

/// AC-M6-36-3 / #485-1b: if the leader exits on `SIGTERM` while a separate-PGID (`setsid`) child
/// still holds stdout open, `Watchdog` recorded the child before `SIGTERM` and kills it at grace
/// expiry so pipe reads unblock and the child does not leak.
#[test]
fn watchdog_sigkill_unblocks_pipe_when_setsid_child_survives_leader_sigterm() {
    let dir = tempfile::tempdir().expect("tempdir");
    let child_pid_file = dir.path().join("setsid-holder.pid");
    let script = format!(
        "setsid sh -c 'echo $$ > {cp}; exec sleep 60' & \
         trap 'exit 0' TERM; while :; do sleep 0.05; done",
        cp = child_pid_file.display(),
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut spawned = cmd.spawn().expect("spawn leader");
    let mut stdout = spawned.stdout.take().expect("stdout");
    let parent_pid = spawned.id();
    let child = Arc::new(Mutex::new(spawned));
    let holder_pid = read_pid(&child_pid_file);
    wait_until_within(Duration::from_secs(5), "parent traps SIGTERM", || {
        catches_sigterm(parent_pid)
    });

    let started = Instant::now();
    let watchdog = Watchdog::start(
        Arc::clone(&child),
        Duration::from_millis(200),
        Duration::from_millis(400),
    );
    let mut buf = Vec::new();
    stdout
        .read_to_end(&mut buf)
        .expect("stdout closes once setsid holder is killed");
    let elapsed = started.elapsed();
    let _ = wait_shared(&child).expect("reap leader");
    assert!(watchdog.stop(), "#485-1b: watchdog reports timeout");
    assert!(
        elapsed < Duration::from_secs(5),
        "#485-1b: setsid pipe holder killed at grace expiry (took {elapsed:?})"
    );
    wait_until_within(Duration::from_secs(5), "setsid holder killed", || {
        !is_process_alive(holder_pid)
    });
}
