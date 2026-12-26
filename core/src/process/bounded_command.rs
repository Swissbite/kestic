// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs a short helper program (`ssh -G`, `ssh-keygen`, `ssh-keyscan`, `gpgv`, `restic version`)
//! with a time limit and at most [`OUTPUT_LIMIT`] bytes of each output.

use crate::process::child_registry::ChildRegistry;
use crate::process::pipe::BoundedPipeReader;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// The most bytes kept of stdout and of stderr.
pub(crate) const OUTPUT_LIMIT: u64 = 1 << 20;

/// Runs `cmd` with stdout and stderr captured and kills it after `limit`.
pub(crate) fn output_within(cmd: Command, limit: Duration) -> std::io::Result<Output> {
    output_with_stdin(cmd, limit, None)
}

/// [`output_within`] that writes `stdin` to the program's stdin (empty without it). The program
/// gets a process group of its own, and the whole group ends at the time limit: commands it
/// started (ssh's `Match exec`, a wrapper's background process) do not outlive it.
pub(crate) fn output_with_stdin(
    mut cmd: Command,
    limit: Duration,
    stdin: Option<&[u8]>,
) -> std::io::Result<Output> {
    cmd.process_group(0);
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    // Registered until it is reaped below, so the daemon can stop it when it ends.
    let (mut child, registration) = ChildRegistry::global().spawn(&mut cmd)?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_vec();
        // On its own thread, so a program that does not read stdin cannot hold up the deadline.
        // A program that ends before reading all of it says itself what went wrong.
        std::thread::spawn(move || {
            let _ = pipe.write_all(&text);
        });
    }
    // Each pipe is read on its own thread. A process the child left in the background may keep
    // a pipe open; the reader then never finishes, so the result is awaited only until the
    // deadline.
    let stdout = child
        .stdout
        .take()
        .map(|p| BoundedPipeReader::spawn(p, Some(OUTPUT_LIMIT)));
    let stderr = child
        .stderr
        .take()
        .map(|p| BoundedPipeReader::spawn(p, Some(OUTPUT_LIMIT)));
    let deadline = Instant::now() + limit;
    let timed_out = |what: &str| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("{what} within {} s", limit.as_secs_f32()),
        )
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                stop(&mut child);
                return Err(timed_out("no answer"));
            }
            Err(err) => {
                stop(&mut child);
                return Err(err);
            }
        }
    };
    drop(registration);
    // The child is reaped: its PID may belong to another process by now. Its process group
    // number stays reserved while a member lives, so only the group may still be signalled.
    let collected = |reader: Option<BoundedPipeReader>| match reader {
        Some(r) => {
            let (bytes, timed_out_drain) = r.drain_bytes(deadline);
            if timed_out_drain {
                kill_group(child.id());
                Err(timed_out("output not closed"))
            } else {
                Ok(bytes)
            }
        }
        None => Ok(Vec::new()),
    };
    Ok(Output {
        status,
        stdout: collected(stdout)?,
        stderr: collected(stderr)?,
    })
}

/// Ends the child that has not been reaped yet, with its process group.
fn stop(child: &mut Child) {
    kill_group(child.id());
    // Already gone or never reachable: `wait` below reaps it either way.
    let _ = child.kill();
    let _ = child.wait();
}

fn kill_group(pgid: u32) {
    if let Some(pgid) = i32::try_from(pgid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        // A group without members is fine.
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
}

#[cfg(test)]
mod tests;
