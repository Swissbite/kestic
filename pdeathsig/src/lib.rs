// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Configures `PR_SET_PDEATHSIG(SIGTERM)` on child processes before `execve`, with a
//! post-`fork` parent-PID check to close the fork-to-`prctl` race.

use rustix::io::Errno;
use rustix::process::{Pid, Signal, getpid, getppid, set_parent_process_death_signal};
use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// Arms `PR_SET_PDEATHSIG(SIGTERM)` on `cmd` for the current process (`getpid()`).
///
/// Must be called on the thread whose process lifetime matches the child's desired lifetime
/// (in Kestic, `ChildRegistry`'s process-lifetime spawner thread), because Linux delivers
/// `PR_SET_PDEATHSIG` when the *spawning thread* exits.
pub fn arm_sigterm(cmd: &mut Command) {
    arm_sigterm_for_parent(cmd, getpid());
}

/// Arms `PR_SET_PDEATHSIG(SIGTERM)` on `cmd`, verifying after `fork()` that `getppid()` still
/// equals `expected_parent`.
fn arm_sigterm_for_parent(cmd: &mut Command, expected_parent: Pid) {
    // SAFETY: `pre_exec` runs between `fork()` and `execve()` in the child process. The closure
    // calls only async-signal-safe syscalls (`prctl(PR_SET_PDEATHSIG, SIGTERM)` and `getppid()`)
    // and returns allocation-free `io::Error::from_raw_os_error` values on failure.
    unsafe {
        cmd.pre_exec(move || {
            set_parent_process_death_signal(Some(Signal::TERM))
                .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;
            if getppid() != Some(expected_parent) {
                return Err(io::Error::from_raw_os_error(Errno::CHILD.raw_os_error()));
            }
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::process::{Signal, kill_process};
    use std::fs;
    use std::process::Stdio;
    use std::thread;
    use std::time::{Duration, Instant};

    const HELPER_ENV: &str = "KESTIC_PDEATHSIG_TEST_CHILD_LOG";

    fn wait_until(timeout: Duration, cond: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        cond()
    }

    /// AC-M6-65-1 (a): when the parent process is killed with `SIGKILL`, a child armed with
    /// `arm_sigterm` receives `SIGTERM`.
    #[test]
    fn ac_m6_65_1_a_parent_sigkill_sends_sigterm_to_child() {
        if let Ok(log_path) = std::env::var(HELPER_ENV) {
            let pid_path = format!("{log_path}.pid");
            let script = format!(
                "trap 'echo SIGTERM > {log_path}; exit 0' TERM; echo $$ > {pid_path}; while :; do sleep 0.05; done",
            );
            let mut cmd = Command::new("sh");
            cmd.args(["-c", &script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            arm_sigterm(&mut cmd);
            let mut child = cmd.spawn().expect("spawn grandchild");
            let _ = child.wait();
            return;
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let log_path = dir.path().join("sig.log");
        let pid_path = dir.path().join("sig.log.pid");
        let exe = std::env::current_exe().expect("current_exe");

        let mut helper = Command::new(exe)
            .args([
                "--exact",
                "tests::ac_m6_65_1_a_parent_sigkill_sends_sigterm_to_child",
                "--nocapture",
            ])
            .env(HELPER_ENV, &log_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn helper");

        assert!(
            wait_until(Duration::from_secs(5), || pid_path.exists()),
            "grandchild pid file did not appear"
        );
        let child_pid = i32::try_from(helper.id())
            .ok()
            .and_then(Pid::from_raw)
            .expect("helper pid");
        kill_process(child_pid, Signal::KILL).expect("SIGKILL helper");
        let _ = helper.wait();

        assert!(
            wait_until(Duration::from_secs(5), || {
                fs::read_to_string(&log_path)
                    .is_ok_and(|s| s.lines().any(|l| l.trim() == "SIGTERM"))
            }),
            "grandchild did not receive SIGTERM on parent SIGKILL"
        );
    }

    /// AC-M6-65-1 (c): if `getppid()` does not match `expected_parent` after `fork()`,
    /// `pre_exec` aborts before `execve` without running the target binary.
    #[test]
    fn ac_m6_65_1_c_mismatched_parent_pid_aborts_before_execve() {
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("ran");
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("touch {}", marker.display())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let stale_parent = Pid::from_raw(1).expect("pid 1");
        assert_ne!(Some(stale_parent), getppid());
        arm_sigterm_for_parent(&mut cmd, stale_parent);

        let err = cmd.spawn().expect_err("spawn must fail before execve");
        assert_eq!(
            err.raw_os_error(),
            Some(Errno::CHILD.raw_os_error()),
            "expected ECHILD from pre_exec race guard: {err}"
        );
        assert!(!marker.exists(), "target command must not have executed");
    }
}
