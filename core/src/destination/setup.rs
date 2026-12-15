// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination preflight reachability, repository initialization/connection setup, password
//! verification/updates, and secret cleanup.

use super::probe::{
    CONNECTION_TEST_TIMEOUT, ProbeRuntime, run_with_repo_password, run_with_repo_password_fallback,
    run_with_temp_repo_password_file,
};
use super::{local, probe_classify, s3, sftp, sftp_probe};
use crate::destination::credentials::{BackendCredentials, PreviousSecrets};
use crate::destination::known_hosts::{
    ChangedHostKey, HostKeyCheck, HostKeyError, ScannedHostKey, check_host_key,
};
use crate::destination::repo_identity::RepositoryId;
use crate::destination::sftp::KnownHostsPaths;
use crate::keys::files::KeyFilesError;
use crate::keys::flow::is_write_refusal_error;
use crate::model::{Destination, DestinationKind, normalize_rest_url_to_ascii};
use crate::restic::{ResticExecutionResult, ResticFailureKind, ResticRunError, ResticRuntime};
use crate::secrets::{SecretError, SecretStore, SecretValue};
use crate::snapshot::ResticSnapshot;
use std::path::Path;
use std::time::{Duration, Instant};
use thiserror::Error;

/// Default preflight connect timeout (10 s connect, overall failure <= 15 s).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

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
    /// Restic failure classification behind a destination error, if it carries one.
    pub fn failure_kind(&self) -> Option<ResticFailureKind> {
        match self {
            Self::Unreachable(_) | Self::NotResponding(_) => {
                Some(ResticFailureKind::DestinationUnreachable)
            }
            Self::AuthFailed(_) | Self::SshKeyRejected(_) => {
                Some(ResticFailureKind::BackendAuthFailed)
            }
            Self::WrongPassword => Some(ResticFailureKind::WrongPassword),
            Self::HostKeyUnknown(_) => Some(ResticFailureKind::HostKeyUnknown),
            Self::HostKeyChanged(_) => Some(ResticFailureKind::HostKeyChanged),
            Self::UntrustedTls(_) => Some(ResticFailureKind::CertificateUntrusted),
            Self::RepositoryMissing(_) => Some(ResticFailureKind::RepositoryMissing),
            Self::CommandFailed { kind, .. } => Some(kind.clone()),
            _ => None,
        }
    }

    /// Whether an SFTP server answered with a host key that is unknown or changed: it is
    /// reachable, but restic must not connect to it.
    fn is_host_key_problem(&self) -> bool {
        matches!(
            self,
            Self::HostKeyUnknown(_)
                | Self::HostKeyChanged(_)
                | Self::CommandFailed {
                    kind: ResticFailureKind::HostKeyUnknown | ResticFailureKind::HostKeyChanged,
                    ..
                }
        )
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
    pub(super) fn stops_at_host_key(&self) -> bool {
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
    preflight_check_with_restic_inner(dest, runtime, true)
}

/// Like [`preflight_check_with_restic`], without invoking `ssh-keyscan` beforehand (while still
/// checking `ssh -G` configuration such as `ProxyJump`). Used by background availability probes
/// (`spawn_restic_availability_checks`) and by post-backup lock/snapshot checks after the backup
/// run already verified the host key (`detect_stale_locks_after_host_key_check`,
/// `list_meta_snapshots_after_host_key_check`); `restic` itself still runs with
/// `StrictHostKeyChecking=yes`.
pub fn preflight_availability_with_restic(
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
) -> Result<(), DestinationError> {
    preflight_check_with_restic_inner(dest, runtime, false)
}

fn preflight_check_with_restic_inner(
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    verify_host_key: bool,
) -> Result<(), DestinationError> {
    preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT)?;
    if !dest.kind.needs_restic_preflight() {
        return Ok(());
    }
    let started = Instant::now();
    if verify_host_key {
        verify_sftp_host_key(dest, runtime.ssh_config)?;
    } else if let DestinationKind::Sftp {
        host, port, user, ..
    } = &dest.kind
    {
        super::known_hosts::check_sftp_ssh_config(host, *port, user, runtime.ssh_config)?;
    }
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
            | DestinationError::HostKeyChanged(_)
            | DestinationError::HostKeyCheck(_)
            | DestinationError::CommandFailed {
                kind: ResticFailureKind::HostKeyUnknown | ResticFailureKind::HostKeyChanged,
                ..
            }),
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
    match check_host_key(host, *port, user, &paths, super::known_hosts::SCAN_TIMEOUT)? {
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
pub(super) fn is_permission_denied_error(detail: &str) -> bool {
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
            if probe_classify::is_missing_bucket(
                res.presentation.raw_detail.as_deref().unwrap_or_default(),
            ) =>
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

impl RepoPasswordDelivery {
    /// Selects `RESTIC_PASSWORD` when `via_env` is true, else `RESTIC_PASSWORD_COMMAND`.
    fn from_via_env(via_env: bool) -> Self {
        if via_env { Self::Env } else { Self::Command }
    }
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
    let (out, used_env_password) = run_with_repo_password_fallback(
        dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        repo_password,
        backend,
        ProbeRuntime::setup(DestinationSetupMode::ConnectExisting, runtime),
    )?;
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    Ok(PreparedRepository {
        repository_id: out.repository_id,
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
    let delivery = RepoPasswordDelivery::from_via_env(via_env);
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
    is_write_refusal_error(&out.unredacted_stderr)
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
    previous.replace(
        runtime.secret_store,
        &crate::secrets::SecretKind::Repo,
        repo_password,
    )?;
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
    let delivery = RepoPasswordDelivery::from_via_env(via_env);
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
    let delivery = RepoPasswordDelivery::from_via_env(via_env);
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
    let (out, used_env) = run_with_repo_password_fallback(
        dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        repo_password,
        backend,
        ProbeRuntime::connection_test(runtime),
    )?;
    if out.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &out.result));
    }
    let id = out.repository_id.ok_or_else(|| {
        DestinationError::NoRepositoryId(out.result.log_lines.first().cloned().unwrap_or_default())
    })?;
    Ok((id, used_env))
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
    let (res, used_env_password) = run_with_repo_password_fallback(
        dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        candidate_password,
        &backend,
        ProbeRuntime::connection_test(runtime),
    )?;

    if res.result.exit_code != 0 {
        return Err(map_execution_failure(dest, &res.result));
    }

    secret_store.set_secret(
        &dest.id,
        &crate::secrets::SecretKind::Repo,
        candidate_password,
    )?;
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
    secret_store.delete_secret(&dest.id, &crate::secrets::SecretKind::Repo)?;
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

pub(super) fn mode_subcommand(mode: DestinationSetupMode) -> Vec<String> {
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

#[cfg(test)]
mod tests;
