// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs one restic step of a key flow with a time limit and a controlled environment: every
//! password source restic would take from the caller's environment is removed, then exactly
//! one is set — the stored password through `RESTIC_PASSWORD_COMMAND`, a password file
//! through `--password-file`, or an exact credential through `RESTIC_PASSWORD`. At the limit the
//! child gets SIGTERM, then its process group gets SIGKILL; the step returns only after restic
//! has been reaped, so the next step never overlaps it.

use super::secret_text::SecretText;
use super::write_refusal::is_write_refusal_error;
use crate::destination::credentials::BackendCredentials;
use crate::destination::retry_error_reason;
use crate::process::bounded_command::OUTPUT_LIMIT;
use crate::process::child_registry::kill_recorded_descendants;
use crate::process::pipe::BoundedPipeReader;
use crate::process::watchdog::{
    SharedChild, Watchdog, snapshot_and_signal_if_running, wait_shared,
};
use crate::restic::exec::{ResticPasswordSource, prepare_restic_command, spawn_gated_restic};
use crate::restic::{
    ResticCommandSpec, ResticRunError, redact_secrets, send_sigkill_to_live_process_group,
    send_sigterm,
};
use crate::sync::LockUnpoisoned;
use std::path::Path;
use std::process::ChildStderr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Variables restic would read a password, key hint or second repository from. Kestic's own
/// destination settings are applied after they are removed.
pub(crate) const CLEARED_VARIABLES: [&str; 8] = [
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_PASSWORD_COMMAND",
    "RESTIC_KEY_HINT",
    "RESTIC_REPOSITORY",
    "RESTIC_REPOSITORY_FILE",
    "RESTIC_CACERT",
    "RESTIC_TLS_CLIENT_CERT",
];
pub(crate) const CLEARED_PREFIX: &str = "RESTIC_FROM_";

/// How restic opens the repository for one step.
#[derive(Clone, Copy)]
pub(super) enum StepAccess<'a> {
    /// The password stored for the destination, through `kestic secret get <id>`.
    Stored,
    /// A password file below `$XDG_RUNTIME_DIR/kestic/pw/`.
    File(&'a Path),
    /// Exact password in `RESTIC_PASSWORD` (for edge-whitespace passwords where
    /// `--password-file` and `RESTIC_PASSWORD_COMMAND` would trim).
    Env(&'a SecretText),
}

/// What a step produced. `exit_code` is `None` when restic ended by a signal.
#[derive(Debug, Clone)]
pub(super) struct StepOutput {
    pub exit_code: Option<i32>,
    pub(super) timed_out: bool,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

impl StepOutput {
    pub(super) fn succeeded(&self) -> bool {
        !self.timed_out && self.exit_code == Some(0)
    }

    /// restic's exit 12: no key opens the repository with this password.
    pub(super) fn wrong_password(&self) -> bool {
        !self.timed_out && self.exit_code == Some(12)
    }

    /// The last line restic wrote to stderr, with any known secrets redacted.
    pub(super) fn last_error_redacted(&self, secrets: &[&str]) -> String {
        if self.timed_out {
            return "restic did not finish within the time limit".to_owned();
        }
        let raw = self
            .stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("restic failed without a message");
        redact_secrets(raw, secrets)
    }
}

/// How long the output of a finished restic may still take to reach its end. A process restic
/// started may hold the pipes open longer (an ssh master connection, an rclone helper); its
/// output is not waited for beyond this.
const OUTPUT_DRAIN: Duration = Duration::from_secs(5);

struct AbortOnWriteRefusal {
    aborted: Arc<AtomicBool>,
    below: Arc<Mutex<Vec<(u32, u64)>>>,
    step_done: Arc<Mutex<bool>>,
}

fn read_stderr_aborting_write_refusal(
    pipe: Option<ChildStderr>,
    child: SharedChild,
    pgid: u32,
    state: AbortOnWriteRefusal,
) -> Option<BoundedPipeReader> {
    pipe.map(|err| {
        let mut signalled = false;
        BoundedPipeReader::spawn_lines_with(err, OUTPUT_LIMIT, move |raw| {
            if !signalled {
                let line = String::from_utf8_lossy(raw);
                if retry_error_reason(&line).is_some_and(is_write_refusal_error) {
                    // Snapshot before signalling so `run_step` kills surviving separate-PGID
                    // descendants too; synchronize with `step_done` so we never signal after
                    // `run_step` has finished.
                    let (running, snap) = snapshot_and_signal_if_running(&child, send_sigterm);
                    state.below.lock_unpoisoned().extend(snap.iter().copied());
                    state.aborted.store(true, Ordering::SeqCst);
                    if !running {
                        let done_guard = state.step_done.lock_unpoisoned();
                        if !*done_guard {
                            kill_recorded_descendants(&snap);
                            send_sigkill_to_live_process_group(pgid);
                        }
                    }
                    signalled = true;
                }
            }
        })
    })
}

fn map_prepare_error(err: ResticRunError) -> std::io::Error {
    match err {
        ResticRunError::Io(io) => io,
        other => std::io::Error::other(other.to_string()),
    }
}

/// Runs `spec` (its `subcommand_args` hold the whole subcommand) with `access`.
pub(super) fn run_step(
    spec: &ResticCommandSpec,
    access: StepAccess<'_>,
    backend: &BackendCredentials,
    limit: Duration,
    grace: Duration,
) -> std::io::Result<StepOutput> {
    let extra_vars = ["RESTIC_KEY_HINT", "RESTIC_REPOSITORY"];
    let prefixes = [CLEARED_PREFIX];
    let mut prepared = match access {
        StepAccess::Stored => prepare_restic_command(
            spec,
            ResticPasswordSource::StoredCommand,
            backend,
            &extra_vars,
            &prefixes,
            &[],
        )
        .map_err(map_prepare_error)?,
        StepAccess::File(path) => prepare_restic_command(
            spec,
            ResticPasswordSource::PasswordFileArg(path),
            backend,
            &extra_vars,
            &prefixes,
            &[],
        )
        .map_err(map_prepare_error)?,
        StepAccess::Env(secret) => secret
            .with_str(|pw| {
                prepare_restic_command(
                    spec,
                    ResticPasswordSource::PasswordEnv(pw),
                    backend,
                    &extra_vars,
                    &prefixes,
                    &[],
                )
            })
            .map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "repository password is not valid UTF-8",
                )
            })?
            .map_err(map_prepare_error)?,
    };

    let (_lease, mut guard) = spawn_gated_restic(&mut prepared.cmd, &spec.restic_binary)?;
    let (stdout, stderr, pid) = {
        let mut started = guard.lock();
        (started.stdout.take(), started.stderr.take(), started.id())
    };
    let child: SharedChild = guard.shared();
    let watchdog = Watchdog::start(Arc::clone(&child), limit, grace);
    let aborted = Arc::new(AtomicBool::new(false));
    let aborted_below = Arc::new(Mutex::new(Vec::new()));
    let step_done = Arc::new(Mutex::new(false));
    let out = stdout.map(|p| BoundedPipeReader::spawn(p, Some(OUTPUT_LIMIT)));
    let err = read_stderr_aborting_write_refusal(
        stderr,
        Arc::clone(&child),
        pid,
        AbortOnWriteRefusal {
            aborted: Arc::clone(&aborted),
            below: Arc::clone(&aborted_below),
            step_done: Arc::clone(&step_done),
        },
    );
    let status = wait_shared(&child)?;
    guard.mark_waited();
    let timed_out = watchdog.stop();
    if aborted.load(Ordering::SeqCst) {
        let below = aborted_below.lock_unpoisoned().clone();
        kill_recorded_descendants(&below);
        send_sigkill_to_live_process_group(pid);
    }
    let deadline = Instant::now() + OUTPUT_DRAIN;
    let out_text = out.map_or_else(String::new, |r| r.drain_utf8_lossy(deadline));
    let err_text = err.map_or_else(String::new, |r| r.drain_utf8_lossy(deadline));
    *step_done.lock_unpoisoned() = true;
    Ok(StepOutput {
        exit_code: status.code(),
        timed_out,
        stdout: out_text,
        stderr: err_text,
    })
}

#[cfg(test)]
mod tests;
