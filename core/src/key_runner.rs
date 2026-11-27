// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Runs one restic step of a key flow with a time limit and a controlled environment: every
//! password source restic would take from the caller's environment is removed, then exactly
//! one is set — the stored password through `RESTIC_PASSWORD_COMMAND`, or a password file
//! through `--password-file`. At the limit the process group gets SIGTERM, then SIGKILL; the
//! step returns only after restic has been reaped, so the next step never overlaps it.

use crate::backend_credentials::BackendCredentials;
use crate::child_guard::ChildGuard;
use crate::restic::{ResticCommandSpec, apply_backend_env, quote_shell};
use crate::watchdog::{SharedChild, Watchdog, wait_shared};
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Variables restic would read a password, key hint or second repository from. Kestic's own
/// destination settings are applied after they are removed.
const CLEARED_VARIABLES: [&str; 8] = [
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_PASSWORD_COMMAND",
    "RESTIC_KEY_HINT",
    "RESTIC_REPOSITORY",
    "RESTIC_REPOSITORY_FILE",
    "RESTIC_CACERT",
    "RESTIC_TLS_CLIENT_CERT",
];
const CLEARED_PREFIX: &str = "RESTIC_FROM_";

/// How restic opens the repository for one step.
#[derive(Clone, Copy)]
pub(crate) enum StepAccess<'a> {
    /// The password stored for the destination, through `kestic secret get <id>`.
    Stored,
    /// A password file below `$XDG_RUNTIME_DIR/kestic/pw/`.
    File(&'a Path),
}

/// What a step produced. `exit_code` is `None` when restic ended by a signal.
#[derive(Debug, Clone)]
pub(crate) struct StepOutput {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
}

impl StepOutput {
    pub(crate) fn succeeded(&self) -> bool {
        !self.timed_out && self.exit_code == Some(0)
    }

    /// restic's exit 12: no key opens the repository with this password.
    pub(crate) fn wrong_password(&self) -> bool {
        !self.timed_out && self.exit_code == Some(12)
    }

    /// The last line restic wrote to stderr, for the error message.
    pub(crate) fn last_error(&self) -> String {
        if self.timed_out {
            return "restic did not finish within the time limit".to_owned();
        }
        self.stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("restic failed without a message")
            .to_owned()
    }
}

fn read_all(pipe: Option<impl Read + Send + 'static>) -> Option<thread::JoinHandle<Vec<u8>>> {
    pipe.map(|mut out| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            // Whatever restic wrote before the pipe broke is kept; the exit code decides.
            let _ = out.read_to_end(&mut buf);
            buf
        })
    })
}

fn joined(handle: Option<thread::JoinHandle<Vec<u8>>>) -> String {
    handle
        .and_then(|h| h.join().ok())
        .map_or_else(String::new, |bytes| {
            String::from_utf8_lossy(&bytes).into_owned()
        })
}

/// Runs `spec` (its `subcommand_args` hold the whole subcommand) with `access`.
pub(crate) fn run_step(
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
    for name in CLEARED_VARIABLES {
        cmd.env_remove(name);
    }
    let prefixed: Vec<OsString> = std::env::vars_os()
        .map(|(name, _)| name)
        .filter(|name| name.to_str().is_some_and(|n| n.starts_with(CLEARED_PREFIX)))
        .collect();
    for name in prefixed {
        cmd.env_remove(name);
    }
    match access {
        StepAccess::Stored => {
            cmd.env(
                "RESTIC_PASSWORD_COMMAND",
                format!(
                    "{} secret get {}",
                    quote_shell(&spec.kestic_binary.to_string_lossy()),
                    spec.destination_id
                ),
            );
        }
        StepAccess::File(path) => {
            cmd.arg("--password-file").arg(path);
        }
    }
    apply_backend_env(&mut cmd, spec, backend).map_err(|e| std::io::Error::other(e.to_string()))?;
    // Own process group: the time limit also reaches processes the backend started below restic.
    cmd.process_group(0);
    let _lease = crate::restic_gate::ResticBinaryGate::global().read_for(&spec.restic_binary);
    let mut guard = ChildGuard::new(cmd.spawn()?);
    let (stdout, stderr, pid) = {
        let mut started = guard.lock();
        (started.stdout.take(), started.stderr.take(), started.id())
    };
    let child: SharedChild = guard.shared();
    let watchdog = Watchdog::start(Arc::clone(&child), limit, grace);
    let (out, err) = (read_all(stdout), read_all(stderr));
    let status = wait_shared(&child)?;
    guard.mark_waited();
    let timed_out = watchdog.stop();
    if timed_out {
        // restic is reaped; anything of its group that is still alive goes too. A group without
        // members is fine.
        if let Some(group) = i32::try_from(pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
        }
    }
    Ok(StepOutput {
        exit_code: status.code(),
        timed_out,
        stdout: joined(out),
        stderr: joined(err),
    })
}
