// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination CRUD, connection testing, password updates and repository unlock.

pub(super) mod availability;
pub(super) mod connect;
pub(super) mod host_keys;
pub(super) mod update;

use self::connect::{claim_new_destination, clear_offers_for};
use self::host_keys::{HostKeyOffers, SftpSetupGuard};
use super::error::{
    KesticServiceErr, map_config_err, map_destination_err, map_provider_err, map_secret_err,
    parse_setup_mode, password_problem_err,
};
use super::state::DaemonCore;
use super::state::summary::StatePublication;
use crate::dbus_api::{BackendSecrets, ConnectionTestResultDto, DetectedSetupMode};
use kestic_core::clock::Clock;
use kestic_core::config::ConfigError;
use kestic_core::destination::connect::{
    ConnectPasswordError, NewDestinationPasswordError,
    manual_maintenance_when_shared as apply_shared_maintenance, missing_login,
    normalize_new_destination_fields, validate_new_destination_password,
};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::generic::{GenericInputError, missing_program};
use kestic_core::destination::known_hosts::HostKeyError;
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::destination::local::{NotALocalPath, connection_notes};
use kestic_core::destination::repo_identity::connection_changed;
use kestic_core::destination::sftp::KnownHostsPathError;
use kestic_core::destination::update::{apply_password_change, validate_password_change};
use kestic_core::destination::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, DestinationSetupMode, RepositoryProbe,
    check_existing_repository_with_fallback, list_snapshots_with_password_delivery, local,
    preflight_check_destination, probe_new_repository, probe_repository,
    remove_destination_secrets, setup_destination, verify_and_update_stored_password,
};
use kestic_core::maintenance::current_local_hostname;
use kestic_core::model::{
    Destination, DestinationId, DestinationInput, DestinationKind, MaintenanceSchedule, ModelError,
    ResticProvider, UntaggedRetentionConfig,
};
use kestic_core::provider::resolve_and_check_in;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{ResticRunError, ResticRuntime, refuse_credentials_not_entered};
use kestic_core::schedule::scheduler;
use kestic_core::secrets::{
    InMemorySecretStore, SecretError, SecretKind, SecretStore, SecretValue,
};
use kestic_core::snapshot::ResticSnapshot;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::{ConnectionNoteCode, ConnectionTestCode};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::{Arc, Mutex};

impl DaemonCore {
    /// A destination a restore starts from, waits for or runs from stays as it is until the
    /// restore has ended.
    pub(super) fn refuse_while_restoring(
        &self,
        id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        self.claims.refuse_while_restoring(id)
    }

    /// A destination stays as it is while a run, maintenance, adoption or metadata write uses it.
    pub(super) fn refuse_while_destination_active(
        &self,
        id: &DestinationId,
    ) -> Result<(), KesticServiceErr> {
        self.claims.refuse_while_destination_active(id)
    }

    /// Removes the destination from the configuration and its secrets; returns it.
    pub(super) fn remove_destination(
        &mut self,
        dest_id: &str,
    ) -> Result<Destination, KesticServiceErr> {
        let id = DestinationId::parse(dest_id)
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        self.refuse_while_restoring(&id)?;
        self.claims.refuse_while_mounted(&id)?;
        self.refuse_while_key_flow(&id)?;
        self.claims.refuse_while_kit_testing(&id)?;
        self.refuse_while_destination_active(&id)?;
        let mut next = self.config.clone();
        let removed = next.remove_destination(&id).map_err(|err| match err {
            ConfigError::Validation(msg) if msg.contains("still referenced by") => {
                KesticServiceErr::InUse(msg)
            }
            ConfigError::Validation(msg) if msg.contains("not found") => {
                KesticServiceErr::NotFound(msg)
            }
            other => map_config_err(other),
        })?;

        self.persist_config(next)?;
        clear_offers_for(self, &id);
        remove_destination_secrets(&removed, self.secret_store.as_ref()).map_err(map_secret_err)?;
        self.probes.remove_dest_availability(&id);
        self.caches.dest_stale_locks.remove(&id);
        let _ = self.clear_destination_state_cached(&id);
        Ok(removed)
    }

    fn editable_destination_index(
        &self,
        destination_id: &str,
    ) -> Result<(DestinationId, usize), KesticServiceErr> {
        let d_id = super::error::parse_destination_id(destination_id)?;
        let idx = self
            .config
            .destinations
            .iter()
            .position(|d| d.id == d_id)
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if self.config.destinations[idx].read_only {
            return Err(KesticServiceErr::ReadOnlyDestination(
                d_id.as_str().to_string(),
            ));
        }
        Ok((d_id, idx))
    }

    pub(crate) fn update_destination_maintenance(
        &mut self,
        destination_id: &str,
        maintenance_json: &str,
    ) -> Result<(), KesticServiceErr> {
        let maintenance: MaintenanceSchedule =
            serde_json::from_str(maintenance_json).map_err(|e| {
                KesticServiceErr::InvalidInput(format!("invalid maintenance JSON: {e}"))
            })?;
        maintenance
            .validate()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        let (d_id, idx) = self.editable_destination_index(destination_id)?;
        let old = self.config.destinations[idx].maintenance.clone();
        let mut next = self.config.clone();
        next.destinations[idx].maintenance = maintenance.clone();
        self.persist_config(next)?;
        self.ensure_baselines();
        let mut ds = self.load_destination_maintenance_state(&d_id);
        scheduler::clear_maintenance_backoff(&mut ds);
        scheduler::anchor_changed_maintenance_schedules(
            &mut ds,
            &old,
            &maintenance,
            self.clock.now_utc(),
        );
        let _ = self.store_destination_maintenance_state(&d_id, &ds);
        Ok(())
    }

    pub(crate) fn update_destination_untagged_retention(
        &mut self,
        destination_id: &str,
        config_json: &str,
    ) -> Result<(), KesticServiceErr> {
        let config: UntaggedRetentionConfig = serde_json::from_str(config_json).map_err(|e| {
            KesticServiceErr::InvalidInput(format!("invalid untagged retention JSON: {e}"))
        })?;
        config
            .validate()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        let (_, idx) = self.editable_destination_index(destination_id)?;
        let mut next = self.config.clone();
        next.destinations[idx].untagged_retention = config;
        self.persist_config(next)?;
        self.ensure_baselines();
        Ok(())
    }
}

/// Failed connection test; `detail` is raw error text or the parameter of the code's text.
pub(super) fn test_failure(code: ConnectionTestCode, detail: String) -> ConnectionTestResultDto {
    ConnectionTestResultDto {
        ok: false,
        error_kind: Some(code),
        detail,
        notes: Vec::new(),
        program: None,
        host_key: None,
        detected_mode: None,
    }
}

fn test_ok() -> ConnectionTestResultDto {
    ConnectionTestResultDto {
        ok: true,
        error_kind: None,
        detail: String::new(),
        notes: Vec::new(),
        program: None,
        host_key: None,
        detected_mode: None,
    }
}

fn parse_and_validate_dest(dest_json: &str) -> Result<Destination, ConnectionTestResultDto> {
    let input: DestinationInput = serde_json::from_str(dest_json)
        .map_err(|e| test_failure(ConnectionTestCode::InvalidInput, e.to_string()))?;
    input.into_new_destination().map_err(|e| match e {
        ModelError::NotALocalPath(NotALocalPath(address)) => {
            test_failure(ConnectionTestCode::NotALocalPath, address)
        }
        ModelError::Generic(GenericInputError::UnsupportedScheme(url)) => {
            test_failure(ConnectionTestCode::UnsupportedScheme, url)
        }
        ModelError::Generic(GenericInputError::ReservedVariable(name)) => {
            test_failure(ConnectionTestCode::ReservedVariable, name)
        }
        ModelError::Generic(GenericInputError::SecretInUrl(param)) => {
            test_failure(ConnectionTestCode::SecretInUrl, param)
        }
        other => test_failure(ConnectionTestCode::InvalidInput, other.to_string()),
    })
}

#[derive(Clone, Copy)]
struct DestinationTestInputs<'a> {
    dest: &'a Destination,
    mode: &'a str,
    repo_password: &'a str,
    backend: &'a BackendSecrets,
    is_existing: bool,
    dup_name: Option<&'a str>,
    provider: &'a ResticProvider,
    kestic_binary: &'a Path,
    secret_store: &'a dyn SecretStore,
    clock: &'a dyn Clock,
    host_key_offers: &'a Mutex<HostKeyOffers>,
    runtime_dir: Option<&'a Path>,
    /// The ssh configuration file ([`crate::service::DaemonRunConfig::ssh_config`]).
    ssh_config: Option<&'a Path>,
    /// The `PATH` the daemon starts restic with, for programs a backend needs (`rclone`).
    search_path: Option<&'a OsStr>,
    /// The test of an edit of a saved destination.
    edit: Option<EditedDestination<'a>>,
}

/// A saved destination whose edited connection is tested.
#[derive(Clone, Copy)]
struct EditedDestination<'a> {
    shared: &'a Arc<Mutex<DaemonCore>>,
    saved: &'a Destination,
    deps: &'a super::state::ResticDeps,
}

fn test_destination_connection_impl(inputs: DestinationTestInputs<'_>) -> ConnectionTestResultDto {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let _run_lease = ResticBinaryGate::global().read();
    if let Some(existing_name) = inputs.dup_name {
        return test_failure(
            ConnectionTestCode::DuplicateLocation,
            existing_name.to_string(),
        );
    }
    if let Some(program) = missing_program(&inputs.dest.kind, inputs.search_path) {
        return ConnectionTestResultDto {
            program: Some(program.executable().to_string()),
            ..test_failure(
                ConnectionTestCode::ProgramMissing,
                program.executable().to_string(),
            )
        };
    }

    if let Some(edit) = &inputs.edit {
        if inputs.mode.trim() == "probe" {
            if connection_changed(&edit.saved.kind, &inputs.dest.kind) {
                return test_failure(ConnectionTestCode::OtherRepository, String::new());
            }
            if let Err(err) = preflight_check_destination(inputs.dest, DEFAULT_CONNECT_TIMEOUT) {
                return test_failure(ConnectionTestCode::DestinationUnreachable, err.to_string());
            }
            let mut res = self::update::test_edited_connection(
                edit.shared,
                edit.saved,
                inputs.dest,
                inputs.backend,
                edit.deps,
                inputs.host_key_offers,
            );
            if res.ok {
                res.detected_mode = Some(DetectedSetupMode::Connect);
            }
            return res;
        }
        // A new repository has a new ID: at another address it is another destination.
        if inputs.mode.trim() == "init" && connection_changed(&edit.saved.kind, &inputs.dest.kind) {
            return test_failure(ConnectionTestCode::OtherRepository, String::new());
        }
    }

    if let Err(err) = preflight_check_destination(inputs.dest, DEFAULT_CONNECT_TIMEOUT) {
        return destination_error_result(err, inputs.clock, inputs.host_key_offers);
    }

    if let Some(edit) = &inputs.edit
        && inputs.mode.trim() == "connect"
    {
        return self::update::test_edited_connection(
            edit.shared,
            edit.saved,
            inputs.dest,
            inputs.backend,
            edit.deps,
            inputs.host_key_offers,
        );
    }

    if inputs.mode.trim() == "probe" {
        return probe_destination_mode(&inputs);
    }

    let setup_mode = match parse_setup_mode(inputs.mode) {
        Ok(m) => m,
        Err(e) => {
            return test_failure(ConnectionTestCode::InvalidInput, e.to_string());
        }
    };

    if matches!(setup_mode, DestinationSetupMode::InitNew) {
        let local_result = check_init_new_destination(
            inputs.dest,
            inputs.is_existing,
            inputs.repo_password,
            inputs.secret_store,
        );
        if !local_result.ok || !inputs.dest.kind.probes_login_before_init() {
            return local_result;
        }
        return check_login_before_init(&inputs);
    }

    check_connect_existing_destination(&inputs)
}

fn run_new_repository_probe(
    inputs: &DestinationTestInputs<'_>,
) -> Result<RepositoryProbe, ConnectionTestResultDto> {
    let backend = resolve_backend_credentials(inputs)?;
    let resolved = resolve_and_check_in(inputs.provider, inputs.search_path)
        .map_err(|e| test_failure(ConnectionTestCode::ResticUnavailable, e.to_string()))?;
    let temp_store = InMemorySecretStore::new();
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: inputs.kestic_binary,
        secret_store: &temp_store,
        clock: inputs.clock,
        cache_dir: None,
        runtime_dir: inputs.runtime_dir,
        ssh_config: inputs.ssh_config,
    };
    probe_new_repository(inputs.dest, &backend, &runtime)
        .map_err(|err| destination_error_result(err, inputs.clock, inputs.host_key_offers))
}

/// The test of a new repository on a backend with a login (S3): checks the login and that no
/// repository is there yet, without creating anything.
fn check_login_before_init(inputs: &DestinationTestInputs<'_>) -> ConnectionTestResultDto {
    match run_new_repository_probe(inputs) {
        Ok(RepositoryProbe::Missing) => test_ok(),
        Ok(RepositoryProbe::BucketMissing) => ConnectionTestResultDto {
            notes: vec![ConnectionNoteCode::BucketMissing],
            ..test_ok()
        },
        Ok(RepositoryProbe::Exists) => {
            test_failure(ConnectionTestCode::RepositoryExists, String::new())
        }
        Err(dto) => dto,
    }
}

/// Probes a destination for `mode = "probe"` (all backends including `Local` and `Rest`) and
/// reports whether a repository already exists (`Connect`) or not (`Init`).
fn probe_destination_mode(inputs: &DestinationTestInputs<'_>) -> ConnectionTestResultDto {
    match run_new_repository_probe(inputs) {
        Ok(RepositoryProbe::Missing) => {
            if let DestinationKind::Local { path } = &inputs.dest.kind
                && let Err(err) = local::probe_writable(path)
            {
                return test_failure(ConnectionTestCode::NotWritable, err.to_string());
            }
            ConnectionTestResultDto {
                detected_mode: Some(DetectedSetupMode::Init),
                ..test_ok()
            }
        }
        Ok(RepositoryProbe::BucketMissing) => ConnectionTestResultDto {
            notes: vec![ConnectionNoteCode::BucketMissing],
            detected_mode: Some(DetectedSetupMode::Init),
            ..test_ok()
        },
        Ok(RepositoryProbe::Exists) => ConnectionTestResultDto {
            detected_mode: Some(DetectedSetupMode::Connect),
            ..test_ok()
        },
        Err(dto) => dto,
    }
}

/// Refuses `dest` when its backend needs a credential variable entered in the destination and
/// `creds` (entered, and saved when editing) hold none.
fn refuse_missing_credentials(
    dest: &Destination,
    creds: &BackendCredentials,
) -> Result<(), KesticServiceErr> {
    refuse_credentials_not_entered(dest, creds)
        .map_err(|err| KesticServiceErr::InvalidInput(err.to_string()))
}

/// Escapes control characters so raw paths in DTO details stay single-line and printable while
/// leaving offending printable characters (quotes, `%`, `$`, `\`) readable.
fn escape_control_chars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            for escaped in ch.escape_default() {
                out.push(escaped);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// The connection test result of a failed restic probe; an unknown SFTP host key is kept for
/// `TrustHostKey`, a changed one Kestic may replace for `ReplaceHostKey`.
fn destination_error_result(
    err: DestinationError,
    clock: &dyn Clock,
    offers: &Mutex<HostKeyOffers>,
) -> ConnectionTestResultDto {
    if let Some(line) = err.sftp_unavailable_detail() {
        return test_failure(ConnectionTestCode::SftpUnavailable, line);
    }
    let kind = match err {
        DestinationError::HostKeyUnknown(key) => {
            return match self::host_keys::offer_host_key(offers, &key, clock) {
                Ok(dto) => ConnectionTestResultDto {
                    host_key: Some(Box::new(dto)),
                    ..test_failure(ConnectionTestCode::UnknownHostKey, key.name.clone())
                },
                Err(err) => test_failure(
                    ConnectionTestCode::Internal,
                    format!("could not create host key offer: {err}"),
                ),
            };
        }
        DestinationError::HostKeyChanged(changed) => {
            let file = changed.file.to_string_lossy().into_owned();
            let host_key = match changed.replacement.as_ref() {
                Some(r) => match self::host_keys::offer_replacement(offers, r, clock) {
                    Ok(dto) => Some(Box::new(dto)),
                    Err(err) => {
                        return test_failure(
                            ConnectionTestCode::Internal,
                            format!("could not create host key replacement offer: {err}"),
                        );
                    }
                },
                None => None,
            };
            return ConnectionTestResultDto {
                host_key,
                ..test_failure(ConnectionTestCode::HostKeyChanged, file)
            };
        }
        DestinationError::Runner(ResticRunError::CredentialsNotEntered { variables, .. }) => {
            return test_failure(ConnectionTestCode::CredentialsNotEntered, variables);
        }
        DestinationError::HostKeyCheck(HostKeyError::UnusableName(name)) => {
            return test_failure(
                ConnectionTestCode::UnusableSshName,
                name.escape_default().to_string(),
            );
        }
        DestinationError::HostKeyCheck(HostKeyError::Paths(KnownHostsPathError::Unquotable(
            path,
        ))) => {
            return test_failure(
                ConnectionTestCode::UnquotablePath,
                escape_control_chars(&path),
            );
        }
        DestinationError::HostKeyCheck(HostKeyError::JumpHost(_)) => {
            ConnectionTestCode::JumpHostUnsupported
        }
        DestinationError::HostKeyCheck(HostKeyError::ConfigNoAnswer { .. }) => {
            ConnectionTestCode::SshConfigTimeout
        }
        DestinationError::HostKeyCheck(HostKeyError::NoAnswer { .. }) => {
            ConnectionTestCode::NotResponding
        }
        DestinationError::SshKeyRejected(_) => ConnectionTestCode::SshKeyRejected,
        DestinationError::WrongPassword => ConnectionTestCode::WrongPassword,
        DestinationError::AuthFailed(_) => ConnectionTestCode::AuthFailed,
        DestinationError::UntrustedTls(_) => ConnectionTestCode::CertificateUntrusted,
        DestinationError::RepositoryMissing(_) => ConnectionTestCode::RepositoryMissing,
        DestinationError::Unreachable(_) => ConnectionTestCode::DestinationUnreachable,
        DestinationError::NotResponding(_) => ConnectionTestCode::NotResponding,
        DestinationError::NotWritable(_) => ConnectionTestCode::NotWritable,
        _ => ConnectionTestCode::CommandFailed,
    };
    test_failure(kind, err.to_string())
}

/// The backend credentials entered in the form, for an existing destination completed with the
/// saved ones; every credential the backend needs must be there.
fn resolve_backend_credentials(
    inputs: &DestinationTestInputs<'_>,
) -> Result<BackendCredentials, ConnectionTestResultDto> {
    let mut creds = inputs.backend.credentials();
    if inputs.is_existing {
        creds = creds
            .or_stored(inputs.dest, inputs.secret_store)
            .map_err(secret_error_result)?;
    }
    if let Err(ResticRunError::CredentialsNotEntered { variables, .. }) =
        refuse_credentials_not_entered(inputs.dest, &creds)
    {
        return Err(test_failure(
            ConnectionTestCode::CredentialsNotEntered,
            variables,
        ));
    }
    if let Some(kind) = missing_login(&creds, &inputs.dest.kind) {
        return Err(test_failure(
            ConnectionTestCode::InvalidInput,
            format!("missing backend credential `{kind}`"),
        ));
    }
    Ok(creds)
}

fn check_init_new_destination(
    dest: &Destination,
    is_existing: bool,
    repo_password: &str,
    secret_store: &dyn SecretStore,
) -> ConnectionTestResultDto {
    if let DestinationKind::Local { path } = &dest.kind {
        if path.join("config").exists() {
            return test_failure(ConnectionTestCode::RepositoryExists, String::new());
        }
        if let Err(err) = local::probe_writable(path) {
            return test_failure(ConnectionTestCode::NotWritable, err.to_string());
        }
    }
    if is_existing
        && repo_password.is_empty()
        && let Err(dto) = resolve_stored_repo_password(dest, true, repo_password, secret_store)
    {
        return dto;
    }
    test_ok()
}

fn check_connect_existing_destination(
    inputs: &DestinationTestInputs<'_>,
) -> ConnectionTestResultDto {
    let effective_repo_pw = match resolve_stored_repo_password(
        inputs.dest,
        inputs.is_existing,
        inputs.repo_password,
        inputs.secret_store,
    ) {
        Ok(pw) => pw,
        Err(dto) => return dto,
    };

    // Without a repository password only a backend whose login can be checked on its own (S3)
    // runs restic; the others are checked when the password is entered.
    if effective_repo_pw.is_none() && !inputs.dest.kind.probes_login_before_init() {
        return test_ok();
    }
    let backend = match resolve_backend_credentials(inputs) {
        Ok(creds) => creds,
        Err(dto) => return dto,
    };
    let resolved = match resolve_and_check_in(inputs.provider, inputs.search_path) {
        Ok(r) => r,
        Err(e) => {
            return test_failure(ConnectionTestCode::ResticUnavailable, e.to_string());
        }
    };
    let temp_store = InMemorySecretStore::new();
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: inputs.kestic_binary,
        secret_store: &temp_store,
        clock: inputs.clock,
        cache_dir: None,
        runtime_dir: inputs.runtime_dir,
        ssh_config: inputs.ssh_config,
    };
    match effective_repo_pw {
        Some(repo_pw) => {
            if let Err(err) =
                check_existing_repository_with_fallback(inputs.dest, &repo_pw, &backend, &runtime)
            {
                return destination_error_result(err, inputs.clock, inputs.host_key_offers);
            }
        }
        None => match probe_repository(inputs.dest, &backend, &runtime) {
            Ok(RepositoryProbe::Exists) => {}
            Ok(RepositoryProbe::Missing | RepositoryProbe::BucketMissing) => {
                return test_failure(ConnectionTestCode::RepositoryMissing, String::new());
            }
            Err(err) => return destination_error_result(err, inputs.clock, inputs.host_key_offers),
        },
    }

    test_ok()
}

/// The secret `entered` in the form, else the one stored for `dest` under `kind`.
fn stored_secret(
    secret_store: &dyn SecretStore,
    dest: &Destination,
    kind: &SecretKind,
    entered: &str,
) -> Result<Option<SecretValue>, SecretError> {
    if !entered.is_empty() {
        return Ok(Some(SecretValue::from_str_secret(entered)));
    }
    secret_store.get_secret(&dest.id, kind)
}

fn secret_error_result(err: SecretError) -> ConnectionTestResultDto {
    match err {
        SecretError::LockedOrPromptRequired(msg) => {
            test_failure(ConnectionTestCode::SecretStoreLocked, msg)
        }
        err => test_failure(ConnectionTestCode::Internal, err.to_string()),
    }
}

fn resolve_stored_repo_password(
    dest: &Destination,
    is_existing: bool,
    repo_password: &str,
    secret_store: &dyn SecretStore,
) -> Result<Option<SecretValue>, ConnectionTestResultDto> {
    if repo_password.is_empty() && !is_existing {
        return Ok(None);
    }
    match stored_secret(secret_store, dest, &SecretKind::Repo, repo_password) {
        Ok(None) => Err(test_failure(
            ConnectionTestCode::MissingPassword,
            String::new(),
        )),
        Ok(pw) => Ok(pw),
        Err(err) => Err(secret_error_result(err)),
    }
}

/// Refuses a destination whose backend needs a program that is not in the daemon's `PATH`
/// (`rclone`): restic would fail with its own unclear error.
fn refuse_missing_program(
    kind: &DestinationKind,
    core: &DaemonCore,
) -> Result<(), KesticServiceErr> {
    match missing_program(kind, core.program_search_path().as_deref()) {
        Some(program) => Err(KesticServiceErr::InvalidInput(format!(
            "the program `{}` is not installed",
            program.executable()
        ))),
        None => Ok(()),
    }
}

pub(crate) fn add_destination_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_json: &str,
    mode: &str,
    repo_password: &str,
    backend_secrets_json: &str,
) -> Result<(String, StatePublication), KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let input: DestinationInput = serde_json::from_str(dest_json)
        .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid destination JSON: {e}")))?;
    let setup_mode = parse_setup_mode(mode)?;
    validate_new_destination_password(setup_mode, repo_password).map_err(|err| match err {
        NewDestinationPasswordError::Empty => {
            KesticServiceErr::InvalidInput("repository password must not be empty".to_string())
        }
        NewDestinationPasswordError::ContainsNul => {
            KesticServiceErr::InvalidInput("repository password must not contain NUL".to_string())
        }
        NewDestinationPasswordError::InvalidPassword(problem) => password_problem_err(problem),
    })?;
    let backend = BackendSecrets::parse(backend_secrets_json)
        .map_err(KesticServiceErr::InvalidInput)?
        .credentials();
    let mut dest = input
        .into_new_destination()
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    refuse_missing_credentials(&dest, &backend)?;
    if let Some(kind) = missing_login(&backend, &dest.kind) {
        return Err(KesticServiceErr::InvalidInput(format!(
            "missing backend credential `{kind}`"
        )));
    }
    normalize_new_destination_fields(&mut dest);

    let (deps, monitor_bus, _id_guard, _setup) = {
        let mut guard = shared.lock_unpoisoned();
        let id_guard = claim_new_destination(shared, &mut guard, &mut dest)?;
        // The host key checked below stays in Kestic's `known_hosts` until the destination is
        // saved, even when another destination on the server is removed meanwhile.
        let setup = SftpSetupGuard::begin(shared, &mut guard, &dest);
        (
            guard.restic_deps(),
            guard.monitor_bus.clone(),
            id_guard,
            setup,
        )
    };
    if let DestinationKind::Local { path } = &dest.kind {
        crate::removable_drives::detect_removable_metadata_for_path(path, &monitor_bus)
            .unwrap_or_default()
            .apply_to(&mut dest);
    }

    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let repo_pw = SecretValue::from_str_secret(repo_password);
    let prepared = setup_destination(
        &dest,
        setup_mode,
        &repo_pw,
        &backend,
        &deps.runtime(&resolved),
    )
    .map_err(map_destination_err)?;
    if setup_mode == DestinationSetupMode::ConnectExisting {
        dest.password_via_env = prepared.used_env_password;
        let listed = list_snapshots_with_password_delivery(
            &dest,
            &repo_pw,
            &backend,
            &deps.runtime(&resolved),
            prepared.used_env_password,
        );
        manual_maintenance_when_shared(&mut dest, listed.as_deref());
    }

    let pub_state = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        let saved = next
            .add_destination_with(dest.clone(), canonicalize_local_path)
            .map_err(map_config_err)
            .and_then(|()| guard.persist_config(next));
        if let Err(err) = saved {
            // The secrets were written for this new destination only.
            let _ = remove_destination_secrets(&dest, deps.secret_store.as_ref());
            return Err(err);
        }
        if let Some(id) = &prepared.repository_id {
            let _ = guard.history.set_repository_id(&dest.id, id);
        }
        if dest.is_removable {
            let now = guard.clock.now_utc();
            let mut ds = guard.load_destination_maintenance_state(&dest.id);
            ds.last_connected_at = Some(now);
            ds.last_unplugged_reminded_at = None;
            let _ = guard.store_destination_maintenance_state(&dest.id, &ds);
            guard
                .probes
                .removable_connected
                .insert(dest.id.clone(), true);
        }
        guard.ensure_baselines();
        guard.state_publication()
    };
    Ok((dest.id.as_str().to_string(), pub_state))
}

/// Sets prune and check of `dest` to «Manual only» when its repository holds snapshots of
/// another host: automatic maintenance there could prune data another computer still writes.
/// When the snapshots cannot be listed, the hosts are unknown, so the same holds.
pub(super) fn manual_maintenance_when_shared(
    dest: &mut Destination,
    listed: Result<&[ResticSnapshot], &DestinationError>,
) {
    let snapshots = match listed {
        Ok(snapshots) => Some(snapshots),
        Err(err) => {
            eprintln!(
                "kestic-daemon: snapshots of the connected destination {} not listed: {err}",
                dest.id
            );
            None
        }
    };
    apply_shared_maintenance(dest, snapshots, &current_local_hostname());
}

/// `RemoveDestination`: removes the destination, then the lines of its SFTP server from Kestic's
/// `known_hosts` when no other destination uses it.
pub(crate) fn remove_destination_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
) -> Result<StatePublication, KesticServiceErr> {
    let removed = shared.lock_unpoisoned().remove_destination(dest_id)?;
    self::host_keys::forget_unused_host(shared, &removed);
    Ok(shared.lock_unpoisoned().state_publication())
}

pub(crate) fn update_destination_password_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    new_password: &str,
) -> Result<StatePublication, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    if let Err(err) = validate_password_change(new_password) {
        return Err(KesticServiceErr::InvalidInput(
            match err {
                ConnectPasswordError::Empty => "password must not be empty",
                ConnectPasswordError::ContainsNul => "password must not contain NUL",
            }
            .to_string(),
        ));
    }
    // Held until the new password is stored, so no key flow starts while it changes.
    let (mut dest, deps, _mark) = {
        let mut guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(dest_id.to_string()))?;
        guard.refuse_while_restoring(&id)?;
        guard.claims.refuse_while_mounted(&id)?;
        guard.refuse_while_key_flow(&id)?;
        guard.claims.refuse_while_kit_testing(&id)?;
        guard.refuse_while_meta(&dest)?;
        let claim = guard.claim_destination(shared, &dest, false)?;
        let mark = super::recovery_kit::KeyFlowMark::new(&mut guard, shared, &id);
        (dest, guard.restic_deps(), (claim, mark))
    };
    let dir_guard = super::removable::probe_and_apply_removable_if_tracked(
        shared,
        &mut dest,
        deps.clock.now_unix_secs(),
    )?;
    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let previous_pw = deps
        .secret_store
        .get_secret(&dest.id, &SecretKind::Repo)
        .ok()
        .flatten();
    let candidate = SecretValue::from_str_secret(new_password);
    let updated_pw = verify_and_update_stored_password(&dest, &candidate, &deps.runtime(&resolved))
        .map_err(map_destination_err)?;
    drop(dir_guard);
    let persist_result = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        if let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id)
            && apply_password_change(target, updated_pw.used_env_password)
        {
            guard.persist_config(next)
        } else {
            Ok(())
        }
    };
    if let Err(err) = persist_result {
        let store = deps.secret_store.as_ref();
        match previous_pw {
            Some(prev) => {
                let _ = store.set_secret(&dest.id, &SecretKind::Repo, &prev);
            }
            None => {
                let _ = store.delete_secret(&dest.id, &SecretKind::Repo);
            }
        }
        return Err(err);
    }
    if let Some(id) = &updated_pw.repository_id {
        self::update::remember_repository_id(shared, &dest, id);
    }
    self::connect::clear_offers_for(&mut shared.lock_unpoisoned(), &dest.id);
    super::meta::reset_destination(shared, &dest.id);
    drop(_mark);

    Ok(shared.lock_unpoisoned().state_publication())
}

pub(crate) fn test_destination_connection_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_json: &str,
    mode: &str,
    repo_password: &str,
    backend_secrets_json: &str,
) -> ConnectionTestResultDto {
    let dest = match parse_and_validate_dest(dest_json) {
        Ok(d) => d,
        Err(dto) => return dto,
    };
    let backend = match BackendSecrets::parse(backend_secrets_json) {
        Ok(b) => b,
        Err(e) => return test_failure(ConnectionTestCode::InvalidInput, e),
    };

    let (saved, dup_name, deps, host_key_offers, mount_inspector, search_path) = {
        let guard = shared.lock_unpoisoned();
        let saved = guard.config.destination(&dest.id).cloned();
        let is_existing = saved.is_some();
        let exclude_id = is_existing.then_some(&dest.id);
        let dup_name = guard
            .config
            .find_duplicate_destination_with(&dest.kind, exclude_id, canonicalize_local_path)
            .map(|d| d.name.clone());
        (
            saved,
            dup_name,
            guard.restic_deps(),
            Arc::clone(&guard.host_key_offers),
            Arc::clone(&guard.mount_inspector),
            guard.program_search_path(),
        )
    };

    let mut result = test_destination_connection_impl(DestinationTestInputs {
        dest: &dest,
        mode,
        repo_password,
        backend: &backend,
        is_existing: saved.is_some(),
        dup_name: dup_name.as_deref(),
        provider: &deps.provider,
        kestic_binary: &deps.kestic_binary,
        secret_store: deps.secret_store.as_ref(),
        clock: deps.clock.as_ref(),
        host_key_offers: &host_key_offers,
        runtime_dir: deps.runtime_dir.as_deref(),
        ssh_config: deps.ssh_config.as_deref(),
        search_path: search_path.as_deref(),
        edit: saved.as_ref().map(|saved| EditedDestination {
            shared,
            saved,
            deps: &deps,
        }),
    });
    if result.ok {
        result
            .notes
            .extend(connection_notes(&dest, mount_inspector.as_ref()));
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::keys::files::KeyFilesError;

    /// A connection test whose restic did not answer within the limit reports «the server does
    /// not respond», the code the GUI shows with its action.
    #[test]
    fn restic_that_does_not_answer_is_reported_as_not_responding() {
        let offers = Mutex::new(HostKeyOffers::default());
        let result = destination_error_result(
            DestinationError::NotResponding("restic did not finish within 15 s".to_string()),
            &kestic_core::clock::SystemClock,
            &offers,
        );
        assert!(!result.ok, "the test failed");
        assert_eq!(result.error_kind, Some(ConnectionTestCode::NotResponding));
    }

    /// AC-M6-02-9: a connection test without a usable `$XDG_RUNTIME_DIR` fails with a defined
    /// code and names the cause, instead of passing the password through `/tmp`.
    #[test]
    fn ac_m6_02_9_connection_test_without_runtime_dir_is_a_defined_error() {
        let offers = Mutex::new(HostKeyOffers::default());
        let result = destination_error_result(
            DestinationError::PasswordFile(KeyFilesError::RuntimeDirMissing),
            &kestic_core::clock::SystemClock,
            &offers,
        );
        assert!(!result.ok, "(a) the test failed");
        assert_eq!(
            result.error_kind,
            Some(ConnectionTestCode::CommandFailed),
            "(b) defined code"
        );
        assert!(
            result.detail.contains("XDG_RUNTIME_DIR"),
            "(c) the detail names the cause: {}",
            result.detail
        );
    }

    /// AC-M6-20-2 (a): a name from `ssh -G` that cannot stand in `known_hosts`, an unquotable
    /// `HOME`/`XDG_DATA_HOME` path and an `ssh -G` timeout each get their own code instead of
    /// `command_failed` or `not_responding`; a server that does not answer the key scan stays
    /// `not_responding`.
    #[test]
    fn ac_m6_20_2_ssh_problems_have_own_codes() {
        let clock = kestic_core::clock::SystemClock;
        let offers = Mutex::new(HostKeyOffers::default());
        let result = |err: HostKeyError| {
            destination_error_result(DestinationError::HostKeyCheck(err), &clock, &offers)
        };

        let name = result(HostKeyError::UnusableName("nas*.lan".to_string()));
        assert_eq!(
            name.error_kind,
            Some(ConnectionTestCode::UnusableSshName),
            "(a) unusable name"
        );
        assert_eq!(name.detail, "nas*.lan", "(a) the name is the detail");

        let path = result(HostKeyError::Paths(KnownHostsPathError::Unquotable(
            "/home/o'brien/.ssh/known_hosts".to_string(),
        )));
        assert_eq!(
            path.error_kind,
            Some(ConnectionTestCode::UnquotablePath),
            "(a) unquotable path"
        );
        assert_eq!(
            path.detail, "/home/o'brien/.ssh/known_hosts",
            "(a) the path is the detail"
        );

        let control = result(HostKeyError::Paths(KnownHostsPathError::Unquotable(
            "/tmp/a\nb/.ssh/known_hosts".to_string(),
        )));
        assert_eq!(
            control.error_kind,
            Some(ConnectionTestCode::UnquotablePath),
            "(a) unquotable path with control char"
        );
        assert!(
            !control.detail.chars().any(char::is_control),
            "control characters in unquotable path must be escaped: {:?}",
            control.detail
        );
        assert_eq!(
            control.detail, "/tmp/a\\nb/.ssh/known_hosts",
            "control char escaped while path stays readable"
        );

        let timeout = result(HostKeyError::ConfigNoAnswer { secs: 10 });
        assert_eq!(
            timeout.error_kind,
            Some(ConnectionTestCode::SshConfigTimeout),
            "(a) ssh -G timeout"
        );

        let scan = result(HostKeyError::NoAnswer {
            program: "ssh-keyscan".to_string(),
            secs: 10,
        });
        assert_eq!(
            scan.error_kind,
            Some(ConnectionTestCode::NotResponding),
            "a key scan without answer stays not_responding"
        );
    }

    /// AC-M6-20-3 (a), (b): ssh's line that the server refused the SFTP subsystem gives
    /// `sftp_unavailable`, not `destination_unreachable`; other unreachable servers keep theirs.
    #[test]
    fn ac_m6_20_3_refused_subsystem_has_its_own_code() {
        let clock = kestic_core::clock::SystemClock;
        let offers = Mutex::new(HostKeyOffers::default());
        let refused = destination_error_result(
            DestinationError::Unreachable(
                "subprocess ssh: subsystem request failed on channel 0".to_string(),
            ),
            &clock,
            &offers,
        );
        assert_eq!(
            refused.error_kind,
            Some(ConnectionTestCode::SftpUnavailable),
            "(a)"
        );
        assert_eq!(
            refused.detail, "subprocess ssh: subsystem request failed on channel 0",
            "(a) detail is ssh's line without an unreachable prefix"
        );
        let unreachable = destination_error_result(
            DestinationError::Unreachable("dial tcp: connection refused".to_string()),
            &clock,
            &offers,
        );
        assert_eq!(
            unreachable.error_kind,
            Some(ConnectionTestCode::DestinationUnreachable),
            "(b) only the refused subsystem changes the code"
        );
    }
}
