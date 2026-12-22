// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Configures `PR_SET_PDEATHSIG(SIGTERM)` on child processes before `execve`, with a
//! post-`fork` parent-PID check to close the fork-to-`prctl` race.

use rustix::io::{Errno, FdFlags, fcntl_setfd};
use rustix::process::{Pid, Signal, getpid, getppid, set_parent_process_death_signal};
use std::ffi::c_int;
use std::io;
use std::os::fd::{BorrowedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::Command;

/// Linux `SIG_IGN` disposition passed to `signal(2)`.
const SIG_IGN: usize = 1;
/// Linux `SIG_ERR` sentinel returned by `signal(2)`.
const SIG_ERR: usize = usize::MAX;

// SAFETY: `signal(2)` is a standard POSIX libc symbol. The sole call site below lives inside
// `CommandExt::pre_exec` and passes only `SIGPIPE` and `SIG_IGN`, which is async-signal-safe
// and performs no allocation.
unsafe extern "C" {
    fn signal(signum: c_int, handler: usize) -> usize;
}

/// Arms `PR_SET_PDEATHSIG(SIGTERM)` on `cmd` for the current process (`getpid()`), and sets
/// `SIGPIPE` to `SIG_IGN` so children receive `EPIPE` rather than dying on `SIGPIPE` if the
/// parent closes pipes before delivering `SIGTERM`.
///
/// Must be called on the thread whose process lifetime matches the child's desired lifetime
/// (in Kestic, `ChildRegistry`'s process-lifetime spawner thread), because Linux delivers
/// `PR_SET_PDEATHSIG` when the *spawning thread* exits.
pub fn arm_sigterm(cmd: &mut Command) {
    arm_sigterm_for_parent(cmd, getpid(), &[]);
}

/// Like [`arm_sigterm`], and clears `FD_CLOEXEC` on `keepalive_fds` inside the forked child so
/// those descriptors stay open across `execve` while remaining `FD_CLOEXEC` in the parent.
///
/// Used for `restic` children so a child-owned copy of its `stdout`/`stderr` pipe read ends stays
/// open if the parent is `SIGKILL`ed, preventing Go's runtime from killing `restic` with `SIGPIPE`
/// on `EPIPE` before `SIGTERM` cleanup releases repository locks.
///
/// Callers must keep every descriptor in `keepalive_fds` open until `cmd.spawn()` returns.
pub fn arm_sigterm_with_keepalive_fds(cmd: &mut Command, keepalive_fds: &[RawFd]) {
    arm_sigterm_for_parent(cmd, getpid(), keepalive_fds);
}

/// Arms `PR_SET_PDEATHSIG(SIGTERM)` on `cmd`, verifying after `fork()` that `getppid()` still
/// equals `expected_parent`, sets `SIGPIPE` to `SIG_IGN`, then clears `FD_CLOEXEC` on
/// `keepalive_fds` in the child.
fn arm_sigterm_for_parent(cmd: &mut Command, expected_parent: Pid, keepalive_fds: &[RawFd]) {
    let keepalive_fds: Vec<RawFd> = keepalive_fds.to_vec();
    // SAFETY: `pre_exec` runs between `fork()` and `execve()` in the child process. The closure
    // calls only async-signal-safe syscalls (`prctl(PR_SET_PDEATHSIG, SIGTERM)`, `getppid()`,
    // `signal(SIGPIPE, SIG_IGN)`, and `fcntl(fd, F_SETFD, 0)`) and returns allocation-free
    // `io::Error::from_raw_os_error` / `io::Error::last_os_error` values on failure.
    unsafe {
        cmd.pre_exec(move || {
            set_parent_process_death_signal(Some(Signal::TERM))
                .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;
            if getppid() != Some(expected_parent) {
                return Err(io::Error::from_raw_os_error(Errno::CHILD.raw_os_error()));
            }
            // SAFETY: `signal(SIGPIPE, SIG_IGN)` is async-signal-safe and allocation-free;
            // ignoring `SIGPIPE` survives `execve` so children get `EPIPE` instead of dying on
            // `SIGPIPE` when Linux closes pipes (`exit_files`) before delivering
            // `PR_SET_PDEATHSIG` (`exit_notify`).
            if signal(Signal::PIPE.as_raw(), SIG_IGN) == SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            for &fd in &keepalive_fds {
                // SAFETY: `keepalive_fds` remain open in the caller across the synchronous
                // `spawn()`; clearing `FD_CLOEXEC` only affects the forked child via
                // async-signal-safe `fcntl`.
                fcntl_setfd(BorrowedFd::borrow_raw(fd), FdFlags::empty())
                    .map_err(|err| io::Error::from_raw_os_error(err.raw_os_error()))?;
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
        arm_sigterm_for_parent(&mut cmd, stale_parent, &[]);

        let err = cmd.spawn().expect_err("spawn must fail before execve");
        assert_eq!(
            err.raw_os_error(),
            Some(Errno::CHILD.raw_os_error()),
            "expected ECHILD from pre_exec race guard: {err}"
        );
        assert!(!marker.exists(), "target command must not have executed");
    }

    /// AC-M6-65-1 (a): `pre_exec` sets `SIGPIPE` to `SIG_IGN` so children receive `EPIPE` instead
    /// of dying on `SIGPIPE` if pipes close before `PR_SET_PDEATHSIG(SIGTERM)` is delivered.
    #[test]
    fn ac_m6_65_1_pre_exec_sets_sigpipe_to_sig_ign() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "cat /proc/self/status"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        arm_sigterm(&mut cmd);

        let out = cmd.output().expect("run sh");
        assert!(out.status.success(), "sh failed: {out:?}");
        let status = String::from_utf8_lossy(&out.stdout);
        let sig_ign_hex = status
            .lines()
            .find_map(|l| l.strip_prefix("SigIgn:"))
            .map(str::trim)
            .expect("SigIgn line in /proc/self/status");
        let sig_ign = u64::from_str_radix(sig_ign_hex, 16).expect("parse SigIgn hex");
        let sigpipe_bit = 1u64 << (Signal::PIPE.as_raw() - 1);
        assert_ne!(
            sig_ign & sigpipe_bit,
            0,
            "SIGPIPE (bit {sigpipe_bit:#x}) must be ignored in SigIgn={sig_ign:#x}"
        );
    }

    /// AC-M6-65-1 (a): `arm_sigterm_with_keepalive_fds` keeps passed descriptors open across
    /// `execve` in the child while leaving `FD_CLOEXEC` set in the parent.
    #[test]
    fn ac_m6_65_1_keepalive_fds_survive_exec_while_parent_stays_cloexec() {
        use rustix::io::fcntl_getfd;
        use std::os::fd::AsRawFd;

        let (reader, _writer) = std::io::pipe().expect("pipe");
        let raw_fd = reader.as_raw_fd();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("test -e /proc/self/fd/{raw_fd}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        arm_sigterm_with_keepalive_fds(&mut cmd, &[raw_fd]);

        let status = cmd.status().expect("run sh");
        assert!(
            status.success(),
            "keepalive fd {raw_fd} must remain open in child after execve"
        );
        let flags = fcntl_getfd(&reader).expect("fcntl_getfd in parent");
        assert!(
            flags.contains(FdFlags::CLOEXEC),
            "parent keepalive fd {raw_fd} must keep FD_CLOEXEC set (got {flags:?})"
        );
    }
}
