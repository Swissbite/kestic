// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination initialization, connection verification, password updates, and preflight reachability checks.

pub mod credentials;
pub mod generic;
pub mod known_hosts;
pub mod local;
pub mod repo_identity;
pub mod s3;
pub mod sftp;
mod sftp_probe;
pub mod types;

use crate::clock::Clock;
use crate::destination::credentials::{BackendCredentials, PreviousSecrets};
use crate::destination::known_hosts::{
    ChangedHostKey, HostKeyCheck, HostKeyError, ScannedHostKey, check_host_key,
};
use crate::destination::repo_identity::RepositoryId;
use crate::destination::sftp::{KnownHostsPaths, SshFailure};
use crate::keys::files::{KeyFilesError, KeyRuntimeDir};
use crate::keys::flow::is_write_refusal_error;
use crate::keys::password::has_edge_whitespace;
use crate::model::{Destination, DestinationKind, normalize_rest_url_to_ascii};
use crate::process::child_guard::ChildGuard;
use crate::process::watchdog::{SharedChild, Watchdog, signal_if_running, wait_shared, wait_try};
use crate::provider::ResolvedRestic;
use crate::restic::gate::ResticBinaryGate;
use crate::restic::{
    ResticCommandSpec, ResticExecutionResult, ResticFailureKind, ResticRunError, ResticRuntime,
    SECRET_KIND_REPO,
};
use crate::secrets::{SecretError, SecretStore, SecretValue};
use crate::snapshot::ResticSnapshot;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

/// Default preflight connect timeout (10 s connect, overall failure <= 15 s).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Longest a connection test waits for restic before it reports that the server does not
/// respond.
const CONNECTION_TEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Errors returned during destination preflight, initialization, connection, or password verification.
#[derive(Debug, Error)]
pub enum DestinationError {
    #[error("destination unreachable: {0}")]
    Unreachable(String),
    #[error("authentication at destination failed: {0}")]
    AuthFailed(String),
    #[error("the server does not respond: {0}")]
    NotResponding(String),
    #[error("wrong repository password")]
    WrongPassword,
    #[error("repository missing: {0}")]
    RepositoryMissing(String),
    #[error("password store error: {0}")]
    Secret(#[from] SecretError),
    #[error("restic invocation failed: {0}")]
    Runner(#[from] ResticRunError),
    /// restic ended with an error; `kind` is how its output was classified for the destination.
    #[error("restic failed (exit {exit_code}): {message}")]
    CommandFailed {
        exit_code: i32,
        message: String,
        kind: ResticFailureKind,
    },
    /// SFTP or local destination folder is not writable (`permission denied` / read-only).
    #[error("destination folder is not writable: {0}")]
    NotWritable(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// No private file for the repository password: `$XDG_RUNTIME_DIR` is missing or unusable.
    #[error("the repository password cannot be passed to restic: {0}")]
    PasswordFile(KeyFilesError),
    /// `restic cat config` succeeded but printed no repository ID; its first output line.
    #[error("restic printed no repository ID: {0}")]
    NoRepositoryId(String),
    /// SFTP: no `known_hosts` file knows the server; the key the server shows.
    #[error("unknown SSH host key of {}", .0.name)]
    HostKeyUnknown(Box<ScannedHostKey>),
    /// SFTP: a `known_hosts` file has another key of the same type for the server.
    #[error("SSH host key changed; the old entry is in {}", .0.file.display())]
    HostKeyChanged(Box<ChangedHostKey>),
    /// SFTP: the server rejected the SSH key (ssh's line).
    #[error("the server rejected the SSH key: {0}")]
    SshKeyRejected(String),
    /// SFTP: the host key could not be checked (jump host, missing tool, unusable paths).
    #[error(transparent)]
    HostKeyCheck(#[from] HostKeyError),
    /// HTTPS/TLS: the server's certificate is not trusted by the system.
    #[error("server certificate is not trusted: {0}")]
    UntrustedTls(String),
}

impl DestinationError {
    /// Whether an SFTP server answered with a host key that is unknown or changed: it is
    /// reachable, but restic must not connect to it.
    fn is_host_key_problem(&self) -> bool {
        matches!(self, Self::HostKeyUnknown(_) | Self::HostKeyChanged(_))
    }

    /// ssh's line when an SFTP server accepted the login but refused the SFTP subsystem: the
    /// server is reached, but offers no SFTP.
    pub fn sftp_unavailable_detail(&self) -> Option<String> {
        match self {
            Self::Unreachable(detail) => sftp::sftp_subsystem_refused(detail),
            _ => None,
        }
    }

    /// Whether the server answered but restic must not connect: an unknown or changed host key,
    /// or a host key that could not be checked for another reason than a missing answer (a jump
    /// host in the ssh configuration, a failing tool). The run stops at the key and says why.
    pub fn stops_at_host_key(&self) -> bool {
        match self {
            Self::HostKeyCheck(err) if err.is_no_answer() => false,
            Self::HostKeyCheck(_) => true,
            other => other.is_host_key_problem(),
        }
    }

    /// Whether the server answered but restic must not connect: an untrusted host key or an
    /// untrusted TLS certificate. The run stops and records why instead of reporting unreachable.
    pub fn stops_before_restic(&self) -> bool {
        self.stops_at_host_key() || matches!(self, Self::UntrustedTls(_))
    }
}

/// The result of [`preflight_check_with_restic`] as reachability: a server with an unknown or
/// changed host key is reachable, and so is one whose key could not be checked for another
/// reason than a missing answer (a jump host in the ssh configuration, a failing tool); the run
/// itself stops at the key and reports why.
pub fn reachability(result: Result<(), DestinationError>) -> Result<(), DestinationError> {
    result.or_else(|err| {
        if err.stops_before_restic() {
            Ok(())
        } else {
            Err(err)
        }
    })
}

/// Mode used when setting up a [`Destination`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationSetupMode {
    /// Create a brand new restic repository (`restic init`).
    InitNew,
    /// Connect to an existing restic repository without modifying it (`restic cat config`).
    ConnectExisting,
}

/// Checks whether `dest` is reachable before launching restic.
///
/// - `Local`: checks that the path exists and is a directory.
/// - `Rest`, `S3`: performs TCP connect + HTTP request within `connect_timeout` (default 10 s).
///   Any HTTP response (including 401/403/404) proves TCP+HTTP reachability.
/// - `Generic`: nothing Kestic can check without restic; passes.
pub fn preflight_check_destination(
    dest: &Destination,
    connect_timeout: Duration,
) -> Result<(), DestinationError> {
    match &dest.kind {
        DestinationKind::Local { path } => {
            if !path.exists() {
                return Err(DestinationError::Unreachable(format!(
                    "folder does not exist: {}",
                    path.display()
                )));
            }
            if !path.is_dir() {
                return Err(DestinationError::Unreachable(format!(
                    "path is not a folder: {}",
                    path.display()
                )));
            }
            Ok(())
        }
        DestinationKind::Rest { url, .. } => {
            let ascii_url = normalize_rest_url_to_ascii(url)
                .map_err(|err| DestinationError::Unreachable(err.to_string()))?;
            http_reachable(&ascii_url, connect_timeout)
        }
        DestinationKind::S3 { endpoint, .. } => {
            let ascii_url = s3::normalized_endpoint(endpoint)
                .map_err(|err| DestinationError::Unreachable(err.to_string()))?;
            http_reachable(&ascii_url, connect_timeout)
        }
        // Only restic can reach these backends: see [`preflight_check_with_restic`].
        DestinationKind::Sftp { .. } | DestinationKind::Generic { .. } => Ok(()),
    }
}

/// The pre-check before a run: [`preflight_check_destination`], and for a destination that only
/// restic can reach (SFTP, generic form) `restic cat --no-lock config` with the stored
/// credentials; for SFTP the host key check comes first, and both together stop after
/// `CONNECTION_TEST_TIMEOUT`. A destination that does not answer or cannot be reached fails,
/// and so does an unknown or changed SFTP host key (restic does not start); every other answer
/// (no repository, wrong password, refused login) is left to the run, which reports it. A host
/// key that could not be checked stops restic too; [`reachability`] tells it from a server that
/// cannot be reached.
pub fn preflight_check_with_restic(
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
) -> Result<(), DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;
    if !dest.kind.needs_restic_preflight() {
        return Ok(());
    }
    let started = Instant::now();
    verify_sftp_host_key(dest, runtime.ssh_config)?;
    // A locked password store says nothing about the destination; the run reports it.
    let Ok(backend) = BackendCredentials::load_stored(dest, runtime.secret_store) else {
        return Ok(());
    };
    let probe = ProbeRuntime {
        // The time left after the host key check.
        timeout: Some(
            CONNECTION_TEST_TIMEOUT
                .saturating_sub(started.elapsed())
                .max(Duration::from_secs(1)),
        ),
        host_key_checked: true,
        ..ProbeRuntime::preflight(runtime)
    };
    let result = probe_repository_with(dest, &backend, probe).map(|_| ());
    match result {
        Err(
            err @ (DestinationError::Unreachable(_)
            | DestinationError::NotResponding(_)
            | DestinationError::HostKeyUnknown(_)
            | DestinationError::HostKeyChanged(_)),
        ) => Err(err),
        _ => Ok(()),
    }
}

/// For an SFTP destination: compares the key the server shows with the `known_hosts` files
/// before restic connects, with ssh reading `ssh_config` (see [`KnownHostsPaths::ssh_config`]).
/// A server that shows no key is left to restic, which reports why.
pub(crate) fn verify_sftp_host_key(
    dest: &Destination,
    ssh_config: Option<&Path>,
) -> Result<(), DestinationError> {
    let DestinationKind::Sftp {
        host, port, user, ..
    } = &dest.kind
    else {
        return Ok(());
    };
    let paths = KnownHostsPaths::from_env()
        .map_err(HostKeyError::from)?
        .with_ssh_config(ssh_config);
    match check_host_key(host, *port, user, &paths, known_hosts::SCAN_TIMEOUT)? {
        HostKeyCheck::Known | HostKeyCheck::NoKey(_) => Ok(()),
        HostKeyCheck::Unknown(key) => Err(DestinationError::HostKeyUnknown(Box::new(key))),
        HostKeyCheck::Changed(file) => Err(DestinationError::HostKeyChanged(file)),
    }
}

/// Any HTTP answer from `url` within `connect_timeout` (plus 2 s for the answer).
fn http_reachable(url: &str, connect_timeout: Duration) -> Result<(), DestinationError> {
    let tls_config = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls_config)
        .timeout_connect(Some(connect_timeout))
        .timeout_global(Some(connect_timeout + Duration::from_secs(2)))
        .http_status_as_error(false)
        // Any HTTP status (including 3xx redirects, which may carry unescaped/IDN Location
        // headers) proves TCP+TLS+HTTP reachability for preflight.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);

    agent.get(url).call().map(|_| ()).map_err(|err| {
        let msg = err.to_string();
        let lower = msg.to_lowercase();
        if lower.contains("certificate verify failed")
            || lower.contains("unknown issuer")
            || lower.contains("self-signed certificate")
            || lower.contains("x509: certificate signed by unknown authority")
        {
            DestinationError::UntrustedTls(msg)
        } else {
            DestinationError::Unreachable(msg)
        }
    })
}

/// Whether a repository exists at a destination (see [`probe_repository`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryProbe {
    /// No repository yet: `init` can create one.
    Missing,
    /// The S3 bucket does not exist yet: `init` creates it together with the repository.
    BucketMissing,
    /// A repository is already there.
    Exists,
}

/// Checks with the backend credentials, but without a repository password, whether a
/// repository exists at `dest`: runs `restic cat --no-lock config` with a random password, so
/// a wrong login is found before anything is created. Writes nothing.
pub fn probe_repository(
    dest: &Destination,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<RepositoryProbe, DestinationError> {
    probe_repository_with(dest, backend, ProbeRuntime::connection_test(runtime))
}

/// Checks whether a new repository can be created at `dest`: verifies no repository exists yet
/// and, for SFTP destinations, checks writability in the target path without leaving files behind.
pub fn probe_new_repository(
    dest: &Destination,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<RepositoryProbe, DestinationError> {
    let probe = match probe_repository(dest, backend, runtime) {
        Ok(probe) => probe,
        Err(
            DestinationError::CommandFailed { message, .. }
            | DestinationError::AuthFailed(message)
            | DestinationError::Unreachable(message),
        ) if matches!(dest.kind, DestinationKind::Sftp { .. })
            && is_permission_denied_error(&message) =>
        {
            return Err(DestinationError::NotWritable(message));
        }
        Err(err) => return Err(err),
    };
    if probe == RepositoryProbe::Missing
        && let DestinationKind::Sftp {
            host,
            port,
            user,
            path,
        } = &dest.kind
    {
        sftp_probe::probe_sftp_writable(
            host,
            *port,
            user,
            path,
            CONNECTION_TEST_TIMEOUT,
            runtime.ssh_config,
        )?;
    }
    Ok(probe)
}

/// Whether restic's raw error message indicates a filesystem permission or read-only refusal
/// rather than an SSH login rejection.
pub(crate) fn is_permission_denied_error(detail: &str) -> bool {
    if detail
        .lines()
        .any(|line| line.trim_start().starts_with("subprocess ssh:"))
    {
        return false;
    }
    detail.lines().any(|line| {
        let Some((_, tail)) = line.trim().rsplit_once(": ") else {
            return false;
        };
        let reason = tail.trim().trim_end_matches('.').to_ascii_lowercase();
        let sftp_reason = reason
            .strip_suffix(" (ssh_fx_permission_denied)")
            .or_else(|| reason.strip_suffix(" (ssh_fx_failure)"))
            .unwrap_or(&reason)
            .trim()
            .trim_matches('"');
        matches!(
            sftp_reason,
            "permission denied" | "read-only file system" | "read only file system"
        ) || reason.ends_with("(ssh_fx_permission_denied)")
    })
}

fn probe_repository_with(
    dest: &Destination,
    backend: &BackendCredentials,
    probe: ProbeRuntime<'_>,
) -> Result<RepositoryProbe, DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;
    let throwaway = SecretValue::from_str_secret(
        crate::model::RunId::generate()
            .map_err(|e| std::io::Error::other(e.to_string()))?
            .as_str(),
    );
    let res = run_with_temp_repo_password_file(
        dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &throwaway,
        backend,
        probe,
    )?
    .result;
    match res.presentation.kind {
        ResticFailureKind::None | ResticFailureKind::WrongPassword => Ok(RepositoryProbe::Exists),
        ResticFailureKind::RepositoryMissing
            if is_missing_bucket(res.presentation.raw_detail.as_deref().unwrap_or_default()) =>
        {
            Ok(RepositoryProbe::BucketMissing)
        }
        ResticFailureKind::RepositoryMissing => Ok(RepositoryProbe::Missing),
        _ => Err(map_execution_failure(dest, &res)),
    }
}

/// How a repository password reaches a restic probe process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoPasswordDelivery {
    /// Through a `0600` file passed via `--password-file` (used for `init`).
    File,
    /// Through `RESTIC_PASSWORD_COMMAND` reading a `0600` file (matching runtime delivery).
    Command,
    /// Directly through `RESTIC_PASSWORD` in the child environment (when edge whitespace would be
    /// trimmed by `--password-file` / `RESTIC_PASSWORD_COMMAND`).
    Env,
}

/// Outcome of verifying and storing an updated repository password.
#[derive(Debug)]
pub struct PasswordUpdateResult {
    pub repository_id: Option<RepositoryId>,
    pub used_env_password: bool,
}

/// A repository that `init` created or `cat config` opened.
#[derive(Debug)]
pub struct PreparedRepository {
    pub execution: ResticExecutionResult,
    /// The repository ID restic printed (`init --json`, `cat config`); `None` when its output
    /// held none.
    pub repository_id: Option<RepositoryId>,
    /// Whether `RESTIC_PASSWORD` fallback in the child environment was required to open it.
    pub used_env_password: bool,
}

/// Runs `init` or `cat config` for `dest` without saving anything.
///
/// Uses `--password-file` inside a private `0700` temp directory, so no password ever appears in
/// `/proc/<pid>/cmdline`.
pub fn prepare_repository(
    dest: &Destination,
    mode: DestinationSetupMode,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<PreparedRepository, DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;

    let out = run_with_temp_repo_password_file(
        dest,
        mode_subcommand(mode),
        repo_password,
        backend,
        ProbeRuntime::setup(mode, runtime),
    )?;

    if out.result.exit_code != 0 {
        if mode == DestinationSetupMode::InitNew
            && out.result.exit_code == 1
            && matches!(
                dest.kind,
                DestinationKind::Sftp { .. } | DestinationKind::Local { .. }
            )
            && !matches!(
                out.result.presentation.kind,
                ResticFailureKind::HostKeyUnknown | ResticFailureKind::HostKeyChanged
            )
        {
            let detail = out.result.presentation.detail_or_summary();
            if is_permission_denied_error(&detail) {
                return Err(DestinationError::NotWritable(detail));
            }
        }
        return Err(map_execution_failure(dest, &out.result));
    }
    let repository_id = match (mode, out.repository_id) {
        // `init --json` names the ID but not the format version.
        (DestinationSetupMode::InitNew, Some(id)) => Some(with_version_from_config(
            dest,
            repo_password,
            backend,
            runtime,
            id,
        )),
        (_, id) => id,
    };
    Ok(PreparedRepository {
        execution: out.result,
        repository_id,
        used_env_password: false,
    })
}

/// Connects an existing repository, trying `RESTIC_PASSWORD_COMMAND` first and falling back once
/// to `RESTIC_PASSWORD` in the child environment on Exit 12 / empty-password whitespace refusal.
pub fn prepare_connect_with_fallback(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<PreparedRepository, DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;
    let args = mode_subcommand(DestinationSetupMode::ConnectExisting);
    let probe = ProbeRuntime::setup(DestinationSetupMode::ConnectExisting, runtime);
    let mut out = run_with_repo_password(
        dest,
        args.clone(),
        repo_password,
        backend,
        probe,
        RepoPasswordDelivery::Command,
    )?;
    let mut used_env_password = false;
    if should_retry_with_env(&out, repo_password) {
        out = run_with_repo_password(
            dest,
            args,
            repo_password,
            backend,
            probe,
            RepoPasswordDelivery::Env,
        )?;
        used_env_password = true;
    }
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    Ok(PreparedRepository {
        repository_id: out.repository_id,
        execution: out.result,
        used_env_password,
    })
}

/// Checks whether locking the existing repository of `dest` fails with a write refusal (read-only
/// filesystem, HTTP 403/405, SFTP permission denied), by running `restic cat config` without
/// `--no-lock`. Returns `false` if the repository is writable or if another error (wrong password,
/// active lock Exit 11, network error, cancellation) prevented testing.
pub fn is_repository_write_refused(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
    via_env: bool,
) -> bool {
    let delivery = if via_env {
        RepoPasswordDelivery::Env
    } else {
        RepoPasswordDelivery::Command
    };
    let args = vec!["cat".to_string(), "config".to_string()];
    let Ok(out) = run_with_repo_password(
        dest,
        args,
        repo_password,
        backend,
        ProbeRuntime::connection_test(runtime),
        delivery,
    ) else {
        return false;
    };
    if out.result.cancelled || out.result.exit_code == 0 || out.result.exit_code == 12 {
        return false;
    }
    if out.result.exit_code == 11 {
        return local::is_local_repo_unwritable(dest);
    }
    is_write_refusal_error(&out.result.log_lines.join("\n"))
}

/// `id` with the format version `restic cat config` names for the new repository; unchanged when
/// that read fails.
fn with_version_from_config(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
    id: RepositoryId,
) -> RepositoryId {
    let read = run_with_temp_repo_password_file(
        dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        repo_password,
        backend,
        ProbeRuntime::setup(DestinationSetupMode::ConnectExisting, runtime),
    );
    match read {
        Ok(out) if out.result.exit_code == 0 => {
            let version = out.repository_id.and_then(|read| read.format_version());
            id.with_format_version(version)
        }
        _ => id,
    }
}

/// Sets up a destination (either `init` or `connect`) and persists secrets ONLY on success; when
/// a password store write fails, the entries written before get their previous values back.
pub fn setup_destination(
    dest: &Destination,
    mode: DestinationSetupMode,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<PreparedRepository, DestinationError> {
    let prepared = match mode {
        DestinationSetupMode::InitNew => {
            prepare_repository(dest, mode, repo_password, backend, runtime)?
        }
        DestinationSetupMode::ConnectExisting => {
            prepare_connect_with_fallback(dest, repo_password, backend, runtime)?
        }
    };
    let mut previous = PreviousSecrets::new(dest);
    previous.replace(runtime.secret_store, SECRET_KIND_REPO, repo_password)?;
    match backend.persist(dest, runtime.secret_store) {
        Ok(_) => Ok(prepared),
        Err(err) => {
            previous.restore(runtime.secret_store);
            Err(err.into())
        }
    }
}

/// Lists the snapshots of the existing repository of `dest` with `repo_password` using `via_env`
/// delivery (`RESTIC_PASSWORD` env if true, `RESTIC_PASSWORD_COMMAND` if false).
pub fn list_snapshots_with_password_delivery(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
    via_env: bool,
) -> Result<Vec<ResticSnapshot>, DestinationError> {
    let delivery = if via_env {
        RepoPasswordDelivery::Env
    } else {
        RepoPasswordDelivery::Command
    };
    let out = run_with_repo_password(
        dest,
        crate::backup::snapshots_args(&[]),
        repo_password,
        backend,
        ProbeRuntime::connection_test(runtime),
        delivery,
    )?;
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    let unreadable = |message: String| DestinationError::CommandFailed {
        exit_code: 0,
        message,
        kind: ResticFailureKind::GenericFailure,
    };
    let line = out
        .json_array
        .ok_or_else(|| unreadable("restic printed no snapshot list".to_string()))?;
    serde_json::from_str(line.trim()).map_err(|e| unreadable(format!("snapshot list: {e}")))
}

/// Runs a read subcommand (e.g. `dump --no-lock`) with `repo_password` using `via_env` delivery.
pub(crate) fn dump_with_password_delivery(
    dest: &Destination,
    subcommand_args: Vec<String>,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
    max_bytes: u64,
    via_env: bool,
) -> Result<Vec<u8>, DestinationError> {
    let delivery = if via_env {
        RepoPasswordDelivery::Env
    } else {
        RepoPasswordDelivery::Command
    };
    let mut probe = ProbeRuntime::connection_test(runtime);
    probe.max_stdout_bytes = Some(max_bytes.saturating_add(1));
    let out = run_with_repo_password(
        dest,
        subcommand_args,
        repo_password,
        backend,
        probe,
        delivery,
    )?;
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    Ok(out.stdout_bytes)
}

/// Lists the snapshots of the existing repository of `dest` with `repo_password`, within the time
/// limit of a connection test. Output without a JSON list is a failure, not an empty repository.
pub fn list_snapshots_with_password(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<Vec<ResticSnapshot>, DestinationError> {
    list_snapshots_with_password_delivery(dest, repo_password, backend, runtime, false)
}

/// Connection test of an existing repository using explicit `delivery`.
pub fn check_existing_repository_with_delivery(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
    delivery: RepoPasswordDelivery,
) -> Result<RepositoryId, DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;
    let out = run_with_repo_password(
        dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        repo_password,
        backend,
        ProbeRuntime::connection_test(runtime),
        delivery,
    )?;
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    out.repository_id.ok_or_else(|| {
        DestinationError::NoRepositoryId(out.result.log_lines.first().cloned().unwrap_or_default())
    })
}

/// Connection test of an existing repository: tries `RESTIC_PASSWORD_COMMAND` first and falls back
/// once to `RESTIC_PASSWORD` in the child environment on Exit 12 / empty-password whitespace refusal.
pub fn check_existing_repository_with_fallback(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<(RepositoryId, bool), DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;
    let args = mode_subcommand(DestinationSetupMode::ConnectExisting);
    let probe = ProbeRuntime::connection_test(runtime);
    let mut out = run_with_repo_password(
        dest,
        args.clone(),
        repo_password,
        backend,
        probe,
        RepoPasswordDelivery::Command,
    )?;
    let mut used_env = false;
    if should_retry_with_env(&out, repo_password) {
        out = run_with_repo_password(
            dest,
            args,
            repo_password,
            backend,
            probe,
            RepoPasswordDelivery::Env,
        )?;
        used_env = true;
    }
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    let id = out.repository_id.ok_or_else(|| {
        DestinationError::NoRepositoryId(out.result.log_lines.first().cloned().unwrap_or_default())
    })?;
    Ok((id, used_env))
}

/// Connection test of an existing repository: checks reachability, the backend login and
/// `repo_password` with `restic cat --no-lock config`, within `CONNECTION_TEST_TIMEOUT`, and
/// returns the repository ID. Saves nothing.
pub fn check_existing_repository(
    dest: &Destination,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
) -> Result<RepositoryId, DestinationError> {
    check_existing_repository_with_delivery(
        dest,
        repo_password,
        backend,
        runtime,
        RepoPasswordDelivery::Command,
    )
}

/// Verifies `candidate_password` against an existing repository without running `restic key`,
/// and updates the stored secret in `runtime.secret_store` only if verification succeeds;
/// returns the repository ID restic printed and whether `RESTIC_PASSWORD` fallback was needed.
pub fn verify_and_update_stored_password(
    dest: &Destination,
    candidate_password: &SecretValue,
    runtime: &ResticRuntime<'_>,
) -> Result<PasswordUpdateResult, DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;

    let secret_store = runtime.secret_store;
    let backend = BackendCredentials::load_stored(dest, secret_store)?;
    let args = mode_subcommand(DestinationSetupMode::ConnectExisting);
    let probe = ProbeRuntime::connection_test(runtime);

    let mut res = run_with_repo_password(
        dest,
        args.clone(),
        candidate_password,
        &backend,
        probe,
        RepoPasswordDelivery::Command,
    )?;
    let mut used_env_password = false;
    if should_retry_with_env(&res, candidate_password) {
        res = run_with_repo_password(
            dest,
            args,
            candidate_password,
            &backend,
            probe,
            RepoPasswordDelivery::Env,
        )?;
        used_env_password = true;
    }

    if res.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &res.result));
    }

    secret_store.set_secret(dest.id.as_str(), SECRET_KIND_REPO, candidate_password)?;
    Ok(PasswordUpdateResult {
        repository_id: res.repository_id,
        used_env_password,
    })
}

/// Removes all Secret Service entries belonging to `dest`.
pub fn remove_destination_secrets(
    dest: &Destination,
    secret_store: &dyn SecretStore,
) -> Result<(), SecretError> {
    secret_store.delete_secret(dest.id.as_str(), SECRET_KIND_REPO)?;
    BackendCredentials::delete_all(dest, secret_store)
}

/// The arguments of `restic init`.
pub(crate) fn init_args() -> Vec<String> {
    vec!["init".to_string()]
}

/// The arguments of `restic cat config`, which reads the repository without a lock.
pub(crate) fn cat_config_args() -> Vec<String> {
    vec![
        "cat".to_string(),
        "--no-lock".to_string(),
        "config".to_string(),
    ]
}

fn mode_subcommand(mode: DestinationSetupMode) -> Vec<String> {
    match mode {
        DestinationSetupMode::InitNew => init_args(),
        DestinationSetupMode::ConnectExisting => cat_config_args(),
    }
}

fn map_execution_failure(dest: &Destination, res: &ResticExecutionResult) -> DestinationError {
    let detail = res.presentation.detail_or_summary();
    let sftp = crate::restic::Transport::of(&dest.kind) == crate::restic::Transport::Sftp;
    match res.presentation.kind {
        ResticFailureKind::WrongPassword => DestinationError::WrongPassword,
        ResticFailureKind::RepositoryMissing => DestinationError::RepositoryMissing(detail),
        ResticFailureKind::BackendAuthFailed
            if sftp && sftp::ssh_failure(&detail).is_some_and(|f| f.is_key_rejected()) =>
        {
            DestinationError::SshKeyRejected(detail)
        }
        ResticFailureKind::BackendAuthFailed => DestinationError::AuthFailed(detail),
        ResticFailureKind::CertificateUntrusted => DestinationError::UntrustedTls(detail),
        ResticFailureKind::DestinationUnreachable | ResticFailureKind::DnsResolutionFailed => {
            DestinationError::Unreachable(detail)
        }
        _ => DestinationError::CommandFailed {
            exit_code: res.exit_code,
            message: detail,
            kind: res.presentation.kind.clone(),
        },
    }
}

#[derive(Clone, Copy)]
struct ProbeRuntime<'a> {
    resolved: &'a ResolvedRestic,
    kestic_binary: &'a Path,
    clock: &'a dyn Clock,
    cache_dir: Option<&'a Path>,
    runtime_dir: Option<&'a Path>,
    ssh_config: Option<&'a Path>,
    /// restic is stopped after this time and the server counts as not responding.
    timeout: Option<Duration>,
    /// With a time limit: a connection error restic keeps retrying (refused, reset, DNS) also
    /// stops restic at once. A refused login or a missing repository always does.
    stop_on_unreachable: bool,
    /// The SFTP host key was checked just before; otherwise it is checked before restic starts.
    host_key_checked: bool,
    /// Optional cap on standard output bytes read by [`execute_probe_command`].
    max_stdout_bytes: Option<u64>,
}

impl<'a> ProbeRuntime<'a> {
    fn without_timeout(runtime: &ResticRuntime<'a>) -> Self {
        Self {
            resolved: runtime.resolved,
            kestic_binary: runtime.kestic_binary,
            clock: runtime.clock,
            cache_dir: runtime.cache_dir,
            runtime_dir: runtime.runtime_dir,
            ssh_config: runtime.ssh_config,
            timeout: None,
            stop_on_unreachable: false,
            host_key_checked: false,
            max_stdout_bytes: None,
        }
    }

    /// A user waits for the answer: every error restic would keep retrying ends the test.
    fn connection_test(runtime: &ResticRuntime<'a>) -> Self {
        Self {
            timeout: Some(CONNECTION_TEST_TIMEOUT),
            stop_on_unreachable: true,
            ..Self::without_timeout(runtime)
        }
    }

    /// The check before a run: a connection error may pass while restic retries, so only the
    /// time limit decides that the destination cannot be reached.
    fn preflight(runtime: &ResticRuntime<'a>) -> Self {
        Self {
            timeout: Some(CONNECTION_TEST_TIMEOUT),
            ..Self::without_timeout(runtime)
        }
    }

    /// Connecting only reads the repository config, so it gets the connection test's time limit
    /// and early stop: restic would otherwise retry a revoked key or a deleted bucket for
    /// minutes while the caller waits. `init` fails at once and writes, so it runs to its end.
    fn setup(mode: DestinationSetupMode, runtime: &ResticRuntime<'a>) -> Self {
        match mode {
            DestinationSetupMode::InitNew => Self::without_timeout(runtime),
            DestinationSetupMode::ConnectExisting => Self::connection_test(runtime),
        }
    }
}

/// The result of one probe and the repository ID in restic's output, if any.
#[derive(Debug)]
struct ProbeOutput {
    result: ResticExecutionResult,
    repository_id: Option<RepositoryId>,
    /// The first line of standard output that starts a JSON list.
    json_array: Option<String>,
    stdout_bytes: Vec<u8>,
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
            && out.result.log_lines.iter().any(|l| {
                l.to_ascii_lowercase()
                    .contains("empty password is not allowed")
            }))
}

fn run_with_temp_repo_password_file(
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

fn run_with_repo_password(
    dest: &Destination,
    subcommand_args: Vec<String>,
    repo_password: &SecretValue,
    backend: &BackendCredentials,
    probe: ProbeRuntime<'_>,
    delivery: RepoPasswordDelivery,
) -> Result<ProbeOutput, DestinationError> {
    crate::restic::refuse_credentials_not_entered(dest, backend)
        .map_err(DestinationError::Runner)?;
    // Without Kestic's own credentials restic would fall back to the user's credential files
    // and send their keys to this endpoint.
    if dest.kind.falls_back_to_user_credentials()
        && let Some(kind) = backend.first_missing(&dest.kind)
    {
        return Err(DestinationError::Runner(
            ResticRunError::MissingBackendSecret {
                destination: dest.id.clone(),
                kind,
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
    // The check before a run checked the host key just before; a connection test or setup checks
    // it here, and again when ssh refused it.
    let check_host_key_here = !probe.host_key_checked;
    if check_host_key_here {
        verify_sftp_host_key(dest, probe.ssh_config)?;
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
            let runtime_dir = KeyRuntimeDir::open(probe.runtime_dir.map(Path::as_os_str))
                .map_err(DestinationError::PasswordFile)?;
            let pw_file = runtime_dir
                .write_stored_password(repo_password)
                .map_err(DestinationError::PasswordFile)?;
            let path = pw_file.path().to_string_lossy().into_owned();
            if delivery == RepoPasswordDelivery::Command {
                pw_cmd = Some(format!("cat {}", crate::restic::quote_shell(&path)));
            } else {
                args.push("--password-file".to_string());
                args.push(path);
            }
            // Keep `pw_file` alive until `execute_probe_command` completes.
            _pw_file = Some(pw_file);
        }

        let spec = ResticCommandSpec::for_destination(
            &probe.resolved.binary,
            probe.kestic_binary,
            dest,
            args,
        )
        .with_cache_dir(probe.cache_dir)
        .with_ssh_config(probe.ssh_config);

        execute_probe_command(
            &spec,
            repo_password,
            backend,
            probe.clock,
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
        verify_sftp_host_key(dest, probe.ssh_config)?;
    }
    // A refused key or missing SFTP subsystem is recovered from ssh when restic exited first.
    if let Ok(ProbeOutput { result, .. }) = &mut res
        && let Some(failure) = sftp_session_failure(dest, result, probe.ssh_config)
    {
        match failure {
            SshFailure::KeyRejected(line) => {
                return Err(DestinationError::SshKeyRejected(line));
            }
            SshFailure::HostKeyVerificationFailed(_) | SshFailure::HostKeyChanged(_)
                if check_host_key_here =>
            {
                verify_sftp_host_key(dest, probe.ssh_config)?;
            }
            SshFailure::SubsystemRefused(line) => {
                result.presentation.kind = ResticFailureKind::DestinationUnreachable;
                result.presentation.raw_detail = Some(line);
            }
            _ => {}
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
    if let Some(SshFailure::KeyRejected(line)) = sftp_session_failure(dest, &result, ssh_config) {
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
        .is_some_and(|d| d.contains(crate::restic::SFTP_SESSION_NOT_STARTED));
    if !session_ended {
        return None;
    }
    let paths = KnownHostsPaths::from_env()
        .ok()?
        .with_ssh_config(ssh_config);
    known_hosts::login_failure(host, *port, user, &paths)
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

fn apply_repo_password_delivery(
    cmd: &mut Command,
    env_keys: &mut Vec<String>,
    limits: ProbeLimits<'_>,
    repo_password: &SecretValue,
) -> Result<(), DestinationError> {
    match limits.delivery {
        RepoPasswordDelivery::Env => {
            cmd.env("RESTIC_PASSWORD", repo_password.as_str()?);
            env_keys.push("RESTIC_PASSWORD".to_string());
        }
        RepoPasswordDelivery::Command => {
            if let Some(pw_cmd) = limits.password_command {
                cmd.env("RESTIC_PASSWORD_COMMAND", pw_cmd);
                env_keys.push("RESTIC_PASSWORD_COMMAND".to_string());
            }
        }
        RepoPasswordDelivery::File => {}
    }
    Ok(())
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
    let mut cmd = Command::new(&spec.restic_binary);
    cmd.args(spec.restic_argv())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("RESTIC_PASSWORD_COMMAND");
    crate::restic::remove_inherited_restic_access(&mut cmd);

    let mut env_keys = crate::restic::apply_backend_env(&mut cmd, spec, backend)?;
    apply_repo_password_delivery(&mut cmd, &mut env_keys, limits, repo_password)?;

    let mut secrets_to_redact = vec![repo_password.as_str()?];
    secrets_to_redact.extend(backend.redaction_values());

    // Its own process group, so stopping it also reaches processes the backend started below
    // restic that could keep its output open.
    cmd.process_group(0);
    // Held until restic has ended, so the app-managed binary is not replaced meanwhile; an
    // early return stops restic before the lease ends.
    let _lease = ResticBinaryGate::global().read_for(&spec.restic_binary);
    let mut guard = ChildGuard::spawn(&mut cmd)?;
    let (stdout, stderr) = {
        let mut started = guard.lock();
        (started.stdout.take(), started.stderr.take())
    };
    let child: SharedChild = guard.shared();
    let watchdog = timeout.map(|limit| Watchdog::start(Arc::clone(&child), limit, KILL_GRACE));
    let max_stdout = limits.max_stdout_bytes;
    let stdout_reader = stdout.map(|mut out| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = match max_stdout {
                Some(cap) => out.take(cap).read_to_end(&mut buf),
                None => out.read_to_end(&mut buf),
            };
            buf
        })
    });
    let (stderr_lines, abort_line, gave_up_reading) = read_probe_stderr(
        stderr,
        &child,
        watchdog.as_ref(),
        timeout,
        limits.stop_on_unreachable,
        &secrets_to_redact,
    );
    // An early stop that restic ignores ends with the watchdog's time limit; the conclusive
    // error found before stays the answer.
    let status = wait_shared(&child)?;
    guard.mark_waited();
    let timed_out = watchdog.is_some_and(Watchdog::stop);
    if timed_out && abort_line.is_none() {
        return Err(DestinationError::NotResponding(format!(
            "restic did not finish within {} s",
            timeout.unwrap_or_default().as_secs()
        )));
    }
    // Output held open by a left-behind process is not waited for.
    let stdout_bytes = stdout_reader
        .filter(|h| !gave_up_reading || h.is_finished())
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let finished_at = clock.now_utc();
    let duration_ms = crate::clock::elapsed_ms(started_at, finished_at);
    let exit_code = if abort_line.is_some() {
        1
    } else {
        status.code().unwrap_or(1)
    };

    let stdout_raw =
        crate::restic::redact_secrets(&String::from_utf8_lossy(&stdout_bytes), &secrets_to_redact);
    let stderr_raw = stderr_lines.join("\n");

    let mut exit_error_msg: Option<String> = abort_line;
    if exit_error_msg.is_none() {
        for line in stderr_raw.lines().chain(stdout_raw.lines()) {
            if let Ok(crate::restic::ResticStreamEvent::ExitError { message, .. }) =
                crate::restic::parse_json_line(line)
            {
                exit_error_msg = Some(message);
            }
        }
    }

    let presentation = classify_probe(
        spec.transport,
        exit_code,
        exit_error_msg.as_deref(),
        &stderr_raw,
    );

    // Read before redaction: a short password could be part of the ID or of the
    // snapshot JSON, and redacting it there would change what was listed.
    let stdout_unredacted = String::from_utf8_lossy(&stdout_bytes);
    let repository_id = (exit_code == 0)
        .then(|| RepositoryId::from_cat_config(&stdout_unredacted).ok())
        .flatten();
    let json_array = stdout_unredacted
        .lines()
        .find(|line| line.trim_start().starts_with('['))
        .map(ToOwned::to_owned);
    let mut log_lines: Vec<String> = stdout_raw.lines().map(ToOwned::to_owned).collect();
    log_lines.extend(stderr_lines);
    let log_times = vec![finished_at; log_lines.len()];

    let result = ResticExecutionResult {
        exit_code,
        cancelled: false,
        presentation,
        stats: None,
        command_record: crate::model::CommandRecord {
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
    Ok(ProbeOutput {
        result,
        repository_id,
        json_array,
        stdout_bytes,
    })
}

fn read_probe_stderr(
    stderr: Option<std::process::ChildStderr>,
    child: &SharedChild,
    watchdog: Option<&Watchdog>,
    timeout: Option<Duration>,
    stop_on_unreachable: bool,
    secrets_to_redact: &[&str],
) -> (Vec<String>, Option<String>, bool) {
    let mut stderr_lines = Vec::new();
    let mut abort_line: Option<String> = None;
    let lines = stderr.map(|err| {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            // Lines are read as bytes: one line that is no UTF-8 must not end the reading early.
            for raw in BufReader::new(err).split(b'\n').map_while(Result::ok) {
                if tx.send(raw).is_err() {
                    break;
                }
            }
        });
        rx
    });
    let mut gave_up_reading = false;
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
            let line = String::from_utf8_lossy(&raw);
            let redacted = crate::restic::redact_secrets(&line, secrets_to_redact);
            // Only a read with a time limit stops restic early; `init` runs to its end.
            let conclusive = timeout
                .and_then(|_| conclusive_retry_error(&redacted))
                .filter(|error| stop_on_unreachable || !is_connection_error(error))
                .map(ToOwned::to_owned);
            stderr_lines.push(redacted);
            if let Some(error) = conclusive {
                // restic would retry this for many minutes; for a test the answer is known.
                let _ = signal_if_running(child, crate::restic::send_sigterm_to_group);
                abort_line = Some(error);
                break;
            }
        }
    }
    (stderr_lines, abort_line, gave_up_reading)
}

/// Whether a restic message says the S3 bucket does not exist; the repository address restic
/// repeats in its messages does not count (a bucket may be called `nosuchbucket`).
fn is_missing_bucket(message: &str) -> bool {
    let text = crate::restic::without_locations(&message.to_lowercase());
    text.contains("bucket does not exist") || text.contains("nosuchbucket")
}

/// How a probe sees restic's result: like a run, except that a missing S3 bucket means «no
/// repository yet» (`init` creates the bucket).
fn classify_probe(
    transport: crate::restic::Transport,
    exit_code: i32,
    exit_error_msg: Option<&str>,
    raw_stderr: &str,
) -> crate::restic::ErrorPresentation {
    let mut presentation = crate::restic::classify_exit_for(
        transport,
        exit_code,
        exit_error_msg,
        Vec::new(),
        raw_stderr,
    );
    if exit_code == 1 && is_missing_bucket(&presentation.detail_or_summary()) {
        presentation.kind = ResticFailureKind::RepositoryMissing;
    }
    if presentation.kind == ResticFailureKind::GenericFailure
        && let Some(rclone) = rclone_failure(exit_error_msg, raw_stderr)
    {
        return rclone;
    }
    presentation
}

/// When restic reports only that rclone ended («error talking HTTP to rclone»), the reason is in
/// rclone's own lines (`rclone: … CRITICAL: …`): their classification, if it names a cause.
fn rclone_failure(
    exit_error_msg: Option<&str>,
    raw_stderr: &str,
) -> Option<crate::restic::ErrorPresentation> {
    let restic_says_rclone_ended = exit_error_msg
        .unwrap_or(raw_stderr)
        .contains("error talking HTTP to rclone");
    if !restic_says_rclone_ended {
        return None;
    }
    raw_stderr
        .lines()
        .filter(|line| line.trim_start().starts_with("rclone:"))
        .map(|line| crate::restic::classify_exit(1, Some(line), Vec::new(), ""))
        .find(|p| p.kind != ResticFailureKind::GenericFailure)
}

/// How long a process stopped with SIGTERM gets to end before SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(2);

/// Whether `error` (from [`conclusive_retry_error`]) says the server could not be reached, as
/// opposed to a refused login or a missing repository.
fn is_connection_error(error: &str) -> bool {
    matches!(
        classify_probe(crate::restic::Transport::Other, 1, Some(error), "").kind,
        ResticFailureKind::DestinationUnreachable | ResticFailureKind::DnsResolutionFailed
    )
}

/// Extracts the trailing error reason from a restic retry stderr line
/// (`<op> returned error, retrying after <duration>: <error>`), ignoring `subprocess ...` lines.
pub(crate) fn retry_error_reason(line: &str) -> Option<&str> {
    // A line of ssh, such as the server's banner, is no retry of restic.
    if line.trim_start().starts_with("subprocess ") {
        return None;
    }
    // Only the trailing error is classified and reported; the random duration could look like an
    // HTTP status.
    line.split_once("retrying after ")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map(|(_, error)| error)
}

/// The error of a restic line that announces a retry of an error that will not go away by
/// waiting: the backend rejected the login, the bucket does not exist, the server cannot be
/// reached, or the repository refused writes (e.g. HTTP 403/405).
fn conclusive_retry_error(line: &str) -> Option<&str> {
    let error = retry_error_reason(line)?;
    (matches!(
        classify_probe(crate::restic::Transport::Other, 1, Some(error), "").kind,
        ResticFailureKind::BackendAuthFailed
            | ResticFailureKind::RepositoryMissing
            | ResticFailureKind::DestinationUnreachable
            | ResticFailureKind::DnsResolutionFailed
    ) || is_write_refusal_error(error))
    .then_some(error)
}

#[cfg(test)]
mod tests;
