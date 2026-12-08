// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Stopping a child process at a time limit: SIGTERM to the child itself (keeping transport
//! children alive for clean shutdown), SIGKILL to its process group after a grace period. Shared
//! by the connection probes and the key flows.

use crate::process::child_registry::{descendants_with_start_times, kill_recorded_descendants};
use crate::sync::LockUnpoisoned;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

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

/// Snapshots `child`'s descendants (and process-group members) with start times before checking
/// whether `child` is still running, and sends `signal` if it is. Taking the snapshot before
/// `try_wait()` captures both separate-PGID descendants before `SIGTERM` and same-PGID children
/// of an unreaped zombie before the kernel can recycle the PID/PGID.
pub(crate) fn snapshot_and_signal_if_running(
    child: &SharedChild,
    signal: fn(u32),
) -> (bool, Vec<(u32, u64)>) {
    let mut guard = child.lock_unpoisoned();
    let pid = guard.id();
    let below = descendants_with_start_times(pid);
    let running = matches!(guard.try_wait(), Ok(None));
    if running {
        signal(pid);
    }
    (running, below)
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

enum WatchdogSignal {
    Stop,
    TriggerNow,
}

/// Handle allowing another thread (such as a bounded pipe reader) to trigger the [`Watchdog`]
/// before its timeout expires without reporting a timeout.
#[derive(Clone)]
pub(crate) struct WatchdogTrigger {
    done: mpsc::Sender<WatchdogSignal>,
}

impl WatchdogTrigger {
    /// Signals the watched process to stop now; safe to call multiple times or after exit.
    pub(crate) fn trigger_now(&self) {
        let _ = self.done.send(WatchdogSignal::TriggerNow);
    }
}

/// Stops a process tree with `SIGTERM` after a time limit, and with `SIGKILL` when it ignores
/// that, unless [`Watchdog::stop`] comes first.
pub(crate) struct Watchdog {
    done: mpsc::Sender<WatchdogSignal>,
    /// The time limit or an early stop trigger has fired.
    fired: Arc<AtomicBool>,
    /// The process was still running at the time limit and was told to stop.
    stopped: Arc<AtomicBool>,
    /// Descendants recorded right before `SIGTERM` (killed on grace expiry or stop after timeout).
    below: Arc<Mutex<Vec<(u32, u64)>>>,
    pgid: u32,
    thread: thread::JoinHandle<()>,
}

fn wait_for_stop_within(done_rx: &mpsc::Receiver<WatchdogSignal>, grace: Duration) -> bool {
    let grace_deadline = Instant::now() + grace;
    loop {
        let remaining = grace_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        match done_rx.recv_timeout(remaining) {
            Ok(WatchdogSignal::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return true,
            Ok(WatchdogSignal::TriggerNow) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => return false,
        }
    }
}

impl Watchdog {
    /// Starts watching `child` (which must lead its own process group, `process_group(0)`).
    pub(crate) fn start(child: SharedChild, limit: Duration, grace: Duration) -> Self {
        let (done, done_rx) = mpsc::channel::<WatchdogSignal>();
        let fired = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let below = Arc::new(Mutex::new(Vec::new()));
        let pgid = child.lock_unpoisoned().id();
        let (fired_flag, stopped_flag, below_ref) =
            (Arc::clone(&fired), Arc::clone(&stopped), Arc::clone(&below));
        let thread = thread::spawn(move || {
            let is_timeout = match done_rx.recv_timeout(limit) {
                Ok(WatchdogSignal::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(WatchdogSignal::TriggerNow) => false,
                Err(mpsc::RecvTimeoutError::Timeout) => true,
            };
            let (signalled, snap) =
                snapshot_and_signal_if_running(&child, crate::restic::send_sigterm);
            below_ref.lock_unpoisoned().extend(snap.iter().copied());
            stopped_flag.store(is_timeout && signalled, Ordering::SeqCst);
            if !signalled {
                // The leader already ended before `limit`, yet the caller is still waiting
                // (e.g. a child holds a pipe open): kill recorded descendants and any live
                // process-group members right away.
                kill_recorded_descendants(&snap);
                crate::restic::send_sigkill_to_live_process_group(pgid);
            }
            fired_flag.store(true, Ordering::SeqCst);
            // A backend that ignores SIGTERM, or a child (same or separate PGID) that keeps a
            // pipe open after the leader exited on SIGTERM, must not keep the caller waiting.
            if signalled && !wait_for_stop_within(&done_rx, grace) {
                kill_recorded_descendants(&snap);
                if !signal_if_running(&child, crate::restic::send_sigkill_to_group) {
                    crate::restic::send_sigkill_to_live_process_group(pgid);
                }
            }
        });
        Self {
            done,
            fired,
            stopped,
            below,
            pgid,
            thread,
        }
    }

    /// Returns a handle that triggers this watchdog immediately from another thread.
    pub(crate) fn trigger_handle(&self) -> WatchdogTrigger {
        WatchdogTrigger {
            done: self.done.clone(),
        }
    }

    /// Whether the time limit has passed and the process was told to stop.
    pub(crate) fn has_fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }

    /// Stops the watchdog; returns whether it had to stop the process at the time limit.
    /// When the watchdog fired, also kills any surviving descendants recorded at `SIGTERM`
    /// and any live members of the process group.
    pub(crate) fn stop(self) -> bool {
        let _ = self.done.send(WatchdogSignal::Stop);
        let _ = self.thread.join();
        if self.fired.load(Ordering::SeqCst) {
            let below = self.below.lock_unpoisoned().clone();
            kill_recorded_descendants(&below);
            crate::restic::send_sigkill_to_live_process_group(self.pgid);
        }
        self.stopped.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests;
