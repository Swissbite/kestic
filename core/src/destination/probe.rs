// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Short-lived restic probes (`cat config`, `init`, `snapshots`, `dump`) with connection timeouts,
//! early abort on conclusive retry errors, password delivery fallback, and bounded pipe draining.

use super::probe_classify;
use super::setup::{
    DestinationError, DestinationSetupMode, RepoPasswordDelivery, verify_sftp_host_key,
};
use crate::clock::{Clock, elapsed_ms};
use crate::destination::credentials::BackendCredentials;
use crate::destination::known_hosts;
use crate::destination::repo_identity::RepositoryId;
use crate::destination::sftp::{KnownHostsPaths, SshFailure};
use crate::keys::files::KeyRuntimeDir;
use crate::keys::password::has_edge_whitespace;
use crate::model::{CommandRecord, Destination, DestinationKind};
use crate::process::bounded_command::OUTPUT_LIMIT;
use crate::process::child_registry::kill_recorded_descendants;
use crate::process::pipe::{BoundedPipeReader, spawn_line_reader};
use crate::process::watchdog::{
    SharedChild, Watchdog, snapshot_and_signal_if_running, wait_shared, wait_try,
};
use crate::restic::exec::{ResticPasswordSource, prepare_restic_command, spawn_gated_restic};
use crate::restic::{
    ResticCommandSpec, ResticExecutionResult, ResticFailureKind, ResticRunError, ResticRuntime,
    ResticStreamEvent, SFTP_SESSION_NOT_STARTED, parse_json_line, quote_shell, redact_secrets,
    refuse_credentials_not_entered, send_sigkill_to_live_process_group, send_sigterm,
};
use crate::secrets::SecretValue;
use std::path::Path;
use std::process::ChildStderr;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Longest a connection test waits for restic before it reports that the server does not
/// respond.
pub(super) const CONNECTION_TEST_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a process stopped with SIGTERM gets to end before SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(super) struct ProbeRuntime<'a> {
    pub(super) runtime: ResticRuntime<'a>,
    /// restic is stopped after this time and the server counts as not responding.
    pub(super) timeout: Option<Duration>,
    /// With a time limit: a connection error restic keeps retrying (refused, reset, DNS) also
    /// stops restic at once. A refused login or a missing repository always does.
    pub(super) stop_on_unreachable: bool,
    /// The SFTP host key was checked just before; otherwise it is checked before restic starts.
    pub(super) host_key_checked: bool,
    /// Optional cap on standard output bytes read by [`execute_probe_command`].
    pub(super) max_stdout_bytes: Option<u64>,
}

impl<'a> ProbeRuntime<'a> {
    pub(super) fn without_timeout(runtime: &ResticRuntime<'a>) -> Self {
        Self {
            runtime: *runtime,
            timeout: None,
            stop_on_unreachable: false,
            host_key_checked: false,
            max_stdout_bytes: None,
        }
    }

    /// A user waits for the answer: every error restic would keep retrying ends the test.
    pub(super) fn connection_test(runtime: &ResticRuntime<'a>) -> Self {
        Self {
            timeout: Some(CONNECTION_TEST_TIMEOUT),
            stop_on_unreachable: true,
            ..Self::without_timeout(runtime)
        }
    }

    /// The check before a run: a connection error may pass while restic retries, so only the
    /// time limit decides that the destination cannot be reached.
    pub(super) fn preflight(runtime: &ResticRuntime<'a>) -> Self {
        Self {
            timeout: Some(CONNECTION_TEST_TIMEOUT),
            ..Self::without_timeout(runtime)
        }
    }

    /// Connecting only reads the repository config, so it gets the connection test's time limit
    /// and early stop: restic would otherwise retry a revoked key or a deleted bucket for
    /// minutes while the caller waits. `init` fails at once and writes, so it runs to its end.
    pub(super) fn setup(mode: DestinationSetupMode, runtime: &ResticRuntime<'a>) -> Self {
        match mode {
            DestinationSetupMode::InitNew => Self::without_timeout(runtime),
            DestinationSetupMode::ConnectExisting => Self::connection_test(runtime),
        }
    }
}

/// The result of one probe and the repository ID in restic's output, if any.
pub(super) struct ProbeOutput {
    pub(super) result: ResticExecutionResult,
    pub(super) repository_id: Option<RepositoryId>,
    /// The first line of standard output that starts a JSON list.
    pub(super) json_array: Option<String>,
    pub(super) stdout_bytes: Vec<u8>,
    /// Unredacted stderr kept strictly internal for retry/refusal classification (even when the
    /// password is `" "` or overlaps an error word) and never logged or returned.
    pub(super) unredacted_stderr: String,
}

impl std::fmt::Debug for ProbeOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeOutput")
            .field("result", &self.result)
            .field("repository_id", &self.repository_id)
            .field("json_array", &self.json_array)
            .field("stdout_len", &self.stdout_bytes.len())
            .finish_non_exhaustive()
    }
}

fn should_retry_with_env(out: &ProbeOutput, repo_password: &SecretValue) -> bool {
    let has_edge = repo_password
        .as_str()
        .is_ok_and(|pw| has_edge_whitespace(pw) && !pw.contains('\0'));
    if !has_edge {
        return false;
    }
    (out.result.exit_code == 12 && out.result.presentation.kind == ResticFailureKind::WrongPassword)
        || (out.result.exit_code == 1
            && out.unredacted_stderr.lines().any(|l| {
                l.to_ascii_lowercase()
                    .contains("empty password is not allowed")
            }))
}

pub(super) fn run_with_repo_password_fallback(
    dest: &Destination,
    subcommand_args: Vec<String>,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    probe: ProbeRuntime<'_>,
) -> Result<(ProbeOutput, bool), DestinationError> {
    let mut out = run_with_repo_password(
        dest,
        subcommand_args.clone(),
        repo_password,
        backend,
        probe,
        RepoPasswordDelivery::Command,
    )?;
    let mut used_env = false;
    if should_retry_with_env(&out, repo_password) {
        out = run_with_repo_password(
            dest,
            subcommand_args,
            repo_password,
            backend,
            probe,
            RepoPasswordDelivery::Env,
        )?;
        used_env = true;
    }
    Ok((out, used_env))
}

pub(super) fn run_with_temp_repo_password_file(
    dest: &Destination,
    subcommand_args: Vec<String>,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    probe: ProbeRuntime<'_>,
) -> Result<ProbeOutput, DestinationError> {
    run_with_repo_password(
        dest,
        subcommand_args,
        repo_password,
        backend,
        probe,
        RepoPasswordDelivery::File,
    )
}

pub(super) fn run_with_repo_password(
    dest: &Destination,
    subcommand_args: Vec<String>,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    probe: ProbeRuntime<'_>,
    delivery: RepoPasswordDelivery,
) -> Result<ProbeOutput, DestinationError> {
    refuse_credentials_not_entered(dest, backend).map_err(DestinationError::Runner)?;
    // Without Kestic's own credentials restic would fall back to the user's credential files
    // and send their keys to this endpoint.
    if dest.kind.falls_back_to_user_credentials()
        && let Some(kind) = backend.first_missing(&dest.kind)
    {
        return Err(DestinationError::Runner(
            ResticRunError::MissingBackendSecret {
                destination: dest.id.clone(),
                kind: kind.key_name().into_owned(),
            },
        ));
    }
    if delivery == RepoPasswordDelivery::Env {
        let pw_str = repo_password.as_str()?;
        if pw_str.contains('\0') {
            return Err(DestinationError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "repository password contains NUL",
            )));
        }
    }
    let started = Instant::now();
    // The check before a run checked the host key just before; a connection test or setup checks
    // it here, and again when ssh refused it.
    let check_host_key_here = !probe.host_key_checked;
    if check_host_key_here {
        verify_sftp_host_key(dest, probe.runtime.ssh_config)?;
    }
    let mut res = (|| -> Result<ProbeOutput, DestinationError> {
        let _pw_file;
        let mut pw_cmd = None;
        let mut args = subcommand_args;
        if matches!(
            delivery,
            RepoPasswordDelivery::File | RepoPasswordDelivery::Command
        ) {
            // The password reaches restic only through a private file in the runtime directory;
            // without one nothing runs.
            let runtime_dir = KeyRuntimeDir::open(probe.runtime.runtime_dir.map(Path::as_os_str))
                .map_err(DestinationError::PasswordFile)?;
            let pw_file = runtime_dir
                .write_stored_password(repo_password)
                .map_err(DestinationError::PasswordFile)?;
            let path = pw_file.path().to_string_lossy().into_owned();
            if delivery == RepoPasswordDelivery::Command {
                pw_cmd = Some(format!("cat {}", quote_shell(&path)));
            } else {
                args.push("--password-file".to_string());
                args.push(path);
            }
            // Keep `pw_file` alive until `execute_probe_command` completes.
            _pw_file = Some(pw_file);
        }

        let mut spec = probe.runtime.spec_for(dest, args);
        spec.low_priority = false;

        execute_probe_command(
            &spec,
            repo_password,
            backend,
            probe.runtime.clock,
            ProbeLimits {
                timeout: probe.timeout,
                stop_on_unreachable: probe.stop_on_unreachable,
                max_stdout_bytes: probe.max_stdout_bytes,
                delivery,
                password_command: pw_cmd.as_deref(),
            },
        )
    })();

    // ssh refused the host key although the check passed (it changed meanwhile): the check
    // again tells unknown from changed.
    if check_host_key_here
        && let Ok(ProbeOutput { result, .. }) = &res
        && matches!(
            result.presentation.kind,
            ResticFailureKind::HostKeyUnknown | ResticFailureKind::HostKeyChanged
        )
    {
        verify_sftp_host_key(dest, probe.runtime.ssh_config)?;
    }
    // A refused key or missing SFTP subsystem is recovered from ssh when restic exited first.
    if let Ok(ProbeOutput { result, .. }) = &mut res
        && let Some(failure) = sftp_session_failure(
            dest,
            result,
            probe.runtime.ssh_config,
            known_hosts::remaining_login_timeout(probe.timeout, started.elapsed()),
        )
    {
        match failure {
            SshFailure::KeyRejected(line) => {
                return Err(DestinationError::SshKeyRejected(line));
            }
            SshFailure::HostKeyVerificationFailed(line) => {
                if check_host_key_here {
                    verify_sftp_host_key(dest, probe.runtime.ssh_config)?;
                }
                result.presentation.kind = ResticFailureKind::HostKeyUnknown;
                result.presentation.raw_detail = Some(line);
            }
            SshFailure::HostKeyChanged(line) => {
                if check_host_key_here {
                    verify_sftp_host_key(dest, probe.runtime.ssh_config)?;
                }
                result.presentation.kind = ResticFailureKind::HostKeyChanged;
                result.presentation.raw_detail = Some(line);
            }
            SshFailure::SubsystemRefused(line) => {
                result.presentation.kind = ResticFailureKind::DestinationUnreachable;
                result.presentation.raw_detail = Some(line);
            }
        }
    }
    res
}

/// A run whose SFTP session ended without ssh's reason: a key the server rejects is a refused
/// login (an error that needs the user), not an unreachable server.
pub(crate) fn explain_sftp_failure(
    dest: &Destination,
    mut result: ResticExecutionResult,
    ssh_config: Option<&Path>,
) -> ResticExecutionResult {
    if let Some(SshFailure::KeyRejected(line)) =
        sftp_session_failure(dest, &result, ssh_config, known_hosts::TOOL_TIMEOUT)
    {
        result.presentation.kind = ResticFailureKind::BackendAuthFailed;
        result.presentation.raw_detail = Some(line);
    }
    result
}

/// When restic reports only that the SFTP session ended, without ssh's reason: the reason ssh
/// gives on its own, with ssh reading `ssh_config`.
fn sftp_session_failure(
    dest: &Destination,
    result: &ResticExecutionResult,
    ssh_config: Option<&Path>,
    timeout: Duration,
) -> Option<SshFailure> {
    let DestinationKind::Sftp {
        host, port, user, ..
    } = &dest.kind
    else {
        return None;
    };
    let session_ended = matches!(
        result.presentation.kind,
        ResticFailureKind::DestinationUnreachable | ResticFailureKind::GenericFailure
    ) && result
        .presentation
        .raw_detail
        .as_deref()
        .is_some_and(|d| d.contains(SFTP_SESSION_NOT_STARTED));
    if !session_ended {
        return None;
    }
    let paths = KnownHostsPaths::from_env()
        .ok()?
        .with_ssh_config(ssh_config);
    known_hosts::login_failure(host, *port, user, &paths, timeout)
}

/// When a probe stops restic (see [`ProbeRuntime`]).
#[derive(Clone, Copy)]
struct ProbeLimits<'a> {
    timeout: Option<Duration>,
    stop_on_unreachable: bool,
    max_stdout_bytes: Option<u64>,
    delivery: RepoPasswordDelivery,
    password_command: Option<&'a str>,
}

fn execute_probe_command(
    spec: &ResticCommandSpec,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    clock: &dyn Clock,
    limits: ProbeLimits<'_>,
) -> Result<ProbeOutput, DestinationError> {
    let timeout = limits.timeout;
    let started_at = clock.now_utc();
    let pw_source = match limits.delivery {
        RepoPasswordDelivery::Env => ResticPasswordSource::PasswordEnv(repo_password.as_str()?),
        RepoPasswordDelivery::Command => match limits.password_command {
            Some(cmd) => ResticPasswordSource::CustomCommand(cmd),
            None => ResticPasswordSource::None,
        },
        RepoPasswordDelivery::File => ResticPasswordSource::None,
    };
    let mut prepared = prepare_restic_command(spec, pw_source, backend, &[], &[], &[])?;

    let mut secrets_to_redact = vec![repo_password.as_str()?];
    secrets_to_redact.extend(backend.redaction_values());

    let (_lease, mut guard) = spawn_gated_restic(&mut prepared.cmd, &spec.restic_binary)?;
    let (stdout, stderr, pgid) = {
        let mut started = guard.lock();
        (started.stdout.take(), started.stderr.take(), started.id())
    };
    let child: SharedChild = guard.shared();
    let probe_started = Instant::now();
    let watchdog = timeout.map(|limit| Watchdog::start(Arc::clone(&child), limit, KILL_GRACE));
    let stdout_reader = stdout.map(|out| match limits.max_stdout_bytes {
        Some(cap) => {
            let trigger = watchdog.as_ref().map(Watchdog::trigger_handle);
            let child_for_cap = Arc::clone(&child);
            BoundedPipeReader::spawn_closing_at_with(out, cap, move || {
                if let Some(t) = trigger {
                    t.trigger_now();
                } else {
                    let _ = snapshot_and_signal_if_running(&child_for_cap, send_sigterm);
                }
            })
        }
        None => BoundedPipeReader::spawn(out, None),
    });
    let ProbeStderrResult {
        lines: stderr_unredacted_lines,
        abort_line,
        abort_below,
        gave_up_reading,
    } = read_probe_stderr(
        stderr,
        &child,
        watchdog.as_ref(),
        timeout,
        limits.stop_on_unreachable,
    );
    // An early stop that restic ignores ends with the watchdog's time limit; the conclusive
    // error found before stays the answer.
    let status = wait_shared(&child)?;
    guard.mark_waited();
    let timed_out = watchdog.is_some_and(Watchdog::stop);
    let stdout_capped = stdout_reader
        .as_ref()
        .is_some_and(BoundedPipeReader::hit_limit);
    if abort_line.is_some() {
        kill_recorded_descendants(&abort_below);
        send_sigkill_to_live_process_group(pgid);
    }
    if timed_out && abort_line.is_none() && !stdout_capped {
        return Err(DestinationError::NotResponding(format!(
            "restic did not finish within {} s",
            timeout.unwrap_or_default().as_secs()
        )));
    }
    let stdout_bytes = collect_probe_stdout(
        stdout_reader,
        if stdout_capped { None } else { timeout },
        probe_started,
        pgid,
        gave_up_reading || abort_line.is_some(),
    );
    let finished_at = clock.now_utc();
    let exit_code = if abort_line.is_some() {
        1
    } else if stdout_capped {
        0
    } else {
        status.code().unwrap_or(1)
    };

    Ok(build_probe_output(
        ProbeOutputMeta {
            spec,
            env_keys: prepared.env_keys,
            secrets_to_redact: &secrets_to_redact,
            started_at,
            finished_at,
            exit_code,
        },
        abort_line,
        stdout_bytes,
        &stderr_unredacted_lines,
    ))
}

struct ProbeOutputMeta<'a> {
    spec: &'a ResticCommandSpec,
    env_keys: Vec<String>,
    secrets_to_redact: &'a [&'a str],
    started_at: time::OffsetDateTime,
    finished_at: time::OffsetDateTime,
    exit_code: i32,
}

fn build_probe_output(
    meta: ProbeOutputMeta<'_>,
    abort_line: Option<String>,
    stdout_bytes: Vec<u8>,
    stderr_unredacted_lines: &[String],
) -> ProbeOutput {
    let ProbeOutputMeta {
        spec,
        env_keys,
        secrets_to_redact,
        started_at,
        finished_at,
        exit_code,
    } = meta;
    let duration_ms = elapsed_ms(started_at, finished_at);
    // Classify and parse IDs BEFORE secret redaction so short/space passwords (e.g. `" "`)
    // never shred status phrases like `"empty password is not allowed"` or `"403 forbidden"`.
    let stdout_unredacted = String::from_utf8_lossy(&stdout_bytes);
    let stderr_unredacted = stderr_unredacted_lines.join("\n");
    let mut exit_error_msg: Option<String> = abort_line;
    if exit_error_msg.is_none() {
        for line in stderr_unredacted.lines().chain(stdout_unredacted.lines()) {
            if let Ok(ResticStreamEvent::ExitError { message, .. }) = parse_json_line(line) {
                exit_error_msg = Some(message);
            }
        }
    }

    let mut presentation = probe_classify::classify_probe(
        spec.transport,
        exit_code,
        exit_error_msg.as_deref(),
        &stderr_unredacted,
    );
    if let Some(detail) = &mut presentation.raw_detail {
        *detail = redact_secrets(detail, secrets_to_redact);
    }

    let repository_id = (exit_code == 0)
        .then(|| RepositoryId::from_cat_config(&stdout_unredacted).ok())
        .flatten();
    let json_array = stdout_unredacted
        .lines()
        .find(|line| line.trim_start().starts_with('['))
        .map(ToOwned::to_owned);
    let stdout_raw = redact_secrets(&stdout_unredacted, secrets_to_redact);
    let mut log_lines: Vec<String> = stdout_raw.lines().map(ToOwned::to_owned).collect();
    log_lines.extend(
        stderr_unredacted_lines
            .iter()
            .map(|l| redact_secrets(l, secrets_to_redact)),
    );
    let log_times = vec![finished_at; log_lines.len()];

    let result = ResticExecutionResult {
        exit_code,
        cancelled: false,
        presentation,
        stats: None,
        command_record: CommandRecord {
            executable: spec.restic_binary.to_string_lossy().into_owned(),
            args: spec.restic_argv(),
            env_keys,
            started_at,
            duration_ms,
            exit_code,
        },
        log_lines,
        log_times,
        errors: Vec::new(),
        stdout_json_array: None,
    };
    ProbeOutput {
        result,
        repository_id,
        json_array,
        stdout_bytes,
        unredacted_stderr: stderr_unredacted,
    }
}

/// Drains probe stdout without blocking past `timeout` (measured from `probe_started`) if a
/// lingering descendant keeps stdout open after the leader has exited and closed stderr.
fn collect_probe_stdout(
    stdout_reader: Option<BoundedPipeReader>,
    timeout: Option<Duration>,
    probe_started: Instant,
    pgid: u32,
    skip_wait: bool,
) -> Vec<u8> {
    let Some(reader) = stdout_reader else {
        return Vec::new();
    };
    if skip_wait {
        return reader.try_take_bytes();
    }
    match timeout {
        Some(limit) => {
            let (bytes, timed_out) = reader.drain_bytes(probe_started + limit);
            if timed_out {
                send_sigkill_to_live_process_group(pgid);
                Vec::new()
            } else {
                bytes
            }
        }
        None => reader.wait_bytes(),
    }
}

struct ProbeStderrResult {
    lines: Vec<String>,
    abort_line: Option<String>,
    abort_below: Vec<(u32, u64)>,
    gave_up_reading: bool,
}

fn read_probe_stderr(
    stderr: Option<ChildStderr>,
    child: &SharedChild,
    watchdog: Option<&Watchdog>,
    timeout: Option<Duration>,
    stop_on_unreachable: bool,
) -> ProbeStderrResult {
    let mut stderr_lines = Vec::new();
    let mut abort_line: Option<String> = None;
    let mut abort_below: Vec<(u32, u64)> = Vec::new();
    let lines = stderr.map(|err| spawn_line_reader(err, OUTPUT_LIMIT));
    let mut gave_up_reading = false;
    let mut stderr_bytes: usize = 0;
    let max_stderr_bytes = usize::try_from(OUTPUT_LIMIT).unwrap_or(usize::MAX);
    if let Some(rx) = lines {
        loop {
            let raw = match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(raw) => raw,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // restic was stopped and has ended, but a process it started still holds
                    // its output open: that process cannot be signalled safely any more, and
                    // its output does not matter.
                    if watchdog.is_some_and(Watchdog::has_fired) && wait_try(child).is_some() {
                        gave_up_reading = true;
                        break;
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let line = String::from_utf8_lossy(&raw).into_owned();
            // Only a read with a time limit stops restic early; `init` runs to its end.
            let conclusive = timeout
                .and_then(|_| probe_classify::conclusive_retry_error(&line))
                .filter(|error| stop_on_unreachable || !probe_classify::is_connection_error(error))
                .map(ToOwned::to_owned);
            if stderr_bytes < max_stderr_bytes {
                stderr_bytes = stderr_bytes.saturating_add(line.len()).saturating_add(1);
                stderr_lines.push(line);
            }
            if let Some(error) = conclusive {
                // restic would retry this for many minutes; for a test the answer is known.
                let (_, snap) = snapshot_and_signal_if_running(child, send_sigterm);
                abort_below = snap;
                abort_line = Some(error);
                break;
            }
        }
    }
    ProbeStderrResult {
        lines: stderr_lines,
        abort_line,
        abort_below,
        gave_up_reading,
    }
}

#[cfg(test)]
mod tests;
