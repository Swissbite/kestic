// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every child process Kestic starts (restic and the short helper programs), so the daemon can
//! stop them all when it ends: after [`ChildRegistry::close`] no child starts any more and each
//! running one gets `SIGTERM` once; [`ChildRegistry::kill_remaining`] ends the rest together with
//! every process they started.

use crate::sync::LockUnpoisoned;
use rustix::process::{Pid, Signal, getpid, kill_process};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;

/// The error of a start refused after [`ChildRegistry::close`].
const STOPPING_MESSAGE: &str = "Kestic is stopping; no new process starts";

/// The child processes of this process that have not been reaped yet.
#[derive(Debug, Default)]
pub struct ChildRegistry {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    closed: bool,
    /// Set by the `SIGTERM` handler: from that moment on nothing starts, even before the daemon
    /// calls [`ChildRegistry::close`].
    stop_flag: Option<Arc<AtomicBool>>,
    /// The processes below the live children when [`ChildRegistry::close`] ran, with their start
    /// time: a child that ends leaves them to another parent, but they may still hold its output.
    below: Vec<(u32, u64)>,
    /// Each live child, whether it got `SIGTERM` from Kestic already, and any descendants
    /// recorded before `SIGTERM` (so a `setsid` child reparented after early exit is still killed).
    live: HashMap<u32, LiveChild>,
}

#[derive(Debug, Default)]
struct LiveChild {
    signalled: bool,
    below: Vec<(u32, u64)>,
}

/// Keeps a child in the registry until it is dropped; drop it once the child is reaped.
#[derive(Debug)]
pub(super) struct Registration<'a> {
    registry: &'a ChildRegistry,
    pid: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.registry.inner.lock_unpoisoned().live.remove(&self.pid);
    }
}

struct SpawnRequest {
    cmd: Command,
    keepalive_fds: Vec<OwnedFd>,
    reply: mpsc::SyncSender<(Command, io::Result<Child>)>,
}

/// Process-lifetime spawner thread so `PR_SET_PDEATHSIG` binds to a thread that never exits
/// before the process itself, even when callers spawn from short-lived worker threads.
fn spawner() -> io::Result<&'static mpsc::Sender<SpawnRequest>> {
    static SPAWNER: OnceLock<Result<mpsc::Sender<SpawnRequest>, String>> = OnceLock::new();
    let res = SPAWNER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<SpawnRequest>();
        thread::Builder::new()
            .name("kestic-spawner".into())
            .spawn(move || {
                while let Ok(mut req) = rx.recv() {
                    kestic_pdeathsig::arm_sigterm_with_keepalive_fds(
                        &mut req.cmd,
                        req.keepalive_fds,
                    );
                    let result = req.cmd.spawn();
                    let _ = req.reply.send((req.cmd, result));
                }
            })
            .map(|_| tx)
            .map_err(|err| err.to_string())
    });
    res.as_ref().map_err(|msg| io::Error::other(msg.as_str()))
}

/// Sends `cmd` to the spawner thread and restores `*cmd` even if sending or spawning fails.
#[cfg(test)]
fn send_spawn_request(tx: &mpsc::Sender<SpawnRequest>, cmd: &mut Command) -> io::Result<Child> {
    send_spawn_request_with_keepalive(tx, cmd, Vec::new())
}

fn send_spawn_request_with_keepalive(
    tx: &mpsc::Sender<SpawnRequest>,
    cmd: &mut Command,
    keepalive_fds: Vec<OwnedFd>,
) -> io::Result<Child> {
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    let owned = std::mem::replace(cmd, Command::new(""));
    match tx.send(SpawnRequest {
        cmd: owned,
        keepalive_fds,
        reply: reply_tx,
    }) {
        Ok(()) => {}
        Err(send_err) => {
            *cmd = send_err.0.cmd;
            return Err(io::Error::other("spawner thread stopped"));
        }
    }
    let (returned_cmd, result) = reply_rx
        .recv()
        .map_err(|_| io::Error::other("spawner thread dropped reply"))?;
    *cmd = returned_cmd;
    result
}

impl ChildRegistry {
    fn new() -> Self {
        Self::default()
    }

    /// The registry of this process.
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<ChildRegistry> = OnceLock::new();
        GLOBAL.get_or_init(Self::new)
    }

    /// Starts `cmd` on the process-lifetime spawner thread and registers the child, or refuses
    /// once the registry is closed. The start happens under the registry's lock, so no child can
    /// start after [`Self::close`] has signalled the others.
    pub(super) fn spawn(&self, cmd: &mut Command) -> io::Result<(Child, Registration<'_>)> {
        self.spawn_with_keepalive_fds(cmd, Vec::new())
    }

    /// Like [`Self::spawn`], keeping `keepalive_fds` open across `execve` in the child while
    /// leaving `FD_CLOEXEC` set in the parent.
    pub(super) fn spawn_with_keepalive_fds(
        &self,
        cmd: &mut Command,
        keepalive_fds: Vec<OwnedFd>,
    ) -> io::Result<(Child, Registration<'_>)> {
        let mut inner = self.inner.lock_unpoisoned();
        if inner.closed
            || inner
                .stop_flag
                .as_ref()
                .is_some_and(|f| f.load(Ordering::SeqCst))
        {
            return Err(io::Error::other(STOPPING_MESSAGE));
        }
        let tx = spawner()?;
        let child = send_spawn_request_with_keepalive(tx, cmd, keepalive_fds)?;
        let pid = child.id();
        inner.live.insert(pid, LiveChild::default());
        Ok((
            child,
            Registration {
                registry: self,
                pid,
            },
        ))
    }

    /// Sends `SIGTERM` to the live child `pid` only, at most once per child; returns whether it
    /// sent one. Keeping its children (`ssh`, `rclone`) alive lets restic remove its repository
    /// lock cleanly. A child that is no longer registered has been reaped, and its number may
    /// belong to another process by now, so it gets nothing.
    pub(crate) fn terminate(&self, pid: u32) -> bool {
        {
            let mut inner = self.inner.lock_unpoisoned();
            match inner.live.get_mut(&pid) {
                Some(entry) if !entry.signalled => entry.signalled = true,
                _ => return false,
            }
        }
        let below = descendants_with_start_times(pid);
        if !below.is_empty()
            && let Some(entry) = self.inner.lock_unpoisoned().live.get_mut(&pid)
        {
            entry.below = below;
        }
        crate::restic::send_sigterm(pid);
        true
    }

    /// Refuses every start once `flag` is set (the flag of the `SIGTERM` handler).
    pub fn stop_on(&self, flag: Arc<AtomicBool>) {
        self.inner.lock_unpoisoned().stop_flag = Some(flag);
    }

    /// Refuses every later start and sends `SIGTERM` to each live child that has not had one.
    pub fn close(&self) {
        self.inner.lock_unpoisoned().closed = true;
        // Read `/proc` after closing, so no newly spawned child is omitted from `below`.
        let (ppids, pgrps) = proc_snapshot();
        let own = u32::try_from(getpid().as_raw_nonzero().get()).unwrap_or(0);
        let pids: Vec<u32> = {
            let mut inner = self.inner.lock_unpoisoned();
            let mut below: Vec<(u32, u64)> = inner
                .live
                .values()
                .flat_map(|entry| entry.below.iter().copied())
                .collect();
            for &root in inner.live.keys() {
                let mut kids = descendants(root, &ppids);
                if ppids.get(&root) == Some(&own) && pgrps.get(&root) == Some(&root) {
                    kids.extend(group_members(root, &pgrps));
                }
                below.extend(
                    kids.into_iter()
                        .filter_map(|pid| start_time(pid).map(|start| (pid, start))),
                );
            }
            below.sort_unstable();
            below.dedup();
            inner.below = below;
            inner
                .live
                .iter_mut()
                .filter(|(_, entry)| !entry.signalled)
                .map(|(pid, entry)| {
                    entry.signalled = true;
                    *pid
                })
                .collect()
        };
        for pid in pids {
            crate::restic::send_sigterm(pid);
        }
    }

    /// Whether [`Self::close`] has run.
    #[cfg(test)]
    fn is_closed(&self) -> bool {
        self.inner.lock_unpoisoned().closed
    }

    /// The number of children that have not been reaped yet.
    pub fn live_count(&self) -> usize {
        self.inner.lock_unpoisoned().live.len()
    }

    /// Sends `SIGKILL` to every live child that is still a child of this process, to all
    /// processes below it, and to the processes that were below the children at [`Self::close`]
    /// and still run (same start time, so not a reused number); returns how many got it. The
    /// tree is read before anything is killed, because the descendants of a killed process move
    /// to another parent.
    pub fn kill_remaining(&self) -> usize {
        let (roots, below): (Vec<u32>, Vec<(u32, u64)>) = {
            let inner = self.inner.lock_unpoisoned();
            let mut recorded = inner.below.clone();
            for entry in inner.live.values() {
                recorded.extend(entry.below.iter().copied());
            }
            (inner.live.keys().copied().collect(), recorded)
        };
        let (ppids, pgrps) = proc_snapshot();
        let own = u32::try_from(getpid().as_raw_nonzero().get()).unwrap_or(0);
        let mut targets: Vec<u32> = below
            .into_iter()
            .filter(|(pid, start)| start_time(*pid) == Some(*start))
            .map(|(pid, _)| pid)
            .collect();
        for root in roots {
            if ppids.get(&root) == Some(&own) {
                targets.extend(descendants(root, &ppids));
                if pgrps.get(&root) == Some(&root) {
                    targets.extend(group_members(root, &pgrps));
                }
                targets.push(root);
            }
        }
        targets.sort_unstable();
        targets.dedup();
        targets
            .into_iter()
            .filter(|pid| send(*pid, Signal::KILL))
            .count()
    }
}

/// Every process below `root` in `table` (pid → parent pid), deepest last.
pub(crate) fn descendants(root: u32, table: &HashMap<u32, u32>) -> Vec<u32> {
    let mut found = Vec::new();
    let mut seen = HashSet::from([root]);
    let mut queue = vec![root];
    while let Some(parent) = queue.pop() {
        for (pid, ppid) in table {
            if *ppid == parent && seen.insert(*pid) {
                found.push(*pid);
                queue.push(*pid);
            }
        }
    }
    found
}

/// Every process other than `pgid` whose process group ID is `pgid`.
pub(crate) fn group_members(pgid: u32, pgrps: &HashMap<u32, u32>) -> Vec<u32> {
    pgrps
        .iter()
        .filter(|(pid, group)| **group == pgid && **pid != pgid)
        .map(|(pid, _)| *pid)
        .collect()
}

/// Descendants and (when `root` leads its own process group) same-PGID members of `root`,
/// paired with their `/proc/<pid>/stat` start times so PID reuse cannot cause a wrong kill.
pub(crate) fn descendants_with_start_times(root: u32) -> Vec<(u32, u64)> {
    let (ppids, pgrps) = proc_snapshot();
    let mut pids = descendants(root, &ppids);
    if pgrps.get(&root) == Some(&root) {
        pids.extend(group_members(root, &pgrps));
    }
    pids.sort_unstable();
    pids.dedup();
    pids.into_iter()
        .filter_map(|pid| start_time(pid).map(|start| (pid, start)))
        .collect()
}

/// Sends `SIGKILL` to each recorded `(pid, start_time)` that still matches its original start time.
pub(crate) fn kill_recorded_descendants(below: &[(u32, u64)]) {
    for &(pid, start) in below {
        if start_time(pid) == Some(start) {
            let _ = send(pid, Signal::KILL);
        }
    }
}

/// The parent of every process in `/proc` (pid → parent pid).
pub(crate) fn process_table() -> HashMap<u32, u32> {
    proc_snapshot().0
}

/// `(pid → ppid, pid → pgrp)` for every readable process in `/proc`.
pub(crate) fn proc_snapshot() -> (HashMap<u32, u32>, HashMap<u32, u32>) {
    let mut ppids = HashMap::new();
    let mut pgrps = HashMap::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return (ppids, pgrps);
    };
    for entry in entries.map_while(Result::ok) {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if let Some((ppid, pgrp)) = fs::read_to_string(entry.path().join("stat"))
            .ok()
            .and_then(|stat| parent_and_pgrp_of_stat(&stat))
        {
            ppids.insert(pid, ppid);
            pgrps.insert(pid, pgrp);
        }
    }
    (ppids, pgrps)
}

/// The parent pid and process group id in a `/proc/<pid>/stat` line. The program name in
/// parentheses may hold spaces and parentheses itself, so the fields count from the last `)`.
fn parent_and_pgrp_of_stat(stat: &str) -> Option<(u32, u32)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    let ppid = fields.nth(1)?.parse().ok()?;
    let pgrp = fields.next()?.parse().ok()?;
    Some((ppid, pgrp))
}

#[cfg(test)]
fn parent_of_stat(stat: &str) -> Option<u32> {
    parent_and_pgrp_of_stat(stat).map(|(ppid, _)| ppid)
}

/// When process `pid` started (clock ticks since boot), from `/proc/<pid>/stat`.
fn start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

fn send(pid: u32, signal: Signal) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .is_some_and(|pid| kill_process(pid, signal).is_ok())
}

#[cfg(test)]
mod tests;
