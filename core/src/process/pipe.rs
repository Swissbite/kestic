// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded background readers for child stdout/stderr pipes: captures up to a byte limit while
//! sinking overflow so child processes never stall on a full pipe, and bounds waiting by a
//! deadline when a lingering descendant keeps a pipe open.

use crate::sync::LockUnpoisoned;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Instant;

/// Background reader draining a child pipe up to an optional byte cap.
pub(crate) struct BoundedPipeReader {
    buf: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
    hit_limit: Arc<AtomicBool>,
}

impl BoundedPipeReader {
    /// Spawns a background reader that keeps up to `limit` bytes (or all bytes if `None`) and
    /// sinks any remaining output until EOF so the child never stalls on a full pipe.
    pub(crate) fn spawn(pipe: impl Read + Send + 'static, limit: Option<u64>) -> Self {
        Self::spawn_inner::<fn()>(pipe, limit, true, None)
    }

    /// Spawns a background reader that keeps at most `limit` bytes, immediately closes the pipe
    /// once `limit` bytes have been read, and invokes `on_limit` so the caller can stop the child.
    pub(crate) fn spawn_closing_at_with<F>(
        pipe: impl Read + Send + 'static,
        limit: u64,
        on_limit: F,
    ) -> Self
    where
        F: FnOnce() + Send + 'static,
    {
        Self::spawn_inner(pipe, Some(limit), false, Some(on_limit))
    }

    fn spawn_inner<F>(
        mut pipe: impl Read + Send + 'static,
        limit: Option<u64>,
        sink_overflow: bool,
        on_limit: Option<F>,
    ) -> Self
    where
        F: FnOnce() + Send + 'static,
    {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let shared = Arc::clone(&buf);
        let hit_limit = Arc::new(AtomicBool::new(false));
        let hit_limit_flag = Arc::clone(&hit_limit);
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            let mut remaining = limit;
            loop {
                let max_read = remaining
                    .and_then(|r| usize::try_from(r).ok())
                    .map_or(chunk.len(), |r| r.min(chunk.len()));
                if max_read == 0 {
                    break;
                }
                let n = match pipe.read(&mut chunk[..max_read]) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                shared.lock_unpoisoned().extend_from_slice(&chunk[..n]);
                if let Some(r) = &mut remaining {
                    *r = r.saturating_sub(u64::try_from(n).unwrap_or(u64::MAX));
                }
            }
            let capped = remaining == Some(0);
            if capped {
                // Record the cap before closing `pipe` or waking `done` so the caller never races
                // against an EPIPE child exit.
                hit_limit_flag.store(true, Ordering::SeqCst);
            }
            if sink_overflow && capped {
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            } else {
                drop(pipe);
            }
            // The receiver may have already dropped after a drain deadline.
            let _ = tx.send(());
            if !sink_overflow
                && capped
                && let Some(cb) = on_limit
            {
                cb();
            }
        });
        Self {
            buf,
            done,
            hit_limit,
        }
    }

    /// Spawns a background reader splitting output on `\n`, keeping up to `limit` bytes in the
    /// buffer immediately as chunks arrive, invoking `on_line` for each line, and sinking any
    /// remaining bytes until EOF.
    pub(crate) fn spawn_lines_with<F>(
        mut pipe: impl Read + Send + 'static,
        limit: u64,
        mut on_line: F,
    ) -> Self
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let shared = Arc::clone(&buf);
        let hit_limit = Arc::new(AtomicBool::new(false));
        let hit_limit_flag = Arc::clone(&hit_limit);
        let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            let mut remaining = limit;
            let mut pending_line = Vec::new();
            while remaining > 0 {
                let max_read = usize::try_from(remaining)
                    .unwrap_or(usize::MAX)
                    .min(chunk.len());
                let n = match pipe.read(&mut chunk[..max_read]) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                {
                    let mut guard = shared.lock_unpoisoned();
                    let avail = limit_usize.saturating_sub(guard.len());
                    let take = n.min(avail);
                    guard.extend_from_slice(&chunk[..take]);
                }
                let mut rest = &chunk[..n];
                while let Some(nl) = rest.iter().position(|&b| b == b'\n') {
                    pending_line.extend_from_slice(&rest[..nl]);
                    on_line(&pending_line);
                    pending_line.clear();
                    rest = &rest[nl + 1..];
                }
                pending_line.extend_from_slice(rest);
                remaining = remaining.saturating_sub(u64::try_from(n).unwrap_or(u64::MAX));
            }
            if !pending_line.is_empty() {
                on_line(&pending_line);
            }
            let overflow = std::io::copy(&mut pipe, &mut std::io::sink()).unwrap_or(0);
            if overflow > 0 || (limit > 0 && remaining == 0) {
                hit_limit_flag.store(true, Ordering::SeqCst);
            }
            let _ = tx.send(());
        });
        Self {
            buf,
            done,
            hit_limit,
        }
    }

    /// Whether reading reached the configured byte cap.
    pub(crate) fn hit_limit(&self) -> bool {
        self.hit_limit.load(Ordering::SeqCst)
    }

    /// Waits until EOF or `deadline` and returns the collected bytes plus whether the wait timed
    /// out before EOF.
    pub(crate) fn drain_bytes(self, deadline: Instant) -> (Vec<u8>, bool) {
        let timed_out = matches!(
            self.done
                .recv_timeout(deadline.saturating_duration_since(Instant::now())),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        let bytes = std::mem::take(&mut *self.buf.lock_unpoisoned());
        (bytes, timed_out)
    }

    /// Waits until EOF or `deadline` and returns the collected output decoded with lossy UTF-8.
    pub(crate) fn drain_utf8_lossy(self, deadline: Instant) -> String {
        let (bytes, _) = self.drain_bytes(deadline);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Returns whatever bytes were already collected without waiting for EOF.
    pub(crate) fn try_take_bytes(self) -> Vec<u8> {
        let _ = self.done.try_recv();
        std::mem::take(&mut *self.buf.lock_unpoisoned())
    }

    /// Waits until EOF without a deadline and returns the collected bytes.
    pub(crate) fn wait_bytes(self) -> Vec<u8> {
        let _ = self.done.recv();
        std::mem::take(&mut *self.buf.lock_unpoisoned())
    }
}

/// Spawns a background reader that yields `\n`-delimited byte lines up to `limit` bytes over a
/// channel, then sinks any overflow until EOF.
pub(crate) fn spawn_line_reader(
    mut pipe: impl Read + Send + 'static,
    limit: u64,
) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        // Lines are read as bytes so non-UTF-8 lines never abort reading early.
        for raw in BufReader::new(pipe.by_ref().take(limit))
            .split(b'\n')
            .map_while(Result::ok)
        {
            if tx.send(raw).is_err() {
                break;
            }
        }
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
    });
    rx
}

#[cfg(test)]
mod tests;
