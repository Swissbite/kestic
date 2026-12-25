// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_test_support::process::catches_sigterm;
use kestic_test_support::wait::wait_until_within;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

fn shell(script: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

fn alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            let rest = &stat[stat.rfind(')')? + 1..];
            rest.split_whitespace().next().map(|s| s != "Z")
        })
        .unwrap_or(false)
}

fn read_pid(path: &Path) -> u32 {
    wait_until_within(Duration::from_secs(5), "pid file", || {
        fs::read_to_string(path).is_ok_and(|s| s.trim().parse::<u32>().is_ok())
    });
    fs::read_to_string(path)
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid")
}

/// AC-M6-36-2 (c): after `close` no child starts; the refusal names the stop.
#[test]
fn ac_m6_36_2_c_no_start_after_close() {
    let registry = ChildRegistry::new();
    registry.close();
    let err = registry
        .spawn(&mut shell("exit 0"))
        .expect_err("spawn after close");
    assert_eq!(err.to_string(), STOPPING_MESSAGE);
    assert_eq!(registry.live_count(), 0);
}

/// AC-M6-36-2 (c): once the flag of the signal handler is set, no child starts, before `close`.
#[test]
fn ac_m6_36_2_c_no_start_once_the_stop_flag_is_set() {
    let registry = ChildRegistry::new();
    let flag = Arc::new(AtomicBool::new(false));
    registry.stop_on(Arc::clone(&flag));
    let (mut child, reg) = registry
        .spawn(&mut shell("exit 0"))
        .expect("spawn before the flag");
    child.wait().expect("wait");
    drop(reg);
    flag.store(true, Ordering::SeqCst);
    let err = registry
        .spawn(&mut shell("exit 0"))
        .expect_err("spawn after the flag");
    assert_eq!(err.to_string(), STOPPING_MESSAGE);
    assert!(!registry.is_closed());
}

/// AC-M6-36-2 (a): `close` sends `SIGTERM` to every live child, once, also when the run's own
/// cancel already sent one.
#[test]
fn ac_m6_36_2_a_close_sends_sigterm_once_per_child() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log = dir.path().join("signals");
    let script = format!(
        "trap 'echo T >> {log}' TERM; while :; do sleep 0.05; done",
        log = log.display()
    );
    let registry = ChildRegistry::new();
    let (mut first, reg_first) = registry.spawn(&mut shell(&script)).expect("spawn first");
    let (mut second, reg_second) = registry.spawn(&mut shell(&script)).expect("spawn second");
    assert_eq!(registry.live_count(), 2);
    wait_until_within(Duration::from_secs(5), "both traps installed", || {
        catches_sigterm(first.id()) && catches_sigterm(second.id())
    });

    assert!(registry.terminate(first.id()), "first SIGTERM is sent");
    assert!(!registry.terminate(first.id()), "a second one is not");
    registry.close();
    wait_until_within(Duration::from_secs(5), "two SIGTERM lines", || {
        fs::read_to_string(&log).is_ok_and(|s| s.lines().count() >= 2)
    });
    // quiet window: no third SIGTERM follows
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        fs::read_to_string(&log).expect("log").lines().count(),
        2,
        "each child got exactly one SIGTERM"
    );
    assert!(registry.is_closed());

    for (child, reg) in [(&mut first, reg_first), (&mut second, reg_second)] {
        child.kill().expect("kill");
        child.wait().expect("wait");
        drop(reg);
    }
    assert_eq!(registry.live_count(), 0);
}

/// AC-M6-36-3 (b), (c): `kill_remaining` ends a child that ignores `SIGTERM` together with a
/// grandchild that holds its stdout open.
#[test]
fn ac_m6_36_3_kill_remaining_ends_the_whole_tree() {
    let dir = tempfile::tempdir().expect("tempdir");
    let grandchild_pid = dir.path().join("grandchild.pid");
    let script = format!(
        "trap '' TERM; sh -c 'trap \"\" TERM; echo $$ > {pidfile}; while :; do sleep 0.05; done' & \
         while :; do sleep 0.05; done",
        pidfile = grandchild_pid.display()
    );
    let registry = ChildRegistry::new();
    let (mut child, reg) = registry.spawn(&mut shell(&script)).expect("spawn");
    let grandchild = read_pid(&grandchild_pid);
    registry.close();
    // quiet window: the SIGTERM of `close` arrives and is ignored
    std::thread::sleep(Duration::from_millis(300));
    assert!(alive(child.id()), "the child ignores SIGTERM");
    assert!(alive(grandchild), "the grandchild ignores SIGTERM");

    assert!(
        registry.kill_remaining() >= 2,
        "child and grandchild get SIGKILL"
    );
    child.wait().expect("reap child");
    drop(reg);
    wait_until_within(Duration::from_secs(5), "grandchild gone", || {
        !alive(grandchild)
    });
}

/// AC-M6-36-3 (c): a process that was below a child at `close` is killed after the child ended
/// and left it to another parent.
#[test]
fn ac_m6_36_3_kill_remaining_reaches_a_left_behind_descendant() {
    let dir = tempfile::tempdir().expect("tempdir");
    let grandchild_pid = dir.path().join("grandchild.pid");
    let script = format!(
        "sh -c 'trap \"\" TERM; echo $$ > {pidfile}; while :; do sleep 0.05; done' & \
         trap 'exit 0' TERM; while :; do sleep 0.05; done",
        pidfile = grandchild_pid.display()
    );
    let registry = ChildRegistry::new();
    let (mut child, reg) = registry.spawn(&mut shell(&script)).expect("spawn");
    let grandchild = read_pid(&grandchild_pid);
    registry.close();
    wait_until_within(Duration::from_secs(5), "the child ends on SIGTERM", || {
        !alive(child.id())
    });
    assert!(
        alive(grandchild),
        "precondition: the left-behind process runs"
    );

    assert!(
        registry.kill_remaining() >= 1,
        "the left-behind process gets SIGKILL"
    );
    wait_until_within(Duration::from_secs(5), "left-behind process gone", || {
        !alive(grandchild)
    });
    child.wait().expect("reap child");
    drop(reg);
}

/// AC-M6-36-3 (b): a reaped child is no target any more, so a reused number is never hit.
#[test]
fn ac_m6_36_3_kill_remaining_skips_reaped_children() {
    let registry = ChildRegistry::new();
    let (mut child, reg) = registry.spawn(&mut shell("exit 0")).expect("spawn");
    child.wait().expect("wait");
    drop(reg);
    assert_eq!(registry.kill_remaining(), 0);
}

/// The parent pid comes from the fields after the program name, which may hold `)` and spaces.
#[test]
fn parent_of_stat_reads_past_the_program_name() {
    assert_eq!(parent_of_stat("42 (a) b) S 7 42 42 0"), Some(7));
    assert_eq!(parent_of_stat("1 (init) S 0 1 1"), Some(0));
    assert_eq!(parent_of_stat("garbage"), None);
}

/// The tree below a process holds every generation, not only the direct children.
#[test]
fn descendants_cover_every_generation() {
    let table = HashMap::from([(2, 1), (3, 2), (4, 3), (5, 1), (9, 8)]);
    let mut found = descendants(1, &table);
    found.sort_unstable();
    assert_eq!(found, vec![2, 3, 4, 5]);
}

/// #485-1a: `terminate` and `close` send `SIGTERM` only to the registered child PID (`restic`),
/// keeping its child (`ssh`/`rclone`) alive while the parent cleans up; `kill_remaining` still
/// `SIGKILL`s both parents and children afterwards.
#[test]
fn terminate_and_close_keep_child_process_alive_on_sigterm() {
    fn spawn_pair<'a>(
        dir: &Path,
        registry: &'a ChildRegistry,
        tag: &str,
    ) -> (
        Child,
        Registration<'a>,
        u32,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let child_pid_file = dir.join(format!("{tag}.child.pid"));
        let child_term = dir.join(format!("{tag}.child.term"));
        let parent_term = dir.join(format!("{tag}.parent.term"));
        let script = format!(
            "sh -c 'trap \"echo C > {ct}\" TERM; echo $$ > {cp}; while :; do sleep 0.05; done' & \
             trap 'echo P > {pt}' TERM; while :; do sleep 0.05; done",
            ct = child_term.display(),
            cp = child_pid_file.display(),
            pt = parent_term.display(),
        );
        let (child, reg) = registry.spawn(&mut shell(&script)).expect("spawn pair");
        let grandchild = read_pid(&child_pid_file);
        wait_until_within(
            Duration::from_secs(5),
            "parent and child trap SIGTERM",
            || catches_sigterm(child.id()) && catches_sigterm(grandchild),
        );
        (child, reg, grandchild, parent_term, child_term)
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let registry = ChildRegistry::new();
    let (mut p1, reg1, c1, p1_term, c1_term) = spawn_pair(dir.path(), &registry, "term");
    let (mut p2, reg2, c2, p2_term, c2_term) = spawn_pair(dir.path(), &registry, "close");

    assert!(registry.terminate(p1.id()), "terminate sends SIGTERM");
    registry.close();
    wait_until_within(Duration::from_secs(5), "both parents got SIGTERM", || {
        p1_term.exists() && p2_term.exists()
    });
    // quiet window: verify no SIGTERM was delivered to either child process
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !c1_term.exists() && alive(c1),
        "#485-1a: terminate must not send SIGTERM to child process"
    );
    assert!(
        !c2_term.exists() && alive(c2),
        "#485-1a: close must not send SIGTERM to child process"
    );

    assert!(
        registry.kill_remaining() >= 4,
        "#485-1a: kill_remaining still ends parents and children"
    );
    for (child, reg, grandchild) in [(&mut p1, reg1, c1), (&mut p2, reg2, c2)] {
        child.wait().expect("reap parent");
        drop(reg);
        wait_until_within(Duration::from_secs(5), "grandchild gone", || {
            !alive(grandchild)
        });
    }
}

/// AC-M6-36-2 / #485-1a: when a registered process-group leader exits as a zombie before `close`
/// runs while its child still holds stdout open (reparented to PID 1), `close` and
/// `kill_remaining` still find and kill that same-PGID child so the pipe closes.
#[test]
fn close_and_kill_remaining_end_group_member_of_zombie_leader() {
    use std::io::Read;
    use std::os::unix::process::CommandExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let holder_pid_file = dir.path().join("holder.pid");
    let script = format!(
        "sh -c 'echo $$ > {}; exec sleep 60' & \
         while [ ! -s {} ]; do sleep 0.01; done; \
         exit 0",
        holder_pid_file.display(),
        holder_pid_file.display(),
    );
    let mut cmd = shell(&script);
    cmd.process_group(0);
    let registry = ChildRegistry::new();
    let (mut leader, reg) = registry.spawn(&mut cmd).expect("spawn leader");
    let mut stdout = leader.stdout.take().expect("stdout");
    let leader_pid = leader.id();
    let holder_pid = read_pid(&holder_pid_file);

    wait_until_within(Duration::from_secs(5), "leader becomes zombie", || {
        !alive(leader_pid)
    });
    assert!(alive(holder_pid), "precondition: holder still alive");

    registry.close();
    assert!(
        registry.kill_remaining() >= 1,
        "#485-1a: kill_remaining kills same-PGID holder of zombie leader"
    );
    let mut buf = Vec::new();
    stdout
        .read_to_end(&mut buf)
        .expect("stdout closes once holder is killed");
    leader.wait().expect("reap leader");
    drop(reg);
    wait_until_within(Duration::from_secs(5), "holder gone", || !alive(holder_pid));
}

/// AC-M6-65-2 (a/b): spawning via `ChildRegistry` from a short-lived worker thread does not fire
/// `PR_SET_PDEATHSIG` when that thread exits, while `SIGKILL`ing the parent process does deliver
/// `SIGTERM` to the child.
#[test]
fn ac_m6_65_2_short_lived_caller_thread_exit_does_not_kill_child() {
    const ENV_DIR: &str = "KESTIC_AC_M6_65_2_DIR";
    if let Ok(dir) = std::env::var(ENV_DIR) {
        let dir = Path::new(&dir);
        let pid_file = dir.join("child.pid");
        let sig_log = dir.join("sig.log");
        let ready_file = dir.join("thread_exited");
        let script = format!(
            "trap 'echo SIGTERM > {}; exit 0' TERM; echo $$ > {}; while :; do sleep 0.05; done",
            sig_log.display(),
            pid_file.display(),
        );
        let (mut child, reg) = std::thread::spawn(move || {
            let mut cmd = shell(&script);
            ChildRegistry::global().spawn(&mut cmd).expect("spawn")
        })
        .join()
        .expect("worker thread join");
        fs::write(&ready_file, b"ok").expect("write ready");
        std::thread::park();
        let _ = child.kill();
        let _ = child.wait();
        drop(reg);
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let exe = std::env::current_exe().expect("current_exe");
    let mut helper_cmd = Command::new(exe);
    helper_cmd
        .args([
            "--exact",
            "process::child_registry::tests::ac_m6_65_2_short_lived_caller_thread_exit_does_not_kill_child",
            "--nocapture",
        ])
        .env(ENV_DIR, dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let helper =
        kestic_test_support::process::KillOnDrop::spawn(&mut helper_cmd, "ac_m6_65_2 helper");

    let pid_file = dir.path().join("child.pid");
    let sig_log = dir.path().join("sig.log");
    let ready_file = dir.path().join("thread_exited");

    wait_until_within(Duration::from_secs(5), "thread_exited", || {
        ready_file.exists()
    });
    let child_pid = read_pid(&pid_file);

    // quiet window: after caller thread exited, child must stay alive and receive no SIGTERM.
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        alive(child_pid),
        "child must survive short-lived caller thread exit"
    );
    assert!(
        !sig_log.exists(),
        "short-lived caller thread exit must not trigger SIGTERM"
    );

    // Now SIGKILL the helper process: PR_SET_PDEATHSIG must deliver SIGTERM to the child.
    let helper_pid = i32::try_from(helper.id())
        .ok()
        .and_then(Pid::from_raw)
        .expect("helper pid");
    kill_process(helper_pid, Signal::KILL).expect("SIGKILL helper");
    drop(helper);

    wait_until_within(Duration::from_secs(5), "child received SIGTERM", || {
        fs::read_to_string(&sig_log).is_ok_and(|s| s.lines().any(|l| l.trim() == "SIGTERM"))
    });
    wait_until_within(Duration::from_secs(5), "child exited", || !alive(child_pid));
}

/// AC-M6-65-2 (c): concurrent `spawn()` and `close()` is atomic — every child that spawned before
/// `close()` receives `SIGTERM` and every spawn after `close()` is refused.
#[test]
fn ac_m6_65_2_concurrent_spawn_and_close_atomic() {
    use std::os::unix::process::ExitStatusExt;
    use std::sync::Barrier;

    let dir = tempfile::tempdir().expect("tempdir");
    let registry = Arc::new(ChildRegistry::new());
    let barrier = Arc::new(Barrier::new(5));
    let mut handles = Vec::new();
    for i in 0..4 {
        let reg = Arc::clone(&registry);
        let b = Arc::clone(&barrier);
        let log = dir.path().join(format!("sig-{i}.log"));
        handles.push(std::thread::spawn(move || {
            let script = format!(
                "trap 'echo T > {}; exit 0' TERM; while :; do sleep 0.05; done",
                log.display()
            );
            let mut cmd = shell(&script);
            b.wait();
            match reg.spawn(&mut cmd) {
                Ok((mut child, r)) => {
                    let status = child.wait().expect("wait");
                    drop(r);
                    Some((log, status))
                }
                Err(err) => {
                    assert_eq!(err.to_string(), STOPPING_MESSAGE);
                    None
                }
            }
        }));
    }
    barrier.wait();
    registry.close();
    for h in handles {
        if let Some((log, status)) = h.join().expect("join")
            && status.signal() != Some(15)
        {
            assert!(
                fs::read_to_string(&log).is_ok_and(|s| s.contains('T')),
                "spawned child must have received SIGTERM from close() (status: {status:?})"
            );
        }
    }
    let err = registry
        .spawn(&mut shell("exit 0"))
        .expect_err("spawn after close must be refused");
    assert_eq!(err.to_string(), STOPPING_MESSAGE);
}

/// AC-M6-65-2: a failed `spawn` restores `cmd` so callers inspecting or retrying it see the
/// original program rather than an empty placeholder.
#[test]
fn ac_m6_65_2_spawn_error_restores_command() {
    let registry = ChildRegistry::new();
    let mut cmd = Command::new("/nonexistent/kestic-missing-binary");
    let err = registry.spawn(&mut cmd).expect_err("missing binary");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(
        cmd.get_program(),
        std::ffi::OsStr::new("/nonexistent/kestic-missing-binary")
    );
}

/// AC-M6-65-2 (a): when sending to the spawner channel fails, `send_spawn_request` restores `*cmd`.
#[test]
fn ac_m6_65_2_send_error_restores_command() {
    let (tx, rx) = mpsc::channel::<SpawnRequest>();
    drop(rx);
    let mut cmd = Command::new("/bin/true");
    let err = send_spawn_request(&tx, &mut cmd).expect_err("dropped receiver");
    assert_eq!(err.kind(), io::ErrorKind::Other);
    assert_eq!(cmd.get_program(), std::ffi::OsStr::new("/bin/true"));
}

/// AC-M6-65-2 (a): when the spawner thread drops `req.reply` without sending, `send_spawn_request`
/// returns an error without panicking.
#[test]
fn ac_m6_65_2_dropped_reply_channel_returns_err() {
    let (tx, rx) = mpsc::channel::<SpawnRequest>();
    let handle = std::thread::spawn(move || {
        let req = rx.recv().expect("recv request");
        drop(req.reply);
    });
    let mut cmd = Command::new("/bin/true");
    let err = send_spawn_request(&tx, &mut cmd).expect_err("dropped reply");
    assert_eq!(err.kind(), io::ErrorKind::Other);
    handle.join().expect("join");
}

/// AC-M6-65-1 (a): on parent `SIGKILL`, `PR_SET_PDEATHSIG` delivers `SIGTERM` only to the direct
/// child; a transport grandchild (`ssh`/`rclone`) is not signalled directly during teardown.
#[test]
fn ac_m6_65_1_transport_grandchild_survives_parent_sigkill() {
    const ENV_DIR: &str = "KESTIC_AC_M6_65_1_TRANSPORT_DIR";
    if let Ok(dir) = std::env::var(ENV_DIR) {
        let dir = Path::new(&dir);
        let sig_log = dir.join("child.sig");
        let gc_sig = dir.join("grandchild.sig");
        let gc_pid_file = dir.join("grandchild.pid");
        let ready = dir.join("parent.ready");
        let script = format!(
            "sh -c 'trap \"echo SIGTERM > {gc_sig}; exit 0\" TERM; echo $$ > {gc}; while :; do sleep 0.1; done' & \
             trap 'echo SIGTERM > {sig}; exit 0' TERM; \
             echo ready > {ready}; \
             while :; do sleep 0.05; done",
            gc_sig = gc_sig.display(),
            gc = gc_pid_file.display(),
            sig = sig_log.display(),
            ready = ready.display(),
        );
        let mut cmd = shell(&script);
        let (mut child, reg) = ChildRegistry::global().spawn(&mut cmd).expect("spawn");
        let _ = child.wait();
        drop(reg);
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let exe = std::env::current_exe().expect("current_exe");
    let mut helper_cmd = Command::new(exe);
    helper_cmd
        .args([
            "--exact",
            "process::child_registry::tests::ac_m6_65_1_transport_grandchild_survives_parent_sigkill",
            "--nocapture",
        ])
        .env(ENV_DIR, dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let helper = kestic_test_support::process::KillOnDrop::spawn(
        &mut helper_cmd,
        "ac_m6_65_1 transport helper",
    );

    let sig_log = dir.path().join("child.sig");
    let gc_sig = dir.path().join("grandchild.sig");
    let gc_pid_file = dir.path().join("grandchild.pid");
    let ready = dir.path().join("parent.ready");
    wait_until_within(Duration::from_secs(5), "parent trap ready", || {
        ready.exists()
    });
    let gc_pid = read_pid(&gc_pid_file);

    let helper_pid = i32::try_from(helper.id())
        .ok()
        .and_then(Pid::from_raw)
        .expect("helper pid");
    kill_process(helper_pid, Signal::KILL).expect("SIGKILL helper");
    drop(helper);

    wait_until_within(Duration::from_secs(5), "child received SIGTERM", || {
        fs::read_to_string(&sig_log).is_ok_and(|s| s.lines().any(|l| l.trim() == "SIGTERM"))
    });
    // quiet window: give kernel/shell time to forward any unintended signal to grandchild
    std::thread::sleep(Duration::from_millis(200));
    let gc_alive = alive(gc_pid);
    if let Some(pid) = i32::try_from(gc_pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process(pid, Signal::KILL);
    }
    assert!(
        gc_alive,
        "transport grandchild must not be killed directly when parent dies"
    );
    assert!(
        !gc_sig.exists(),
        "transport grandchild must not receive SIGTERM on parent SIGKILL"
    );
}

/// AC-M6-65-3 (c): boundary check — `PR_SET_PDEATHSIG(SIGTERM)` sends a single `SIGTERM` without
/// `SIGKILL` escalation, so a child ignoring `SIGTERM` stays alive after parent `SIGKILL`.
#[test]
fn ac_m6_65_1_ignored_sigterm_boundary() {
    const ENV_DIR: &str = "KESTIC_AC_M6_65_1_IGNORE_DIR";
    if let Ok(dir) = std::env::var(ENV_DIR) {
        let dir = Path::new(&dir);
        let pid_file = dir.join("child.pid");
        let script = format!(
            "trap '' TERM; echo $$ > {}; while :; do sleep 0.05; done",
            pid_file.display(),
        );
        let mut cmd = shell(&script);
        let (mut child, reg) = ChildRegistry::global().spawn(&mut cmd).expect("spawn");
        let _ = child.wait();
        drop(reg);
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let exe = std::env::current_exe().expect("current_exe");
    let mut helper_cmd = Command::new(exe);
    helper_cmd
        .args([
            "--exact",
            "process::child_registry::tests::ac_m6_65_1_ignored_sigterm_boundary",
            "--nocapture",
        ])
        .env(ENV_DIR, dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let helper = kestic_test_support::process::KillOnDrop::spawn(
        &mut helper_cmd,
        "ac_m6_65_1 ignore helper",
    );

    let child_pid = read_pid(&dir.path().join("child.pid"));
    let helper_pid = i32::try_from(helper.id())
        .ok()
        .and_then(Pid::from_raw)
        .expect("helper pid");
    kill_process(helper_pid, Signal::KILL).expect("SIGKILL helper");
    drop(helper);

    // quiet window: child ignoring SIGTERM must stay alive without SIGKILL escalation
    std::thread::sleep(Duration::from_millis(300));
    let still_alive = alive(child_pid);
    if let Some(pid) = i32::try_from(child_pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process(pid, Signal::KILL);
    }
    assert!(
        still_alive,
        "child ignoring SIGTERM must remain alive (no SIGKILL escalation)"
    );
}

/// AC-M6-65-1 (a): when the parent dies with `SIGKILL` (Linux closes pipes in `exit_files()`
/// before delivering `PR_SET_PDEATHSIG(SIGTERM)` in `exit_notify()`), a child spawned through
/// `ChildRegistry` ignores `SIGPIPE`, gets `EPIPE` on broken stderr/stdout, and finishes its
/// `SIGTERM` cleanup handler.
#[test]
fn ac_m6_65_1_sigpipe_ignored_during_parent_sigkill_teardown() {
    const ENV_DIR: &str = "KESTIC_AC_M6_65_1_SIGPIPE_DIR";
    if let Ok(dir) = std::env::var(ENV_DIR) {
        let dir = Path::new(&dir);
        let marker = dir.join("lock.marker");
        let pid_file = dir.join("child.pid");
        let ready = dir.join("ready");
        let write_rc = dir.join("write.rc");
        fs::write(&marker, b"locked").expect("write lock marker");
        let script = format!(
            "trap 'printf \"releasing lock\\n\" >&2; rc=$?; printf \"releasing stdout\\n\"; rc2=$?; echo \"${{rc}}:${{rc2}}\" > {write_rc}; rm -f {marker}; exit 0' TERM; \
             echo $$ > {pid_file}; \
             echo ready > {ready}; \
             while :; do sleep 0.05; done",
            write_rc = write_rc.display(),
            marker = marker.display(),
            pid_file = pid_file.display(),
            ready = ready.display(),
        );
        let mut cmd = shell(&script);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let (mut child, reg) = ChildRegistry::global().spawn(&mut cmd).expect("spawn");
        // Keep stdout/stderr read ends open in this helper process so they close on SIGKILL.
        let _stdout = child.stdout.take();
        let _stderr = child.stderr.take();
        let _ = child.wait();
        drop(reg);
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("lock.marker");
    let write_rc = dir.path().join("write.rc");
    let pid_file = dir.path().join("child.pid");
    let ready = dir.path().join("ready");

    let exe = std::env::current_exe().expect("current_exe");
    let mut helper_cmd = Command::new(exe);
    helper_cmd
        .args([
            "--exact",
            "process::child_registry::tests::ac_m6_65_1_sigpipe_ignored_during_parent_sigkill_teardown",
            "--nocapture",
        ])
        .env(ENV_DIR, dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut helper = kestic_test_support::process::KillOnDrop::spawn(
        &mut helper_cmd,
        "ac_m6_65_1 sigpipe helper",
    );

    wait_until_within(Duration::from_secs(5), "child trap ready", || {
        ready.exists() && marker.exists()
    });
    let child_pid = read_pid(&pid_file);

    let helper_pid = i32::try_from(helper.id())
        .ok()
        .and_then(Pid::from_raw)
        .expect("helper pid");
    kill_process(helper_pid, Signal::KILL).expect("SIGKILL helper");
    let _ = helper.wait();
    drop(helper);

    wait_until_within(Duration::from_secs(5), "child exited after SIGTERM", || {
        !alive(child_pid)
    });
    assert!(
        !marker.exists(),
        "lock marker must be removed by SIGTERM handler instead of dying on SIGPIPE"
    );
    let rcs = fs::read_to_string(&write_rc).expect("write.rc must be written before exit");
    let mut parts = rcs.trim().split(':');
    let stderr_rc: i32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .expect("stderr rc");
    let stdout_rc: i32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .expect("stdout rc");
    assert_ne!(
        stderr_rc, 0,
        "stderr write after parent SIGKILL must hit EPIPE (got rc={stderr_rc})"
    );
    assert_ne!(
        stdout_rc, 0,
        "stdout write after parent SIGKILL must hit EPIPE (got rc={stdout_rc})"
    );
}
