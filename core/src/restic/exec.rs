// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Executing restic child processes with controlled environment, binary-gate lease, process-tree
//! cancellation, and streaming `--json` log redaction.

use crate::clock::{Clock, elapsed_ms};
use crate::destination::credentials::BackendCredentials;
use crate::model::{CommandRecord, Destination, RunStats, RunStatus};
use crate::process::child_guard::ChildGuard;
use crate::process::child_registry::{
    ChildRegistry, descendants, group_members, proc_snapshot, process_table,
};
use crate::restic::command::{
    apply_backend_env, clear_env_prefixes, redact_secrets, remove_inherited_restic_access,
    resolve_restic_secrets, secret_get_command,
};
use crate::restic::gate::{ReadLease, ResticBinaryGate};
use crate::restic::{
    ErrorPresentation, ResticCommandSpec, ResticErrorMessage, ResticFailureKind, ResticRunError,
    ResticStreamEvent, Transport, classify_exit_for, parse_json_line,
};
use crate::run::log;
use crate::secrets::{SecretStore, SecretValue};
use crate::sync::LockUnpoisoned;
use std::io::{BufRead, BufReader, ErrorKind, PipeReader, Read, Write};
use std::ops::ControlFlow;
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use time::OffsetDateTime;

/// Shared runtime dependencies required to execute `restic` commands cleanly.
#[derive(Clone, Copy)]
pub struct ResticRuntime<'a> {
    pub resolved: &'a crate::provider::ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub secret_store: &'a dyn SecretStore,
    pub clock: &'a dyn Clock,
    pub cache_dir: Option<&'a Path>,
    /// The session's `$XDG_RUNTIME_DIR`: a connection check passes the repository password to
    /// restic in a private file below it, and refuses to run without it.
    pub runtime_dir: Option<&'a Path>,
    /// The ssh configuration file every ssh call reads instead of the user's
    /// (see [`crate::destination::sftp::KnownHostsPaths::ssh_config`]); `None` in the app.
    pub ssh_config: Option<&'a Path>,
}

impl ResticRuntime<'_> {
    /// Builds a [`ResticCommandSpec`] using this runtime's binary, cache directory, and SSH
    /// configuration.
    pub(crate) fn spec_for(
        &self,
        destination: &Destination,
        args: Vec<String>,
    ) -> ResticCommandSpec {
        ResticCommandSpec::for_destination(
            &self.resolved.binary,
            self.kestic_binary,
            destination,
            args,
        )
        .with_cache_dir(self.cache_dir)
        .with_ssh_config(self.ssh_config)
    }

    /// Runs `spec` against `destination`, looking secrets up in the runtime's secret store.
    pub(crate) fn run<F>(
        &self,
        spec: &ResticCommandSpec,
        destination: &Destination,
        cancel: Option<&CancelHandle>,
        extra_env: &[(&str, &str)],
        on_event: F,
    ) -> Result<ResticExecutionResult, ResticRunError>
    where
        F: FnMut(&ResticStreamEvent) + Send,
    {
        run_restic(
            &spec.clone().with_ssh_config(self.ssh_config),
            destination,
            Some(self.secret_store),
            self.clock,
            cancel,
            extra_env,
            on_event,
        )
    }
}

/// Handle allowing another thread to request graceful cancellation (`SIGTERM`).
#[derive(Debug, Clone, Default)]
pub struct CancelHandle {
    cancelled: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
}

/// Clears the child pid of a [`CancelHandle`] when dropped, also on an early return or a panic.
struct PidRegistration<'a>(Option<&'a CancelHandle>);

impl Drop for PidRegistration<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            handle.set_pid(None);
        }
    }
}

impl CancelHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the run cancelled and sends `SIGTERM` if the child process is currently running.
    /// A process gets one `SIGTERM` only, also when the daemon stops it as well: a second one
    /// could cut short restic's own clean-up.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let pid_opt = *self.child_pid.lock_unpoisoned();
        if let Some(pid) = pid_opt {
            ChildRegistry::global().terminate(pid);
        }
    }

    /// Returns `true` if cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn set_pid(&self, pid: Option<u32>) {
        let mut guard = self.child_pid.lock_unpoisoned();
        *guard = pid;
    }
}

/// Sends `SIGTERM` to `pid` only, keeping transport children (`ssh`, `rclone`) alive so restic
/// can remove its repository lock and shut them down cleanly.
pub(crate) fn send_sigterm(pid: u32) {
    if let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
    }
}

/// Sends `SIGKILL` to every descendant of `pid` (including children in their own process group,
/// such as `rclone`), to the process group led by `pid`, and to `pid` itself, for processes that
/// ignored `SIGTERM`. Descendants are read and killed before `pid` so none are reparented first.
/// Call only while `pid` has not been reaped yet.
pub(crate) fn send_sigkill_to_group(pid: u32) {
    let table = process_table();
    for child_pid in descendants(pid, &table) {
        if let Some(child_pid) = i32::try_from(child_pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
        {
            let _ = rustix::process::kill_process(child_pid, rustix::process::Signal::KILL);
        }
    }
    send_sigkill_to_process_group(pid);
    if let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

/// Sends `SIGKILL` to the process group `pgid` only when at least one process in `/proc` still
/// belongs to `pgid`, avoiding a signal to a freed/reused PGID after the leader has been reaped.
pub(crate) fn send_sigkill_to_live_process_group(pgid: u32) {
    let (_, pgrps) = proc_snapshot();
    if group_members(pgid, &pgrps).is_empty() {
        return;
    }
    send_sigkill_to_process_group(pgid);
}

fn send_sigkill_to_process_group(pgid: u32) {
    if let Some(pgid) = i32::try_from(pgid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
}

/// Result of executing a restic command via [`run_restic`].
#[derive(Debug, Clone)]
pub struct ResticExecutionResult {
    pub exit_code: i32,
    pub cancelled: bool,
    pub presentation: ErrorPresentation,
    pub stats: Option<RunStats>,
    pub command_record: CommandRecord,
    pub log_lines: Vec<String>,
    /// When each line of `log_lines` was read.
    pub log_times: Vec<OffsetDateTime>,
    pub(crate) errors: Vec<ResticErrorMessage>,
    /// The first stdout line holding a JSON array (`restic snapshots --json`), before
    /// redaction: replacing a secret that happens to equal a tag, host name or key would change
    /// the data. It is only parsed, never logged.
    pub(crate) stdout_json_array: Option<UnredactedLine>,
}

impl ResticExecutionResult {
    /// The log lines as a log file holds them, each with the time it was read (a line without
    /// a recorded time stays as it is).
    pub fn timed_log_lines(&self) -> Vec<String> {
        self.log_lines
            .iter()
            .enumerate()
            .map(|(i, line)| match self.log_times.get(i) {
                Some(at) => log::timed_line(*at, line),
                None => line.clone(),
            })
            .collect()
    }
}

/// A restic output line before redaction; its `Debug` output leaves the text out, so it never
/// reaches a log through `{:?}`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct UnredactedLine(pub(crate) String);

impl std::fmt::Debug for UnredactedLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnredactedLine(..)")
    }
}

/// How the repository password is supplied to a prepared restic process.
#[derive(Clone, Copy)]
pub(crate) enum ResticPasswordSource<'a> {
    /// `RESTIC_PASSWORD_COMMAND` invoking `kestic secret get <id>`.
    StoredCommand,
    /// Explicit `RESTIC_PASSWORD_COMMAND` string.
    CustomCommand(&'a str),
    /// `RESTIC_PASSWORD_FILE` environment variable.
    PasswordFileEnv(&'a Path),
    /// `--password-file <path>` CLI argument.
    PasswordFileArg(&'a Path),
    /// `RESTIC_PASSWORD` environment variable (rejects embedded NUL bytes).
    PasswordEnv(&'a str),
    /// Password delivery was already added to `spec.subcommand_args`.
    None,
}

/// Prepared `Command` plus metadata for `CommandRecord`.
pub(crate) struct PreparedResticProcess {
    pub(crate) cmd: Command,
    pub(crate) executable: String,
    pub(crate) args: Vec<String>,
    pub(crate) env_keys: Vec<String>,
}

/// Prepares a restic [`Command`] with isolated environment, password delivery, backend variables,
/// and a dedicated process group.
pub(crate) fn prepare_restic_command(
    spec: &ResticCommandSpec,
    password: ResticPasswordSource<'_>,
    backend: &BackendCredentials,
    extra_cleared_vars: &[&str],
    extra_cleared_prefixes: &[&str],
    extra_env: &[(&str, &str)],
) -> Result<PreparedResticProcess, ResticRunError> {
    let (executable, args) = spec.resolve_invocation();
    let mut cmd = Command::new(&executable);
    let stdin = if spec.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    cmd.args(&args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    remove_inherited_restic_access(&mut cmd);
    cmd.env_remove("RESTIC_PASSWORD_COMMAND");
    for var in extra_cleared_vars {
        cmd.env_remove(var);
    }
    clear_env_prefixes(&mut cmd, extra_cleared_prefixes);

    let mut env_keys = Vec::new();
    match password {
        ResticPasswordSource::StoredCommand => {
            cmd.env(
                "RESTIC_PASSWORD_COMMAND",
                secret_get_command(&spec.kestic_binary, &spec.destination_id),
            );
            env_keys.push("RESTIC_PASSWORD_COMMAND".to_string());
        }
        ResticPasswordSource::CustomCommand(pw_cmd) => {
            cmd.env("RESTIC_PASSWORD_COMMAND", pw_cmd);
            env_keys.push("RESTIC_PASSWORD_COMMAND".to_string());
        }
        ResticPasswordSource::PasswordFileEnv(pw_file) => {
            cmd.env("RESTIC_PASSWORD_FILE", pw_file);
            env_keys.push("RESTIC_PASSWORD_FILE".to_string());
        }
        ResticPasswordSource::PasswordFileArg(pw_file) => {
            cmd.arg("--password-file").arg(pw_file);
        }
        ResticPasswordSource::PasswordEnv(pw_str) => {
            if pw_str.contains('\0') {
                return Err(ResticRunError::Io(std::io::Error::new(
                    ErrorKind::InvalidInput,
                    "repository password contains NUL",
                )));
            }
            cmd.env("RESTIC_PASSWORD", pw_str);
            env_keys.push("RESTIC_PASSWORD".to_string());
        }
        ResticPasswordSource::None => {}
    }

    env_keys.extend(apply_backend_env(&mut cmd, spec, backend)?);
    for (k, v) in extra_env {
        cmd.env(k, v);
        env_keys.push((*k).to_string());
    }

    Ok(PreparedResticProcess {
        cmd,
        executable: executable.to_string_lossy().into_owned(),
        args,
        env_keys,
    })
}

/// Acquires a binary-gate read lease for `binary` and spawns `cmd` under a [`ChildGuard`].
pub(crate) fn spawn_gated_restic(
    cmd: &mut Command,
    binary: &Path,
) -> std::io::Result<(ReadLease<'static>, ChildGuard)> {
    spawn_gated_restic_with_keepalive(cmd, binary, Vec::new())
}

/// Like [`spawn_gated_restic`], keeping `keepalive_fds` open across `execve` in the child while
/// leaving `FD_CLOEXEC` set in the parent.
fn spawn_gated_restic_with_keepalive(
    cmd: &mut Command,
    binary: &Path,
    keepalive_fds: Vec<OwnedFd>,
) -> std::io::Result<(ReadLease<'static>, ChildGuard)> {
    // Held until restic has ended so the app-managed binary is not replaced meanwhile.
    let lease = ResticBinaryGate::global().read_for(binary);
    let guard = ChildGuard::spawn_with_keepalive_fds(cmd, keepalive_fds)?;
    Ok((lease, guard))
}

/// Spawns a long-lived `restic mount` process under the binary gate and [`ChildGuard`],
/// returning the gate lease, child guard, and secret values for error redaction.
pub(crate) fn spawn_mount_process(
    spec: &ResticCommandSpec,
    destination: &crate::model::Destination,
    secret_store: &dyn SecretStore,
) -> Result<(ReadLease<'static>, ChildGuard, Vec<String>), ResticRunError> {
    let secrets = resolve_restic_secrets(destination, Some(secret_store))?;
    let mut prepared = build_restic_command(
        spec,
        &secrets.backend,
        secrets.repo_password_for_redaction.as_ref(),
        &[],
    )?;
    prepared.cmd.stdout(Stdio::null()).stderr(Stdio::piped());

    let mut redact_values: Vec<String> = Vec::new();
    if let Some(s) = secrets.repo_password_for_redaction.as_ref() {
        redact_values.push(s.as_str()?.to_string());
    }
    for s in secrets.backend.redaction_values() {
        redact_values.push(s.to_string());
    }

    let (lease, guard) = spawn_gated_restic(&mut prepared.cmd, &spec.restic_binary)?;
    Ok((lease, guard, redact_values))
}

fn build_restic_command(
    spec: &ResticCommandSpec,
    backend: &BackendCredentials,
    repo_password: Option<&SecretValue>,
    extra_env: &[(&str, &str)],
) -> Result<PreparedResticProcess, ResticRunError> {
    let pw_source = if let Some(pw_file) = &spec.password_file_override {
        ResticPasswordSource::PasswordFileEnv(pw_file)
    } else if spec.password_via_env
        && let Some(pw) = repo_password
    {
        ResticPasswordSource::PasswordEnv(pw.as_str()?)
    } else if let Some(pw_cmd) = spec.password_command_override.as_deref() {
        ResticPasswordSource::CustomCommand(pw_cmd)
    } else {
        ResticPasswordSource::StoredCommand
    };
    prepare_restic_command(spec, pw_source, backend, &[], &[], extra_env)
}

/// What a restic call wrote, collected while it runs.
#[derive(Default)]
struct StreamLog {
    lines: Vec<String>,
    times: Vec<OffsetDateTime>,
    stderr_lines: Vec<String>,
    stats: Option<RunStats>,
    errors: Vec<ResticErrorMessage>,
    exit_error: Option<String>,
    stdout_json_array: Option<UnredactedLine>,
}

fn read_lossy_lines(stream: impl Read, mut on_line: impl FnMut(String) -> ControlFlow<()>) {
    for raw in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
        let raw = raw.strip_suffix(b"\r").unwrap_or(&raw);
        if on_line(String::from_utf8_lossy(raw).into_owned()).is_break() {
            break;
        }
    }
}

/// Sends every line of `stream` with the time it was read to `tx`, marked as stdout or stderr.
fn send_lines(
    stream: impl Read,
    is_stdout: bool,
    clock: &dyn Clock,
    tx: &mpsc::Sender<(bool, OffsetDateTime, String)>,
) {
    read_lossy_lines(stream, |line| {
        if tx.send((is_stdout, clock.now_utc(), line)).is_err() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
}

/// Sends every line of `stream` to a bounded `sync_channel`, applying backpressure so large
/// streaming commands (`ls`, `restore -vv`) do not accumulate unbounded memory.
fn send_lines_sync(
    stream: impl Read,
    is_stdout: bool,
    clock: &dyn Clock,
    tx: &mpsc::SyncSender<(bool, OffsetDateTime, String)>,
) {
    read_lossy_lines(stream, |line| {
        if tx.send((is_stdout, clock.now_utc(), line)).is_err() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
}

fn redact_stream_event(event: &mut ResticStreamEvent, secrets: &[&str]) {
    match event {
        ResticStreamEvent::Status(status) => {
            for file in &mut status.current_files {
                *file = redact_secrets(file, secrets);
            }
        }
        ResticStreamEvent::VerboseStatus(status) => {
            status.action = redact_secrets(&status.action, secrets);
            status.item = redact_secrets(&status.item, secrets);
        }
        ResticStreamEvent::Summary(stats) => {
            if let Some(id) = &stats.snapshot_id
                && redact_secrets(id.as_str(), secrets) != id.as_str()
            {
                stats.snapshot_id = None;
            }
        }
        ResticStreamEvent::Error(err) => {
            err.message = redact_secrets(&err.message, secrets);
            if let Some(item) = &mut err.item {
                *item = redact_secrets(item, secrets);
            }
            if let Some(during) = &mut err.during {
                *during = redact_secrets(during, secrets);
            }
        }
        ResticStreamEvent::ExitError { message, .. } => {
            *message = redact_secrets(message, secrets);
        }
        ResticStreamEvent::Unknown { message_type } => {
            if let Some(kind) = message_type {
                *kind = redact_secrets(kind, secrets);
            }
        }
    }
}

fn handle_stream_line<F>(
    line: &str,
    secrets_to_redact: &[&str],
    is_stdout: bool,
    log: &mut StreamLog,
    on_event: &mut F,
) -> String
where
    F: FnMut(&ResticStreamEvent),
{
    if let Ok(mut event) = parse_json_line(line) {
        redact_stream_event(&mut event, secrets_to_redact);
        match &event {
            ResticStreamEvent::Summary(s) if is_stdout => log.stats = Some(s.clone()),
            ResticStreamEvent::Error(e) => log.errors.push(e.clone()),
            ResticStreamEvent::ExitError { message, .. } => {
                log.exit_error = Some(message.clone());
            }
            ResticStreamEvent::Summary(_)
            | ResticStreamEvent::Status(_)
            | ResticStreamEvent::VerboseStatus(_)
            | ResticStreamEvent::Unknown { .. } => {}
        }
        on_event(&event);
    }
    redact_secrets(line, secrets_to_redact)
}

/// Executes `spec` with environment isolation (`RESTIC_PASSWORD_COMMAND`, `RESTIC_PASSWORD` unset).
///
/// If `secret_store` is provided, looks up the backend credentials of `destination` (REST
/// password, S3 keys) and passes them as environment variables (never as arguments).
pub fn run_restic<F>(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    on_event: F,
) -> Result<ResticExecutionResult, ResticRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(spec, &access, on_event, StdoutSink::Log)
}

/// Callbacks for [`run_restic_streaming_with_events`]: unredacted stdout lines and live parsed
/// stderr events.
pub(crate) struct StreamingCallbacks<'a> {
    pub(crate) on_line: &'a mut dyn FnMut(&str),
    pub(crate) on_event: &'a mut dyn FnMut(&ResticStreamEvent),
}

/// Like [`run_restic`], but hands every stdout line unredacted to `callbacks.on_line` instead of
/// logging and parsing it, and delivers parsed stderr events (such as JSON `error` lines) live via
/// `callbacks.on_event` while stdout remains open. Errors and `exit_error` still come from stderr.
pub(crate) fn run_restic_streaming_with_events(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    callbacks: StreamingCallbacks<'_>,
) -> Result<ResticExecutionResult, ResticRunError> {
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(
        spec,
        &access,
        callbacks.on_event,
        StdoutSink::Data(callbacks.on_line),
    )
}

/// Like [`run_restic_streaming_with_events`], but hands stdout to `read` as one reader, for output that is
/// not split into lines (`find --json` prints one JSON array, possibly very long). Whatever
/// `read` leaves unread is drained, so restic never blocks on a full pipe.
pub(crate) fn run_restic_reading(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    read: &mut dyn FnMut(&mut dyn BufRead),
) -> Result<ResticExecutionResult, ResticRunError> {
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(spec, &access, |_| {}, StdoutSink::Reader(read))
}

/// What a restic call reaches and how it can be cancelled.
struct RunAccess<'a> {
    destination: &'a Destination,
    secret_store: Option<&'a dyn SecretStore>,
    clock: &'a dyn Clock,
    cancel: Option<&'a CancelHandle>,
    extra_env: &'a [(&'a str, &'a str)],
}

/// Where the stdout lines of a restic call go.
enum StdoutSink<'a> {
    /// Redacted into the log and parsed as events.
    Log,
    /// Unredacted to the caller only.
    Data(&'a mut dyn FnMut(&str)),
    /// Unredacted to the caller only, as one reader.
    Reader(&'a mut dyn FnMut(&mut dyn BufRead)),
}

struct ChildPipes {
    stdin: Option<std::process::ChildStdin>,
    stdout: Option<PipeReader>,
    stderr: Option<PipeReader>,
}

fn record_stderr_line<F>(
    line: &str,
    at: OffsetDateTime,
    secrets_to_redact: &[&str],
    log: &mut StreamLog,
    on_event: &mut F,
) where
    F: FnMut(&ResticStreamEvent),
{
    let redacted = handle_stream_line(line, secrets_to_redact, false, log, on_event);
    log.stderr_lines.push(redacted.clone());
    log.lines.push(redacted);
    log.times.push(at);
}

fn drain_child_streams<F>(
    pipes: ChildPipes,
    stdin_bytes: Option<&[u8]>,
    clock: &dyn Clock,
    secrets_to_redact: &[&str],
    mut on_event: F,
    mut sink: StdoutSink<'_>,
) -> StreamLog
where
    F: FnMut(&ResticStreamEvent),
{
    const STREAM_CHANNEL_CAPACITY: usize = 512;

    let ChildPipes {
        stdin,
        stdout,
        stderr,
    } = pipes;
    let mut log = StreamLog::default();
    thread::scope(|scope| {
        // Written from its own thread so a child that does not read cannot block the run.
        if let (Some(mut pipe), Some(input)) = (stdin, stdin_bytes) {
            scope.spawn(move || {
                // A child that ends early closes the pipe; its exit status tells what happened.
                let _ = pipe.write_all(input);
            });
        }
        match &mut sink {
            StdoutSink::Reader(read) => {
                // Unbounded channel for stderr so a slow synchronous stdout reader cannot deadlock
                // the child on a full stderr pipe.
                let (tx, rx) = mpsc::channel::<(bool, OffsetDateTime, String)>();
                scope.spawn(move || {
                    if let Some(err_stream) = stderr {
                        send_lines(err_stream, false, clock, &tx);
                    }
                });
                if let Some(mut out_stream) = stdout {
                    let mut reader = BufReader::new(&mut out_stream);
                    read(&mut reader);
                    // Unread output is dropped; reading errors end the drain like EOF.
                    let _ = std::io::copy(&mut reader, &mut std::io::sink());
                }
                for (_, at, line) in rx {
                    record_stderr_line(&line, at, secrets_to_redact, &mut log, &mut on_event);
                }
            }
            StdoutSink::Log | StdoutSink::Data(_) => {
                // Bounded channel keeps memory flat for large streaming runs while delivering
                // stderr events live before stdout closes.
                let (tx, rx) =
                    mpsc::sync_channel::<(bool, OffsetDateTime, String)>(STREAM_CHANNEL_CAPACITY);
                let stderr_tx = tx.clone();
                scope.spawn(move || {
                    if let Some(err_stream) = stderr {
                        send_lines_sync(err_stream, false, clock, &stderr_tx);
                    }
                });
                if let Some(out_stream) = stdout {
                    let stdout_tx = tx.clone();
                    scope.spawn(move || {
                        send_lines_sync(out_stream, true, clock, &stdout_tx);
                    });
                }
                drop(tx);
                for (is_stdout, at, line) in rx {
                    if !is_stdout {
                        record_stderr_line(&line, at, secrets_to_redact, &mut log, &mut on_event);
                        continue;
                    }
                    match &mut sink {
                        StdoutSink::Data(on_line) => on_line(&line),
                        StdoutSink::Log => {
                            if log.stdout_json_array.is_none() && line.trim_start().starts_with('[')
                            {
                                log.stdout_json_array = Some(UnredactedLine(line.clone()));
                            }
                            let redacted = handle_stream_line(
                                &line,
                                secrets_to_redact,
                                true,
                                &mut log,
                                &mut on_event,
                            );
                            log.lines.push(redacted);
                            log.times.push(at);
                        }
                        StdoutSink::Reader(_) => unreachable!(),
                    }
                }
            }
        }
    });
    log
}

fn run_restic_with<F>(
    spec: &ResticCommandSpec,
    access: &RunAccess<'_>,
    on_event: F,
    sink: StdoutSink<'_>,
) -> Result<ResticExecutionResult, ResticRunError>
where
    F: FnMut(&ResticStreamEvent),
{
    let RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    } = *access;
    let started_at = clock.now_utc();
    let secrets = resolve_restic_secrets(destination, secret_store)?;
    let PreparedResticProcess {
        mut cmd,
        executable,
        args,
        env_keys,
    } = build_restic_command(
        spec,
        &secrets.backend,
        secrets.repo_password_for_redaction.as_ref(),
        extra_env,
    )?;

    let mut secrets_to_redact: Vec<&str> = Vec::new();
    if let Some(s) = secrets.repo_password_for_redaction.as_ref() {
        secrets_to_redact.push(s.as_str()?);
    }
    secrets_to_redact.extend(secrets.backend.redaction_values());

    // Keep child-owned read ends of stdout/stderr open across execve so writes to fd 1/2 never
    // return EPIPE (and trigger Go's dieFromSignal(SIGPIPE)) if the parent is SIGKILLed before
    // restic finishes releasing its repository lock.
    let (stdout_reader, stdout_writer) = std::io::pipe()?;
    let (stderr_reader, stderr_writer) = std::io::pipe()?;
    cmd.stdout(Stdio::from(stdout_writer))
        .stderr(Stdio::from(stderr_writer));
    let keepalive_fds = vec![
        OwnedFd::from(stdout_reader.try_clone()?),
        OwnedFd::from(stderr_reader.try_clone()?),
    ];

    let (_lease, mut child) =
        spawn_gated_restic_with_keepalive(&mut cmd, &spec.restic_binary, keepalive_fds)?;
    // Close the parent's copies of the pipe write ends and cloned keepalive read ends before
    // draining so EOF arrives as soon as restic exits.
    drop(cmd);
    // Dropped before `child` so the pid is cleared before wait() can allow pid reuse.
    let registration = PidRegistration(cancel);
    let stdin = {
        let mut started = child.lock();
        if let Some(handle) = cancel {
            handle.set_pid(Some(started.id()));
            if handle.is_cancelled() {
                handle.cancel();
            }
        }
        started.stdin.take()
    };

    let log = drain_child_streams(
        ChildPipes {
            stdin,
            stdout: Some(stdout_reader),
            stderr: Some(stderr_reader),
        },
        spec.stdin.as_deref(),
        clock,
        &secrets_to_redact,
        on_event,
        sink,
    );

    let status = child.wait();
    drop(registration);
    let status = status?;

    let finished_at = clock.now_utc();
    let duration_ms = elapsed_ms(started_at, finished_at);
    let exit_code = status.code().unwrap_or(130);
    let cancelled = cancel.is_some_and(CancelHandle::is_cancelled);

    let raw_stderr = log.stderr_lines.join("\n");
    let unreadable_items = log.errors.iter().filter_map(|e| e.item.clone()).collect();
    let mut presentation = classify_exit_for(
        Transport::of(&destination.kind),
        exit_code,
        log.exit_error.as_deref(),
        unreadable_items,
        &raw_stderr,
    );
    if cancelled {
        presentation.status = RunStatus::Cancelled;
        presentation.kind = ResticFailureKind::Cancelled;
        presentation.action = None;
    }

    Ok(ResticExecutionResult {
        exit_code,
        cancelled,
        presentation,
        stats: log.stats,
        command_record: CommandRecord {
            executable,
            args,
            env_keys,
            started_at,
            duration_ms,
            exit_code,
        },
        log_lines: log.lines,
        log_times: log.times,
        errors: log.errors,
        stdout_json_array: log.stdout_json_array,
    })
}

#[cfg(test)]
mod tests;
