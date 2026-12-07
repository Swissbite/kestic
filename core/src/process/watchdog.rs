// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Stopping a child process at a time limit: SIGTERM to the child itself (keeping transport
//! children alive for clean shutdown), SIGKILL to its process group after a grace period. Shared
//! by the connection probes and the key flows.

use crate::sync::LockUnpoisoned;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

/// A child process that the reading thread and the [`Watchdog`] share: it is reaped and signalled
/// only under the lock, so a signal never reaches a process ID that was reaped and reused.
pub(crate) type SharedChild = Arc<Mutex<Child>>;

/// Sends `signal` to `child` unless it has already ended (and been reaped); returns whether it was
/// sent.
pub(crate) fn signal_if_running(child: &SharedChild, signal: fn(u32)) -> bool {
    let mut guard = child.lock_unpoisoned();
    let running = matches!(guard.try_wait(), Ok(None));
    if running {
        signal(guard.id());
    }
    running
}

/// The exit status of `child` if it has ended (reaping it).
pub(crate) fn wait_try(child: &SharedChild) -> Option<std::process::ExitStatus> {
    child.lock_unpoisoned().try_wait().ok().flatten()
}

/// Waits for `child` to end without holding the lock, so the watchdog can still stop it.
pub(crate) fn wait_shared(child: &SharedChild) -> std::io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.lock_unpoisoned().try_wait()? {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Stops a process tree with `SIGTERM` after a time limit, and with `SIGKILL` when it ignores
/// that, unless [`Watchdog::stop`] comes first.
pub(crate) struct Watchdog {
    done: mpsc::Sender<()>,
    /// The time limit has passed.
    fired: Arc<AtomicBool>,
    /// The process was still running at the time limit and was told to stop.
    stopped: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
}

impl Watchdog {
    pub(crate) fn start(child: SharedChild, limit: Duration, grace: Duration) -> Self {
        let (done, done_rx) = mpsc::channel::<()>();
        let fired = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let (fired_flag, stopped_flag) = (Arc::clone(&fired), Arc::clone(&stopped));
        let thread = thread::spawn(move || {
            if done_rx.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout) {
                let signalled = signal_if_running(&child, crate::restic::send_sigterm);
                stopped_flag.store(signalled, Ordering::SeqCst);
                fired_flag.store(true, Ordering::SeqCst);
                // A backend that ignores SIGTERM must not keep the check waiting.
                if signalled && done_rx.recv_timeout(grace) == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    signal_if_running(&child, crate::restic::send_sigkill_to_group);
                }
            }
        });
        Self {
            done,
            fired,
            stopped,
            thread,
        }
    }

    /// Whether the time limit has passed and the process was told to stop.
    pub(crate) fn has_fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }

    /// Stops the watchdog; returns whether it had to stop the process at the time limit.
    pub(crate) fn stop(self) -> bool {
        let _ = self.done.send(());
        let _ = self.thread.join();
        self.stopped.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_test_support::process::{catches_sigterm, is_process_alive};
    use kestic_test_support::wait::wait_until_within;
    use std::fs;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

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
        wait_until_within(Duration::from_secs(5), "child pid file", || {
            fs::read_to_string(&child_pid_file).is_ok_and(|s| s.trim().parse::<u32>().is_ok())
        });
        let child_pid: u32 = fs::read_to_string(&child_pid_file)
            .expect("child pid")
            .trim()
            .parse()
            .expect("parse child pid");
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
        // Within grace period: child must NOT have received SIGTERM.
        thread::sleep(Duration::from_millis(250));
        assert!(
            !child_term.exists() && is_process_alive(child_pid),
            "#485-1b: Watchdog SIGTERM must not signal child process before grace expires"
        );

        let _ = wait_shared(&child).expect("wait after SIGKILL");
        assert!(watchdog.stop(), "#485-1b: watchdog reports timeout");
        wait_until_within(Duration::from_secs(5), "child killed by SIGKILL", || {
            !is_process_alive(child_pid)
        });
    }
}
