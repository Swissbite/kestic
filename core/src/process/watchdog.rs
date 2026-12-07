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
    /// Starts watching `child` (which must lead its own process group, `process_group(0)`).
    pub(crate) fn start(child: SharedChild, limit: Duration, grace: Duration) -> Self {
        let (done, done_rx) = mpsc::channel::<()>();
        let fired = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let pgid = child.lock_unpoisoned().id();
        let (fired_flag, stopped_flag) = (Arc::clone(&fired), Arc::clone(&stopped));
        let thread = thread::spawn(move || {
            if done_rx.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout) {
                let signalled = signal_if_running(&child, crate::restic::send_sigterm);
                stopped_flag.store(signalled, Ordering::SeqCst);
                if !signalled {
                    // The leader already ended before `limit`, yet the caller is still waiting
                    // (e.g. a process-group member holds a pipe open): kill its group right away.
                    crate::restic::send_sigkill_to_process_group(pgid);
                }
                fired_flag.store(true, Ordering::SeqCst);
                // A backend that ignores SIGTERM, or a child in its process group that keeps a
                // pipe open after the leader exited on SIGTERM, must not keep the caller waiting.
                if signalled
                    && done_rx.recv_timeout(grace) == Err(mpsc::RecvTimeoutError::Timeout)
                    && !signal_if_running(&child, crate::restic::send_sigkill_to_group)
                {
                    crate::restic::send_sigkill_to_process_group(pgid);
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
mod tests;
