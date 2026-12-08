// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic command construction, tolerant `--json` stream parsing, execution, and error mapping.

mod classify;
pub mod command_kinds;
pub use classify::*;
pub mod gate;
pub mod install;
pub mod release;

use crate::clock::Clock;
use crate::destination::credentials::{BackendCredentials, BackendSecretSlot};
use crate::destination::sftp;
use crate::model::{CommandRecord, Destination, DestinationId, RunStats, RunStatus};
use crate::process::child_guard::ChildGuard;
use crate::process::child_registry::{
    ChildRegistry, descendants, group_members, proc_snapshot, process_table,
};
use crate::provider::ResolvedRestic;
use crate::restic::gate::ResticBinaryGate;
use crate::run::log;
use crate::secrets::{SecretError, SecretStore, SecretValue};
use crate::sync::LockUnpoisoned;
use std::io::{BufRead, BufReader};
use std::ops::ControlFlow;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use thiserror::Error;
use time::OffsetDateTime;

/// Secret kind selector passed to `kestic secret get <dest-id> [kind]`.
pub const SECRET_KIND_REPO: &str = "repo";
pub use crate::destination::credentials::SECRET_KIND_REST;

/// Shared runtime dependencies required to execute `restic` commands cleanly.
#[derive(Clone, Copy)]
pub struct ResticRuntime<'a> {
    pub resolved: &'a ResolvedRestic,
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

/// Replaces any known secret values in `text` with `***REDACTED***`, also where restic wrote
/// them escaped inside a JSON message: the log view decodes those messages.
pub fn redact_secrets(text: &str, secrets: &[&str]) -> String {
    let mut forms: Vec<String> = Vec::with_capacity(secrets.len() * 3);
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        let go = go_json_escaped(secret);
        if go != *secret {
            let rfc = json_escaped(secret, true);
            if rfc != go {
                forms.push(rfc);
            }
            forms.push(go);
        }
        forms.push((*secret).to_string());
    }
    // Longest first: a secret that contains a shorter one must not be cut apart before its turn.
    forms.sort_by_key(|s| std::cmp::Reverse(s.len()));
    forms.dedup();
    let mut out = text.to_string();
    for form in forms {
        out = out.replace(&form, "***REDACTED***");
    }
    out
}

/// `text` as Go's `encoding/json` writes it inside a JSON string (restic's `--json` output),
/// without the quotes: besides quotes, backslashes and control characters it escapes `<`, `>`,
/// `&`, U+2028 and U+2029.
fn go_json_escaped(text: &str) -> String {
    json_escaped(text, false)
}

fn json_escaped(text: &str, short_bf: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' if short_bf => out.push_str("\\b"),
            '\x0c' if short_bf => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' if !short_bf => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// Errors encountered before or while spawning a restic child process.
#[derive(Debug, Error)]
pub enum ResticRunError {
    #[error("failed to read repository secret: {0}")]
    Secret(#[from] SecretError),
    #[error("missing backend credential `{kind}` in secret store for destination `{destination}`")]
    MissingBackendSecret {
        destination: DestinationId,
        kind: String,
    },
    /// The destination's backend needs one of the credential variables `variables` entered in
    /// the destination itself, and none is (an `azure:` or `gs:` destination).
    #[error("destination `{destination}` needs one of these variables entered in it: {variables}")]
    CredentialsNotEntered {
        destination: DestinationId,
        variables: String,
    },
    #[error("failed to spawn restic command: {0}")]
    Io(#[from] std::io::Error),
}

/// Specification for running a restic command safely via `RESTIC_PASSWORD_COMMAND`.
#[derive(Debug, Clone)]
pub struct ResticCommandSpec {
    pub restic_binary: PathBuf,
    pub kestic_binary: PathBuf,
    pub destination_id: DestinationId,
    pub(crate) repository_uri: String,
    /// How restic reaches the destination (which error output can name ssh or a host key).
    pub(crate) transport: Transport,
    /// Backend options (`-o key=value`) after the repository: `sftp.args` for SFTP.
    pub(crate) backend_options: Vec<String>,
    pub subcommand_args: Vec<String>,
    /// Name prefixes of variables in the caller's environment restic must not see (inherited
    /// backend credentials and settings).
    pub(crate) backend_env_cleared_prefixes: Vec<&'static str>,
    /// Backend variables that are not secret (REST user name, S3 region).
    pub(crate) backend_env: Vec<(String, String)>,
    /// Backend credentials restic reads from the environment.
    pub(crate) backend_secret_slots: Vec<BackendSecretSlot>,
    pub low_priority: bool,
    pub json_output: bool,
    pub password_via_env: bool,
    pub password_command_override: Option<String>,
    pub(crate) password_file_override: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    /// Bytes written to restic's standard input (`backup --stdin`); `None` gives restic no input.
    pub(crate) stdin: Option<Arc<[u8]>>,
}

impl ResticCommandSpec {
    /// Creates a new specification for running restic against `destination`.
    pub fn for_destination(
        restic_binary: impl Into<PathBuf>,
        kestic_binary: impl Into<PathBuf>,
        destination: &Destination,
        subcommand_args: Vec<String>,
    ) -> Self {
        Self {
            restic_binary: restic_binary.into(),
            kestic_binary: kestic_binary.into(),
            destination_id: destination.id.clone(),
            repository_uri: destination.kind.repository_uri(),
            transport: Transport::of(&destination.kind),
            backend_options: destination.kind.restic_backend_options(),
            subcommand_args,
            backend_env_cleared_prefixes: destination.kind.backend_env_cleared_prefixes(),
            backend_env: destination.kind.backend_plain_env(),
            backend_secret_slots: destination.kind.backend_secret_slots(),
            low_priority: true,
            json_output: true,
            password_via_env: destination.password_via_env,
            password_command_override: None,
            password_file_override: None,
            cache_dir: None,
            stdin: None,
        }
    }

    /// Lets ssh read `config` instead of the user's configuration when restic reaches an SFTP
    /// destination (see [`crate::destination::sftp::KnownHostsPaths::ssh_config`]); other
    /// destinations are left as they are.
    #[must_use]
    pub(crate) fn with_ssh_config(mut self, config: Option<&Path>) -> Self {
        if self.transport == Transport::Sftp {
            self.backend_options = sftp::restic_options(config);
        }
        self
    }

    /// Sets an explicit `RESTIC_CACHE_DIR` for this command invocation.
    pub fn with_cache_dir(mut self, dir: Option<&Path>) -> Self {
        self.cache_dir = dir.map(Path::to_path_buf);
        self
    }

    /// Creates a specification for running `restic unlock` against `destination`.
    pub fn unlock(
        restic_binary: impl Into<PathBuf>,
        kestic_binary: impl Into<PathBuf>,
        destination: &Destination,
    ) -> Self {
        let mut spec = Self::for_destination(
            restic_binary,
            kestic_binary,
            destination,
            vec!["unlock".to_string()],
        );
        spec.low_priority = false;
        spec
    }

    /// Formats the command invocation for user inspection / clipboard.
    ///
    /// Never includes plaintext secrets.
    pub fn to_transparent_shell_command(&self) -> String {
        let mut parts = Vec::new();
        if let Some(input) = &self.stdin {
            parts.push("printf".to_string());
            parts.push("'%s'".to_string());
            parts.push(quote_shell(&String::from_utf8_lossy(input)));
            parts.push("|".to_string());
        }
        parts.extend(self.shell_assignments());
        if self.low_priority {
            parts.push("ionice".to_string());
            parts.push("-c".to_string());
            parts.push("3".to_string());
            parts.push("nice".to_string());
            parts.push("-n".to_string());
            parts.push("10".to_string());
        }

        parts.push(quote_shell(&self.restic_binary.to_string_lossy()));
        for arg in self.restic_argv() {
            parts.push(quote_shell(&arg));
        }
        parts.join(" ")
    }

    /// The variables restic needs besides its arguments, as shell assignments `NAME=value`: the
    /// password command (or `RESTIC_PASSWORD` helper for `password_via_env`), the plain backend
    /// settings, and every backend credential read through `kestic secret get <id> <name>` when
    /// the shell runs the line.
    fn shell_assignments(&self) -> Vec<String> {
        let mut parts = if self.password_via_env && self.password_command_override.is_none() {
            // Kept literally in `$(...)` form as required for pasted shell snippets; Kestic's own
            // process runs pass the raw secret via `Command::env("RESTIC_PASSWORD", ...)`.
            vec![format!(
                "RESTIC_PASSWORD=\"$(kestic secret get {})\"",
                self.destination_id
            )]
        } else {
            let pw_cmd = self
                .password_command_override
                .clone()
                .unwrap_or_else(|| format!("kestic secret get {}", self.destination_id));
            vec![format!("RESTIC_PASSWORD_COMMAND={}", quote_shell(&pw_cmd))]
        };
        for (name, value) in &self.backend_env {
            parts.push(format!("{name}={}", quote_shell(value)));
        }
        for slot in &self.backend_secret_slots {
            parts.push(format!(
                "{}=\"$(kestic secret get {} {})\"",
                slot.env_name, self.destination_id, slot.kind
            ));
        }
        parts
    }

    /// Returns the argument vector passed directly to `restic`.
    pub fn restic_argv(&self) -> Vec<String> {
        let mut args = vec!["-r".to_string(), self.repository_uri.clone()];
        args.extend(self.backend_options.iter().cloned());
        if self.json_output && !self.subcommand_args.iter().any(|a| a == "--json") {
            args.push("--json".to_string());
        }
        args.extend(self.subcommand_args.iter().cloned());
        args
    }

    fn resolve_invocation(&self) -> (PathBuf, Vec<String>) {
        let restic_args = self.restic_argv();
        if !self.low_priority {
            return (self.restic_binary.clone(), restic_args);
        }

        let has_ionice = which::which("ionice").is_ok();
        let has_nice = which::which("nice").is_ok();

        match (has_ionice, has_nice) {
            (true, true) => {
                let mut args = vec![
                    "-c".to_string(),
                    "3".to_string(),
                    "nice".to_string(),
                    "-n".to_string(),
                    "10".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("ionice"), args)
            }
            (false, true) => {
                let mut args = vec![
                    "-n".to_string(),
                    "10".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("nice"), args)
            }
            (true, false) => {
                let mut args = vec![
                    "-c".to_string(),
                    "3".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("ionice"), args)
            }
            (false, false) => (self.restic_binary.clone(), restic_args),
        }
    }
}

/// A recorded restic invocation split back into its parts: the inverse of the low-priority
/// wrapper `ionice -c 3 [nice -n 10] <restic>` / `nice -n 10 <restic>` that
/// [`ResticCommandSpec`] adds when it runs restic, and of `-r <repo> [-o <option>…] [--json]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedInvocation {
    pub restic_binary: String,
    pub low_priority: bool,
    pub json_output: bool,
    pub subcommand_args: Vec<String>,
}

/// Splits a recorded `executable` + `args` (history `CommandRecord`) into a [`RecordedInvocation`].
pub fn parse_recorded_invocation(executable: &str, args: &[String]) -> RecordedInvocation {
    let tokens: Vec<&str> = std::iter::once(executable)
        .chain(args.iter().map(String::as_str))
        .collect();
    let is_program = |token: Option<&&str>, name: &str| {
        token.is_some_and(|t| Path::new(t).file_name().is_some_and(|n| n == name))
    };
    let mut i = 0;
    let mut low_priority = false;
    if is_program(tokens.get(i), "ionice")
        && tokens.get(i + 1) == Some(&"-c")
        && tokens.len() > i + 3
    {
        i += 3;
        low_priority = true;
    }
    if is_program(tokens.get(i), "nice") && tokens.get(i + 1) == Some(&"-n") && tokens.len() > i + 3
    {
        i += 3;
        low_priority = true;
    }
    let restic_binary = tokens.get(i).copied().unwrap_or(executable).to_string();
    let mut rest = tokens.get(i + 1..).unwrap_or(&[]);
    if rest.first() == Some(&"-r") && rest.len() >= 2 {
        rest = &rest[2..];
    }
    while rest.first() == Some(&"-o") && rest.len() >= 2 {
        rest = &rest[2..];
    }
    let json_output = rest.first() == Some(&"--json");
    if json_output {
        rest = &rest[1..];
    }
    RecordedInvocation {
        restic_binary,
        low_priority,
        json_output,
        subcommand_args: rest.iter().map(|s| (*s).to_string()).collect(),
    }
}

pub fn quote_shell(raw: &str) -> String {
    // `try_quote` refuses a NUL byte; single quotes with every `'` escaped keep the rest inert.
    shlex::try_quote(raw).map_or_else(
        |_| format!("'{}'", raw.replace('\'', "'\\''")),
        |cow| cow.into_owned(),
    )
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

/// Removes the password and repository file restic would take from the caller's environment:
/// restic refuses a password file next to Kestic's password and a repository file next to `-r`,
/// so inherited ones would make every call fail. Also removes the inherited TLS client
/// certificate and CA certificate, which would send a key to, or trust, a server the user did
/// not set up for this destination; a generic destination can set them itself.
pub(crate) fn remove_inherited_restic_access(cmd: &mut Command) {
    for name in INHERITED_RESTIC_ACCESS {
        cmd.env_remove(name);
    }
}

/// The variables [`remove_inherited_restic_access`] removes.
const INHERITED_RESTIC_ACCESS: [&str; 5] = [
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_REPOSITORY_FILE",
    "RESTIC_TLS_CLIENT_CERT",
    "RESTIC_CACERT",
];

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

struct ResolvedRunSecrets {
    backend: BackendCredentials,
    repo_password_for_redaction: Option<SecretValue>,
}

/// Refuses to start restic for `destination` when its backend needs a credential variable
/// entered in the destination and none is (with the secret values in `backend`): restic would
/// otherwise log in with credentials it finds on the machine.
pub fn refuse_credentials_not_entered(
    destination: &Destination,
    backend: &BackendCredentials,
) -> Result<(), ResticRunError> {
    match destination.kind.missing_credential_variables(backend) {
        Some(variables) => Err(ResticRunError::CredentialsNotEntered {
            destination: destination.id.clone(),
            variables,
        }),
        None => Ok(()),
    }
}

fn resolve_restic_secrets(
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
) -> Result<ResolvedRunSecrets, ResticRunError> {
    let mut backend = BackendCredentials::none();
    let mut repo_password_for_redaction: Option<SecretValue> = None;
    if let Some(store) = secret_store {
        if let Some(pw) = store.get_secret(destination.id.as_str(), SECRET_KIND_REPO)? {
            repo_password_for_redaction = Some(pw);
        }
        backend = BackendCredentials::load_stored(destination, store)?;
    }
    refuse_credentials_not_entered(destination, &backend)?;
    if secret_store.is_some()
        && let Some(kind) = backend.first_missing(&destination.kind)
    {
        return Err(ResticRunError::MissingBackendSecret {
            destination: destination.id.clone(),
            kind,
        });
    }
    Ok(ResolvedRunSecrets {
        backend,
        repo_password_for_redaction,
    })
}

struct PreparedCommand {
    cmd: Command,
    executable: String,
    args: Vec<String>,
    env_keys: Vec<String>,
}

/// Removes inherited environment variables whose names start with any prefix in `prefixes`.
pub(crate) fn clear_env_prefixes(cmd: &mut Command, prefixes: &[&str]) {
    if prefixes.is_empty() {
        return;
    }
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if prefixes
            .iter()
            .any(|prefix| bytes.starts_with(prefix.as_bytes()))
        {
            cmd.env_remove(&name);
        }
    }
}

/// Builds the `RESTIC_PASSWORD_COMMAND` value invoking `kestic secret get <destination_id>`.
pub(crate) fn secret_get_command(kestic_binary: &Path, destination_id: &DestinationId) -> String {
    format!(
        "{} secret get {destination_id}",
        quote_shell(&kestic_binary.to_string_lossy()),
    )
}

/// Sets the cache directory and the backend variables of `spec` (credentials from `backend`) on
/// `cmd`; returns the names of the variables set so a command record can list them without
/// values.
pub(crate) fn apply_backend_env(
    cmd: &mut Command,
    spec: &ResticCommandSpec,
    backend: &BackendCredentials,
) -> Result<Vec<String>, SecretError> {
    let mut env_keys = Vec::new();
    clear_env_prefixes(cmd, &spec.backend_env_cleared_prefixes);
    for (name, value) in &spec.backend_env {
        cmd.env(name, value);
        env_keys.push(name.clone());
    }
    env_keys.extend(backend.apply_env(cmd, &spec.backend_secret_slots)?);
    // Set last, so a variable of a generic destination cannot move Kestic's own cache.
    if let Some(ref cache_dir) = spec.cache_dir {
        cmd.env("RESTIC_CACHE_DIR", cache_dir);
        env_keys.push("RESTIC_CACHE_DIR".to_string());
    }
    Ok(env_keys)
}

fn build_restic_command(
    spec: &ResticCommandSpec,
    backend: &BackendCredentials,
    repo_password: Option<&SecretValue>,
    extra_env: &[(&str, &str)],
) -> Result<PreparedCommand, ResticRunError> {
    let pw_command = spec
        .password_command_override
        .clone()
        .unwrap_or_else(|| secret_get_command(&spec.kestic_binary, &spec.destination_id));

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

    let mut env_keys = Vec::new();
    if let Some(pw_file) = &spec.password_file_override {
        cmd.env_remove("RESTIC_PASSWORD_COMMAND");
        cmd.env("RESTIC_PASSWORD_FILE", pw_file);
        env_keys.push("RESTIC_PASSWORD_FILE".to_string());
    } else if spec.password_via_env
        && let Some(pw) = repo_password
    {
        let pw_str = pw.as_str()?;
        if pw_str.contains('\0') {
            return Err(ResticRunError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "repository password contains NUL",
            )));
        }
        cmd.env_remove("RESTIC_PASSWORD_COMMAND");
        cmd.env("RESTIC_PASSWORD", pw_str);
        env_keys.push("RESTIC_PASSWORD".to_string());
    } else {
        cmd.env("RESTIC_PASSWORD_COMMAND", &pw_command);
        env_keys.push("RESTIC_PASSWORD_COMMAND".to_string());
    }

    env_keys.extend(apply_backend_env(&mut cmd, spec, backend)?);
    for (k, v) in extra_env {
        cmd.env(k, v);
        env_keys.push((*k).to_string());
    }

    Ok(PreparedCommand {
        cmd,
        executable: executable.to_string_lossy().into_owned(),
        args,
        env_keys,
    })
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

fn read_lossy_lines(
    stream: impl std::io::Read,
    mut on_line: impl FnMut(String) -> ControlFlow<()>,
) {
    for raw in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
        let raw = raw.strip_suffix(b"\r").unwrap_or(&raw);
        if on_line(String::from_utf8_lossy(raw).into_owned()).is_break() {
            break;
        }
    }
}

/// Sends every line of `stream` with the time it was read to `tx`, marked as stdout or stderr.
fn send_lines(
    stream: impl std::io::Read,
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
            if let Some(id) = &mut stats.snapshot_id {
                *id = redact_secrets(id, secrets);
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

/// Like [`run_restic`], but hands every stdout line unredacted to `on_line` instead of logging
/// and parsing it: the lines are data (file names of a snapshot) that redaction would change
/// and that must never reach a log. Errors and `exit_error` still come from stderr.
pub(crate) fn run_restic_streaming(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, ResticRunError> {
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(spec, &access, |_| {}, StdoutSink::Data(on_line))
}

/// Like [`run_restic_streaming`], but hands stdout to `read` as one reader, for output that is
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

fn run_restic_with<F>(
    spec: &ResticCommandSpec,
    access: &RunAccess<'_>,
    mut on_event: F,
    mut sink: StdoutSink<'_>,
) -> Result<ResticExecutionResult, ResticRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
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
    let mut prepared = build_restic_command(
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

    // Held until restic has ended, so the app-managed binary is not replaced meanwhile; an
    // early return stops restic before the lease ends.
    let _lease = ResticBinaryGate::global().read_for(&spec.restic_binary);
    let mut child = ChildGuard::spawn(&mut prepared.cmd)?;
    // On an early return or a panic it is dropped before `child`, so the pid is forgotten
    // before the process is reaped and its pid can be reused.
    let registration = PidRegistration(cancel);
    let (stdin, stdout, stderr) = {
        let mut started = child.lock();
        if let Some(handle) = cancel {
            handle.set_pid(Some(started.id()));
            if handle.is_cancelled() {
                handle.cancel();
            }
        }
        (
            started.stdin.take(),
            started.stdout.take(),
            started.stderr.take(),
        )
    };

    let mut log = StreamLog::default();
    thread::scope(|scope| {
        // Written from its own thread, so a child that does not read cannot block the run; the
        // pipe closes when the input is written or the child has gone.
        if let (Some(mut pipe), Some(input)) = (stdin, spec.stdin.as_deref()) {
            scope.spawn(move || {
                use std::io::Write;
                // A child that ends early closes the pipe; its exit status tells what happened.
                let _ = pipe.write_all(input);
            });
        }
        let (tx, rx) = mpsc::channel::<(bool, OffsetDateTime, String)>();
        let stderr_tx = tx.clone();
        scope.spawn(move || {
            if let Some(err_stream) = stderr {
                send_lines(err_stream, false, clock, &stderr_tx);
            }
        });
        match (stdout, &mut sink) {
            (Some(mut out_stream), StdoutSink::Reader(read)) => {
                let mut reader = BufReader::new(&mut out_stream);
                read(&mut reader);
                // Unread output is dropped; reading errors end the drain like the end of the output.
                let _ = std::io::copy(&mut reader, &mut std::io::sink());
            }
            (Some(out_stream), StdoutSink::Data(on_line)) => {
                read_lossy_lines(out_stream, |line| {
                    on_line(&line);
                    ControlFlow::Continue(())
                });
            }
            (Some(out_stream), StdoutSink::Log) => {
                let stdout_tx = tx.clone();
                scope.spawn(move || send_lines(out_stream, true, clock, &stdout_tx));
            }
            (None, _) => {}
        }
        drop(tx);
        // Lines of stdout and stderr in the order restic wrote them, each with the time it was
        // read.
        for (is_stdout, at, line) in rx {
            if is_stdout && log.stdout_json_array.is_none() && line.trim_start().starts_with('[') {
                log.stdout_json_array = Some(UnredactedLine(line.clone()));
            }
            let redacted = handle_stream_line(
                &line,
                &secrets_to_redact,
                is_stdout,
                &mut log,
                &mut on_event,
            );
            if !is_stdout {
                log.stderr_lines.push(redacted.clone());
            }
            log.lines.push(redacted);
            log.times.push(at);
        }
    });

    let status = child.wait();
    drop(registration);
    let status = status?;

    let finished_at = clock.now_utc();
    let duration_ms = crate::clock::elapsed_ms(started_at, finished_at);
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
            executable: prepared.executable,
            args: prepared.args,
            env_keys: prepared.env_keys,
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
mod tests {
    use super::{
        ResticStreamEvent, StreamLog, handle_stream_line, json_escaped, quote_shell,
        redact_secrets, send_lines,
    };
    use crate::clock::FakeClock;
    use std::sync::mpsc;
    use time::macros::datetime;

    /// A value `shlex` cannot quote (a NUL byte) is still quoted so that a `'` in it cannot end
    /// the quotes in the shown command.
    #[test]
    fn quote_shell_escapes_quotes_when_shlex_refuses() {
        let quoted = quote_shell("x\u{0}';id;'");
        assert_eq!(quoted, "'x\u{0}'\\'';id;'\\'''");
    }

    #[test]
    fn send_lines_preserves_lines_after_non_utf8_bytes_and_strips_cr() {
        let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
        let (tx, rx) = mpsc::channel();
        let payload = b"prefix \xff invalid\r\n{\"message_type\":\"error\",\"error\":{\"message\":\"boom\"}}\n{\"message_type\":\"summary\",\"files_new\":1}\r\n";
        send_lines(&payload[..], true, &clock, &tx);
        drop(tx);
        let received: Vec<String> = rx.into_iter().map(|(_, _, line)| line).collect();
        assert_eq!(received.len(), 3, "all three lines must arrive");
        assert!(received[0].starts_with("prefix "), "first line lossy");
        assert_eq!(
            received[1],
            r#"{"message_type":"error","error":{"message":"boom"}}"#
        );
        assert_eq!(received[2], r#"{"message_type":"summary","files_new":1}"#);
    }

    #[test]
    fn handle_stream_line_parses_json_before_redacting_json_keyword_secrets() {
        let secrets = ["summary", "error", "1", ":"];
        let mut log = StreamLog::default();
        let mut events = Vec::new();

        let summary_line =
            r#"{"message_type":"summary","files_new":2,"snapshot_id":"snap:summary"}"#;
        let out_summary = handle_stream_line(summary_line, &secrets, true, &mut log, &mut |ev| {
            events.push(ev.clone());
        });
        assert!(
            log.stats.as_ref().is_some_and(|s| s.files_new == 2),
            "summary stats must be parsed even when secret matches JSON keys"
        );
        assert_eq!(
            log.stats.as_ref().and_then(|s| s.snapshot_id.as_deref()),
            Some("snap***REDACTED******REDACTED***")
        );
        assert!(!out_summary.contains("summary"));

        let error_line =
            r#"{"message_type":"error","error":{"message":"failed: error 1"},"item":"/tmp/error"}"#;
        let out_error = handle_stream_line(error_line, &secrets, false, &mut log, &mut |ev| {
            events.push(ev.clone());
        });
        assert_eq!(log.errors.len(), 1, "error must still be extracted");
        assert_eq!(log.errors[0].item.as_deref(), Some("/tmp/***REDACTED***"));
        assert!(!out_error.contains("error"));

        let exit_line = r#"{"message_type":"exit_error","code":1,"message":"Fatal: 1"}"#;
        let _ = handle_stream_line(exit_line, &secrets, false, &mut log, &mut |ev| {
            events.push(ev.clone());
        });
        assert_eq!(
            log.exit_error.as_deref(),
            Some("Fatal***REDACTED*** ***REDACTED***")
        );
        assert!(matches!(
            events.last(),
            Some(ResticStreamEvent::ExitError { code: Some(1), .. })
        ));
    }

    #[test]
    fn redact_secrets_handles_backspace_and_formfeed_in_both_go_and_rfc_json() {
        let secret = "pw\x08mid\x0cend";
        let go_line = r#"{"message":"bad pw\u0008mid\u000cend"}"#;
        let rfc_line = r#"{"message":"bad pw\bmid\fend"}"#;
        assert_eq!(
            redact_secrets(go_line, &[secret]),
            r#"{"message":"bad ***REDACTED***"}"#
        );
        assert_eq!(
            redact_secrets(rfc_line, &[secret]),
            r#"{"message":"bad ***REDACTED***"}"#
        );
        assert_eq!(json_escaped("a<b>&c\x08", true), r"a<b>&c\b");
        assert_eq!(
            json_escaped("a<b>&c\x08", false),
            r"a\u003cb\u003e\u0026c\u0008"
        );
        assert_eq!(
            redact_secrets(r#"{"message":"a<b>&c\b"}"#, &["a<b>&c\x08"]),
            r#"{"message":"***REDACTED***"}"#
        );
    }
}
