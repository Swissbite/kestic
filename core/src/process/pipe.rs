// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded background readers for child stdout/stderr pipes: captures up to a byte limit while
//! sinking overflow so child processes never stall on a full pipe, and bounds waiting by a
//! deadline when a lingering descendant keeps a pipe open.

use crate::sync::LockUnpoisoned;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Instant;

/// Background reader draining a child pipe up to an optional byte cap.
pub(crate) struct BoundedPipeReader {
    buf: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

impl BoundedPipeReader {
    /// Spawns a background reader that keeps up to `limit` bytes (or all bytes if `None`) and
    /// sinks any remaining output until EOF so the child never stalls on a full pipe.
    pub(crate) fn spawn(pipe: impl Read + Send + 'static, limit: Option<u64>) -> Self {
        Self::spawn_inner(pipe, limit, true)
    }

    /// Spawns a background reader that keeps at most `limit` bytes and immediately closes the pipe
    /// once `limit` bytes have been read (sending `SIGPIPE` on further writes).
    pub(crate) fn spawn_closing_at(pipe: impl Read + Send + 'static, limit: u64) -> Self {
        Self::spawn_inner(pipe, Some(limit), false)
    }

    fn spawn_inner(
        mut pipe: impl Read + Send + 'static,
        limit: Option<u64>,
        sink_overflow: bool,
    ) -> Self {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let shared = Arc::clone(&buf);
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
            if sink_overflow && remaining == Some(0) {
                let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            }
            // The receiver may have already dropped after a drain deadline.
            let _ = tx.send(());
        });
        Self { buf, done }
    }

    /// Spawns a background reader splitting output on `\n`, keeping up to `limit` bytes in the
    /// buffer, invoking `on_line` for each line, and sinking any remaining bytes until EOF.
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
        let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
        thread::spawn(move || {
            for raw in BufReader::new(pipe.by_ref().take(limit))
                .split(b'\n')
                .map_while(Result::ok)
            {
                {
                    let mut guard = shared.lock_unpoisoned();
                    let avail = limit_usize.saturating_sub(guard.len());
                    let take_raw = raw.len().min(avail);
                    guard.extend_from_slice(&raw[..take_raw]);
                    if guard.len() < limit_usize {
                        guard.push(b'\n');
                    }
                }
                on_line(&raw);
            }
            let _ = std::io::copy(&mut pipe, &mut std::io::sink());
            let _ = tx.send(());
        });
        Self { buf, done }
    }

    /// Waits until EOF or `deadline` and returns the collected bytes plus whether the wait timed
    /// out before EOF.
    pub(crate) fn drain_bytes(self, deadline: Instant) -> (Vec<u8>, bool) {
        let timed_out = matches!(
            self.done
                .recv_timeout(deadline.saturating_duration_since(Instant::now())),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        let bytes = self.buf.lock_unpoisoned().clone();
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
        self.buf.lock_unpoisoned().clone()
    }

    /// Waits until EOF without a deadline and returns the collected bytes.
    pub(crate) fn wait_bytes(self) -> Vec<u8> {
        let _ = self.done.recv();
        self.buf.lock_unpoisoned().clone()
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
