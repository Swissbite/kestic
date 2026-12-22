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
    use std::process::Stdio;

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
