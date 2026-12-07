// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs one restic step of a key flow with a time limit and a controlled environment: every
//! password source restic would take from the caller's environment is removed, then exactly
//! one is set — the stored password through `RESTIC_PASSWORD_COMMAND`, a password file
//! through `--password-file`, or an exact credential through `RESTIC_PASSWORD`. At the limit the child gets SIGTERM, then its process group gets SIGKILL; the
//! step returns only after restic has been reaped, so the next step never overlaps it.

use super::secret_text::SecretText;
use crate::destination::credentials::BackendCredentials;
use crate::process::bounded_command::OUTPUT_LIMIT;
use crate::process::child_guard::ChildGuard;
use crate::process::child_registry::kill_recorded_descendants;
use crate::process::watchdog::{
    SharedChild, Watchdog, snapshot_and_signal_if_running, wait_shared,
};
use crate::restic::gate::ResticBinaryGate;
use crate::restic::{
    ResticCommandSpec, apply_backend_env, clear_env_prefixes, remove_inherited_restic_access,
    secret_get_command, send_sigkill_to_live_process_group, send_sigterm,
};
use crate::sync::LockUnpoisoned;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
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
        crate::restic::redact_secrets(raw, secrets)
    }
}

/// How long the output of a finished restic may still take to reach its end. A process restic
/// started may hold the pipes open longer (an ssh master connection, an rclone helper); its
/// output is not waited for beyond this.
const OUTPUT_DRAIN: Duration = Duration::from_secs(5);

/// The output of one pipe, read on its own thread.
struct PipeReader {
    buf: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

fn read_all(pipe: Option<impl Read + Send + 'static>) -> Option<PipeReader> {
    pipe.map(|mut out| {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let shared = Arc::clone(&buf);
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            let mut limited = out.by_ref().take(OUTPUT_LIMIT);
            // Whatever restic wrote before the pipe broke is kept; the exit code decides.
            loop {
                let n = match limited.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                shared.lock_unpoisoned().extend_from_slice(&chunk[..n]);
            }
            let _ = std::io::copy(&mut out, &mut std::io::sink());
            // The receiver may be gone after the drain limit; nothing waits for this any more.
            let _ = tx.send(());
        });
        PipeReader { buf, done }
    })
}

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
) -> Option<PipeReader> {
    pipe.map(|mut err| {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let shared = Arc::clone(&buf);
        thread::spawn(move || {
            let mut signalled = false;
            for raw in BufReader::new(err.by_ref().take(OUTPUT_LIMIT))
                .split(b'\n')
                .map_while(Result::ok)
            {
                {
                    let mut guard = shared.lock_unpoisoned();
                    guard.extend_from_slice(&raw);
                    guard.push(b'\n');
                }
                if !signalled {
                    let line = String::from_utf8_lossy(&raw);
                    if crate::destination::retry_error_reason(&line)
                        .is_some_and(super::flow::is_write_refusal_error)
                    {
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
            }
            let _ = std::io::copy(&mut err, &mut std::io::sink());
            let _ = tx.send(());
        });
        PipeReader { buf, done }
    })
}

/// Waits until the pipe ends or `deadline` (defaulting to [`OUTPUT_DRAIN`] from now) passes and
/// returns what was read so far.
fn drained(reader: Option<PipeReader>, deadline: Option<Instant>) -> String {
    let deadline = deadline.unwrap_or_else(|| Instant::now() + OUTPUT_DRAIN);
    reader.map_or_else(String::new, |r| {
        let _ = r
            .done
            .recv_timeout(deadline.saturating_duration_since(Instant::now()));
        let bytes = r.buf.lock_unpoisoned();
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Runs `spec` (its `subcommand_args` hold the whole subcommand) with `access`.
pub(super) fn run_step(
    spec: &ResticCommandSpec,
    access: StepAccess<'_>,
    backend: &BackendCredentials,
    limit: Duration,
    grace: Duration,
) -> std::io::Result<StepOutput> {
    let mut cmd = Command::new(&spec.restic_binary);
    cmd.args(spec.restic_argv())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    remove_inherited_restic_access(&mut cmd);
    for name in [
        "RESTIC_PASSWORD_COMMAND",
        "RESTIC_KEY_HINT",
        "RESTIC_REPOSITORY",
    ] {
        cmd.env_remove(name);
    }
    clear_env_prefixes(&mut cmd, &[CLEARED_PREFIX]);
    match access {
        StepAccess::Stored => {
            cmd.env(
                "RESTIC_PASSWORD_COMMAND",
                secret_get_command(&spec.kestic_binary, &spec.destination_id),
            );
        }
        StepAccess::File(path) => {
            cmd.arg("--password-file").arg(path);
        }
        StepAccess::Env(secret) => {
            let has_nul = secret
                .with_str(|pw| {
                    if pw.contains('\0') {
                        return true;
                    }
                    cmd.env("RESTIC_PASSWORD", pw);
                    false
                })
                .map_err(|_| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "repository password is not valid UTF-8",
                    )
                })?;
            if has_nul {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "repository password must not contain NUL",
                ));
            }
        }
    }
    apply_backend_env(&mut cmd, spec, backend).map_err(|e| std::io::Error::other(e.to_string()))?;
    // Own process group: the time limit also reaches processes the backend started below restic.
    cmd.process_group(0);
    let _lease = ResticBinaryGate::global().read_for(&spec.restic_binary);
    let mut guard = ChildGuard::spawn(&mut cmd)?;
    let (stdout, stderr, pid) = {
        let mut started = guard.lock();
        (started.stdout.take(), started.stderr.take(), started.id())
    };
    let child: SharedChild = guard.shared();
    let watchdog = Watchdog::start(Arc::clone(&child), limit, grace);
    let aborted = Arc::new(AtomicBool::new(false));
    let aborted_below = Arc::new(Mutex::new(Vec::new()));
    let step_done = Arc::new(Mutex::new(false));
    let (out, err) = (
        read_all(stdout),
        read_stderr_aborting_write_refusal(
            stderr,
            Arc::clone(&child),
            pid,
            AbortOnWriteRefusal {
                aborted: Arc::clone(&aborted),
                below: Arc::clone(&aborted_below),
                step_done: Arc::clone(&step_done),
            },
        ),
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
    let out_text = drained(out, Some(deadline));
    let err_text = drained(err, Some(deadline));
    *step_done.lock_unpoisoned() = true;
    Ok(StepOutput {
        exit_code: status.code(),
        timed_out,
        stdout: out_text,
        stderr: err_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Destination, DestinationKind};
    use kestic_test_support::process::is_process_alive;
    use kestic_test_support::tools::write_executable;
    use kestic_test_support::wait::wait_until_within;
    use std::fs;

    #[test]
    fn read_all_caps_output_at_limit() {
        let excess = usize::try_from(OUTPUT_LIMIT).expect("limit") + 4096;
        let payload = vec![b'a'; excess];
        let reader = read_all(Some(std::io::Cursor::new(payload)));
        let text = drained(reader, None);
        assert_eq!(u64::try_from(text.len()).ok(), Some(OUTPUT_LIMIT));
    }

    /// #485-1b: when a key step prints a write-refusal retry error and exits immediately while a
    /// child in its process group still holds stderr open, `run_step` still kills the group and
    /// finishes without waiting out `OUTPUT_DRAIN`.
    #[test]
    fn run_step_kills_group_on_fast_write_refusal_exit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let holder_pid_file = dir.path().join("holder.pid");
        let script = dir.path().join("fake-restic");
        write_executable(
            &script,
            &format!(
                "#!/bin/sh\n\
                 sh -c 'echo $$ > \"{}\"; exec sleep 30' &\n\
                 while [ ! -s \"{}\" ]; do sleep 0.01; done\n\
                 echo 'Stat(<config/>) returned error, retrying after 1.0s: unexpected HTTP response (403): 403 Forbidden' >&2\n\
                 exit 1\n",
                holder_pid_file.display(),
                holder_pid_file.display(),
            ),
        );
        let dest = Destination::new(
            "Ro",
            DestinationKind::Local {
                path: dir.path().join("repo"),
            },
        )
        .expect("dest");
        let spec = ResticCommandSpec::for_destination(
            &script,
            Path::new("/usr/bin/kestic"),
            &dest,
            vec!["key".to_string(), "add".to_string()],
        );
        let pw_file = dir.path().join("pw");
        fs::write(&pw_file, kestic_test_support::password::strong_password()).expect("write pw");

        let started = Instant::now();
        let out = run_step(
            &spec,
            StepAccess::File(&pw_file),
            &BackendCredentials::none(),
            Duration::from_secs(10),
            Duration::from_secs(1),
        )
        .expect("run_step");
        let elapsed = started.elapsed();

        assert_eq!(out.exit_code, Some(1), "#485-1b: child exit code preserved");
        assert!(
            elapsed < Duration::from_secs(3),
            "#485-1b: run_step did not stall on OUTPUT_DRAIN (took {elapsed:?})"
        );
        let holder_pid: u32 = fs::read_to_string(&holder_pid_file)
            .expect("holder pid")
            .trim()
            .parse()
            .expect("parse pid");
        wait_until_within(Duration::from_secs(5), "holder killed with group", || {
            !is_process_alive(holder_pid)
        });
    }
}
