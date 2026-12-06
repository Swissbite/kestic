// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The key write path: adding and removing restic keys without ever losing access to the
//! backups. Every flow that changes keys goes through [`KeyFlow`], which enforces five rules:
//!
//! 1. A key is added before any key is removed: [`KeyFlow::remove_key`] needs a
//!    [`RemovalGrant`], which only exists after [`KeyFlow::add_key`] of the same flow.
//! 2. The new key is proven with a real `restic snapshots` before anything is removed
//!    ([`KeyFlow::prove`]).
//! 3. The new password is secured first: stored and read back from the password store, or the
//!    recovery kit confirmed as «sicher aufbewahrt» ([`NewSecretSecured`]).
//! 4. Right before `key remove`, a fresh `key list` must show the target with its full ID and
//!    expected role, and the target must not be the key Kestic opens the repository with.
//! 5. A key that stays is proven with `snapshots` in the same removal call.
//!
//! A key's identity is tested with `key list --key-hint <id>`: restic marks `<id>` as
//! `current` exactly when that key opens with the given password. No key may already have the
//! new password, so every key that opens with it after `key add` comes from this flow. After
//! every `key add` attempt, also a failed or killed one, a reconciliation finds out what restic
//! stored before anything else happens.

use crate::clock::Clock;
use crate::destination::credentials::BackendCredentials;
use crate::destination::local::is_local_repo_unwritable;
use crate::keys::files::{FlowKind, FlowRecord, KeyFilesError, KeyRuntimeDir, PasswordFile};
use crate::keys::list::{KeyEntry, KeyList, created_plausible, is_full_key_id};
use crate::keys::recovery_kit::{PasswordProblem, password_problem};
use crate::keys::runner::{StepAccess, StepOutput, run_step};
use crate::keys::secret_text::SecretText;
use crate::model::{Destination, DestinationId};
use crate::provider::ResolvedRestic;
use crate::restic::{ResticCommandSpec, SECRET_KIND_REPO};
use crate::secrets::{SecretError, SecretStore};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::format_description::well_known::Rfc3339;

/// Time limit of `key add` and `key remove`.
pub const KEY_CHANGE_LIMIT: Duration = Duration::from_secs(300);
/// Time limit of a check inside a key flow (`key list`, `snapshots`).
pub const KEY_CHECK_LIMIT: Duration = Duration::from_secs(120);
/// How long a step stopped at its limit gets before SIGKILL.
const KEY_KILL_GRACE: Duration = Duration::from_secs(5);

/// Time limits of the steps of a key flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyFlowLimits {
    pub change: Duration,
    pub check: Duration,
    pub kill_grace: Duration,
}

impl Default for KeyFlowLimits {
    fn default() -> Self {
        Self {
            change: KEY_CHANGE_LIMIT,
            check: KEY_CHECK_LIMIT,
            kill_grace: KEY_KILL_GRACE,
        }
    }
}

/// The step of a key flow an error belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStep {
    CheckNewPassword,
    ListKeys,
    AddKey,
    ProveKey,
    SecureSecret,
    RemoveKey,
}

/// Why a removal was refused before `key remove` ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalRefusal {
    /// The grant belongs to another destination.
    OtherDestination,
    /// No key that stays was named, or the target is among them.
    NoStayingKey,
    /// The target ID is not exactly one key of the fresh list.
    NotListed,
    /// The target is the key the repository is opened with.
    CurrentKey,
    /// The target does not have the expected role.
    RoleMismatch,
    /// A key that must stay is not in the fresh list.
    StayingKeyMissing,
}

/// A failed key flow step. All existing keys are unchanged unless the variant says otherwise;
/// no variant carries a password.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyFlowError {
    #[error("{0}")]
    RuntimeDir(KeyFilesError),
    #[error("the password cannot be used: {0:?}")]
    PasswordUnusable(PasswordProblem),
    #[error("a key of this destination already has this password")]
    PasswordInUse,
    #[error("the recovery kit was not confirmed as stored safely")]
    NotConfirmed,
    #[error("the stored password does not open the repository")]
    StoredPasswordWrong,
    #[error("restic added no key with the new password")]
    NotAdded,
    #[error("{step:?}: the result could not be checked: {message}")]
    Unverifiable { step: KeyStep, message: String },
    #[error("the new key does not open the repository")]
    ProofFailed,
    #[error("the new password could not be stored: {0}")]
    SecretNotSecured(String),
    #[error("the key was not removed: {0:?}")]
    RemovalRefused(RemovalRefusal),
    #[error("the key is still listed after key remove")]
    NotRemoved,
    #[error("a key that should stay is gone after key remove")]
    StayingKeyLost,
    #[error("secret store locked: {0}")]
    SecretStoreLocked(String),
    #[error("repository is read-only or append-only: {0}")]
    ReadOnlyRepository(String),
    #[error("{step:?}: {message}")]
    Failed { step: KeyStep, message: String },
}

impl KeyFlowError {
    /// Static variant name without any raw payload (safe to write to logs without tainting).
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::RuntimeDir(_) => "RuntimeDir",
            Self::PasswordUnusable(_) => "PasswordUnusable",
            Self::PasswordInUse => "PasswordInUse",
            Self::NotConfirmed => "NotConfirmed",
            Self::StoredPasswordWrong => "StoredPasswordWrong",
            Self::NotAdded => "NotAdded",
            Self::Unverifiable { .. } => "Unverifiable",
            Self::ProofFailed => "ProofFailed",
            Self::SecretNotSecured(_) => "SecretNotSecured",
            Self::RemovalRefused(_) => "RemovalRefused",
            Self::NotRemoved => "NotRemoved",
            Self::StayingKeyLost => "StayingKeyLost",
            Self::SecretStoreLocked(_) => "SecretStoreLocked",
            Self::ReadOnlyRepository(_) => "ReadOnlyRepository",
            Self::Failed { .. } => "Failed",
        }
    }
}

impl From<KeyFilesError> for KeyFlowError {
    fn from(e: KeyFilesError) -> Self {
        Self::RuntimeDir(e)
    }
}

/// What a flow needs from the daemon or the test.
pub struct KeyFlowDeps<'a> {
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub secret_store: &'a dyn SecretStore,
    pub clock: &'a dyn Clock,
    pub cache_dir: Option<&'a Path>,
    pub runtime_dir: KeyRuntimeDir,
    pub limits: KeyFlowLimits,
    /// The ssh configuration file (see [`crate::restic::ResticRuntime::ssh_config`]).
    pub ssh_config: Option<&'a Path>,
}

/// A key added by this flow and identified by the reconciliation. Only [`KeyFlow::add_key`]
/// makes one.
pub struct KeyAdded {
    destination: DestinationId,
    flow: u64,
    entry: KeyEntry,
    duplicates: Vec<KeyEntry>,
}

impl KeyAdded {
    /// The adopted key.
    pub fn entry(&self) -> &KeyEntry {
        &self.entry
    }

    /// Further keys of this flow with the same password (a killed attempt that landed later).
    pub fn duplicates(&self) -> &[KeyEntry] {
        &self.duplicates
    }
}

/// The new key opened the repository with a real `snapshots`. Only [`KeyFlow::prove`] makes one.
pub struct KeyProven {
    flow: u64,
    id: String,
}

/// The new password is secured. Only [`KeyFlow::secure_stored`] and
/// [`KeyFlow::confirm_recovery_kit`] make one.
pub struct NewSecretSecured {
    flow: u64,
    id: String,
}

/// Permission to remove keys, built from the three steps of this flow.
pub struct RemovalGrant {
    destination: DestinationId,
    flow: u64,
}

impl RemovalGrant {
    /// Combines the three proofs; `None` if they belong to different flows or keys.
    pub fn new(added: &KeyAdded, proven: &KeyProven, secured: &NewSecretSecured) -> Option<Self> {
        let same_flow = added.flow == proven.flow && added.flow == secured.flow;
        let same_key = added.entry.id == proven.id && added.entry.id == secured.id;
        (same_flow && same_key).then(|| Self {
            destination: added.destination.clone(),
            flow: added.flow,
        })
    }
}

/// How to open the repository with a key that stays.
pub enum StayingAccess<'a> {
    /// The password in the password store.
    Stored,
    /// A password held by this flow (written to a password file).
    Secret(&'a SecretText),
    /// A password held by this flow (passed via `RESTIC_PASSWORD` for edge whitespace).
    SecretEnv(&'a SecretText),
}

impl<'a> StayingAccess<'a> {
    /// Chooses file-based or `RESTIC_PASSWORD` delivery for an entered credential.
    pub fn for_entered(secret: &'a SecretText, via_env: bool) -> Self {
        if needs_env_over_file(secret, via_env) {
            Self::SecretEnv(secret)
        } else {
            Self::Secret(secret)
        }
    }
}

fn needs_env_over_file(secret: &SecretText, via_env: bool) -> bool {
    via_env
        || secret
            .with_str(|s| s.starts_with('\u{feff}'))
            .unwrap_or(false)
}

/// A key that must still open the repository after the removal.
pub struct Staying<'a> {
    pub id: String,
    pub access: StayingAccess<'a>,
}

/// The role the target of a removal must have.
pub enum ExpectedRole<'a> {
    /// An old recovery key, as recorded with the destination.
    RecoveryKey {
        user_name: &'a str,
        host_name: &'a str,
        created: &'a str,
    },
    /// Another key of this flow that opens with the new password.
    DuplicateOf(&'a SecretText),
    /// An old everyday key recorded in metadata, offered for removal after connecting with a
    /// recovery passphrase.
    OldDailyKey {
        user_name: &'a str,
        host_name: &'a str,
        created: &'a str,
    },
}

/// An everyday key added during recovery-passphrase connect, together with the recovery key
/// that opened the repository and the unforgeable grant required to remove the old daily key.
pub struct DailyKeyConnected {
    pub entry: KeyEntry,
    pub recovery_entry: KeyEntry,
    grant: RemovalGrant,
}

impl DailyKeyConnected {
    /// Consumes this result into its key entries and the grant required by
    /// [`KeyFlow::remove_old_daily_key`].
    pub fn into_parts(self) -> (KeyEntry, KeyEntry, RemovalGrant) {
        (self.entry, self.recovery_entry, self.grant)
    }
}

/// The recovery key a flow created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryKeyCreated {
    pub entry: KeyEntry,
}

/// A new recovery key that replaces an older one, with the permission of this flow to remove
/// the older key. Only [`KeyFlow::renew_recovery_key`] makes one.
pub struct RecoveryKeyRenewed {
    pub entry: KeyEntry,
    grant: RemovalGrant,
}

/// Whether `target` could be removed as the recovery key of `user_name`@`host_name` created at
/// `created`, judged from `keys`, the list read with the stored password: it is listed, it is not
/// the key of the stored password, and its user, host and creation time match. Changes nothing; the removal checks again.
pub fn recovery_key_removable(
    keys: &KeyList,
    target: &str,
    user_name: &str,
    host_name: &str,
    created: &str,
) -> Result<(), RemovalRefusal> {
    let entry = keys.get(target).ok_or(RemovalRefusal::NotListed)?;
    if entry.current {
        return Err(RemovalRefusal::CurrentKey);
    }
    let role = entry.user_name == user_name
        && entry.host_name == host_name
        && created_plausible(created, &entry.created);
    if !role {
        return Err(RemovalRefusal::RoleMismatch);
    }
    Ok(())
}

enum ListResult {
    Listed(KeyList),
    WrongPassword,
}

#[derive(Clone, Copy)]
struct AddAuth<'a> {
    access: StepAccess<'a>,
    hint: Option<&'a str>,
    redact: &'a [&'a SecretText],
}

/// One key flow on one destination.
pub struct KeyFlow<'a> {
    deps: KeyFlowDeps<'a>,
    destination: Destination,
    backend: BackendCredentials,
    flow: u64,
    /// The keys the last successful [`KeyFlow::add_key`] found for the new password, the
    /// adopted one first, each until it is removed.
    added: RefCell<Vec<KeyEntry>>,
    /// The key of the stored password, once a listing showed it. Later listings name it with
    /// `--key-hint`, so restic tries it first even in a repository with many keys.
    stored_id: RefCell<Option<String>>,
}

fn flow_nonce() -> Result<u64, KeyFlowError> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes)
        .map_err(|e| KeyFlowError::RuntimeDir(KeyFilesError::Random(e.to_string())))?;
    Ok(u64::from_le_bytes(bytes))
}

fn check_secret_store_available(store: &dyn SecretStore) -> Result<(), KeyFlowError> {
    store.check_availability().map_err(|e| match e {
        SecretError::LockedOrPromptRequired(msg) => KeyFlowError::SecretStoreLocked(msg),
        other => KeyFlowError::Failed {
            step: KeyStep::ListKeys,
            message: other.to_string(),
        },
    })
}

pub(crate) fn key_list_args(key_hint: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "key".to_owned(),
        "list".to_owned(),
        "--json".to_owned(),
        "--no-lock".to_owned(),
    ];
    if let Some(id) = key_hint {
        args.extend(["--key-hint".to_owned(), id.to_owned()]);
    }
    args
}

pub(crate) fn key_remove_args(target: &str, key_hint: Option<&str>) -> Vec<String> {
    let mut args = vec!["key".to_owned(), "remove".to_owned(), target.to_owned()];
    if let Some(id) = key_hint {
        args.extend(["--key-hint".to_owned(), id.to_owned()]);
    }
    args
}

pub(crate) fn key_add_args(new_password_file: &Path, key_hint: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "key".to_owned(),
        "add".to_owned(),
        "--new-password-file".to_owned(),
        new_password_file.to_string_lossy().into_owned(),
    ];
    if let Some(id) = key_hint {
        args.extend(["--key-hint".to_owned(), id.to_owned()]);
    }
    args
}

impl<'a> KeyFlow<'a> {
    /// Prepares a flow on `destination`; loads its backend credentials.
    pub fn new(deps: KeyFlowDeps<'a>, destination: &Destination) -> Result<Self, KeyFlowError> {
        check_secret_store_available(deps.secret_store)?;
        let backend = BackendCredentials::load_stored(destination, deps.secret_store).map_err(
            |e| match e {
                SecretError::LockedOrPromptRequired(msg) => KeyFlowError::SecretStoreLocked(msg),
                other => KeyFlowError::Failed {
                    step: KeyStep::ListKeys,
                    message: other.to_string(),
                },
            },
        )?;
        Ok(Self {
            deps,
            destination: destination.clone(),
            backend,
            flow: flow_nonce()?,
            added: RefCell::new(Vec::new()),
            stored_id: RefCell::new(None),
        })
    }

    /// Prepares a flow on `destination` using explicitly supplied `backend` credentials instead
    /// of reading them from the password store (used before a new destination is persisted).
    pub fn with_backend(
        deps: KeyFlowDeps<'a>,
        destination: &Destination,
        backend: BackendCredentials,
    ) -> Result<Self, KeyFlowError> {
        check_secret_store_available(deps.secret_store)?;
        Ok(Self {
            deps,
            destination: destination.clone(),
            backend,
            flow: flow_nonce()?,
            added: RefCell::new(Vec::new()),
            stored_id: RefCell::new(None),
        })
    }

    fn spec(&self, args: Vec<String>) -> ResticCommandSpec {
        let mut spec = ResticCommandSpec::for_destination(
            self.deps.resolved.binary.clone(),
            self.deps.kestic_binary,
            &self.destination,
            args,
        )
        .with_cache_dir(self.deps.cache_dir)
        .with_ssh_config(self.deps.ssh_config);
        spec.json_output = false;
        spec.low_priority = false;
        spec
    }

    fn redact_error(&self, output: &StepOutput, extra: &[&SecretText]) -> String {
        let mut secrets = self.backend.redaction_values();
        let stored_guard = if self.destination.password_via_env {
            self.deps
                .secret_store
                .get_secret(self.destination.id.as_str(), SECRET_KIND_REPO)
                .ok()
                .flatten()
        } else {
            None
        };
        if let Some(ref sv) = stored_guard
            && let Ok(text) = std::str::from_utf8(sv.as_bytes())
            && !text.is_empty()
        {
            secrets.push(text);
        }
        for s in extra {
            if let Ok(text) = std::str::from_utf8(s.expose())
                && !text.is_empty()
            {
                secrets.push(text);
            }
        }
        output.last_error_redacted(&secrets)
    }

    fn step(
        &self,
        step: KeyStep,
        args: Vec<String>,
        access: StepAccess<'_>,
        limit: Duration,
    ) -> Result<StepOutput, KeyFlowError> {
        let spec = self.spec(args);
        if matches!(access, StepAccess::Stored) && self.destination.password_via_env {
            let stored = match self
                .deps
                .secret_store
                .get_secret(self.destination.id.as_str(), SECRET_KIND_REPO)
            {
                Ok(Some(value)) => SecretText::from_bytes(value.as_bytes().to_vec()),
                Ok(None) => return Err(KeyFlowError::StoredPasswordWrong),
                Err(SecretError::LockedOrPromptRequired(msg)) => {
                    return Err(KeyFlowError::SecretStoreLocked(msg));
                }
                Err(other) => {
                    return Err(KeyFlowError::Failed {
                        step,
                        message: other.to_string(),
                    });
                }
            };
            return run_step(
                &spec,
                StepAccess::Env(&stored),
                &self.backend,
                limit,
                self.deps.limits.kill_grace,
            )
            .map_err(|e| KeyFlowError::Failed {
                step,
                message: e.to_string(),
            });
        }
        run_step(
            &spec,
            access,
            &self.backend,
            limit,
            self.deps.limits.kill_grace,
        )
        .map_err(|e| KeyFlowError::Failed {
            step,
            message: e.to_string(),
        })
    }

    fn password_file(&self, secret: &SecretText) -> Result<PasswordFile, KeyFlowError> {
        Ok(self.deps.runtime_dir.write_password(secret)?)
    }

    /// `key list --json`, optionally with a key hint. Exit 12 is "no key has this password";
    /// any other failure or an output that is no key list cannot be decided.
    fn list(
        &self,
        access: StepAccess<'_>,
        hint: Option<&str>,
        step: KeyStep,
        extra_redact: &[&SecretText],
    ) -> Result<ListResult, KeyFlowError> {
        let args = key_list_args(hint);
        let out = self.step(step, args, access, self.deps.limits.check)?;
        if out.wrong_password() {
            return Ok(ListResult::WrongPassword);
        }
        if !out.succeeded() {
            return Err(KeyFlowError::Unverifiable {
                step,
                message: self.redact_error(&out, extra_redact),
            });
        }
        KeyList::parse(&out.stdout)
            .map(ListResult::Listed)
            .map_err(|e| KeyFlowError::Unverifiable {
                step,
                message: e.to_string(),
            })
    }

    /// The key list as the stored password sees it.
    fn list_stored(&self, step: KeyStep) -> Result<KeyList, KeyFlowError> {
        let hint = self.stored_id.borrow().clone();
        match self.list(StepAccess::Stored, hint.as_deref(), step, &[])? {
            ListResult::Listed(list) => {
                *self.stored_id.borrow_mut() = Some(list.current().id.clone());
                Ok(list)
            }
            ListResult::WrongPassword => Err(KeyFlowError::StoredPasswordWrong),
        }
    }

    fn entered_step_access<'b>(
        file: Option<&'b PasswordFile>,
        secret: &'b SecretText,
    ) -> StepAccess<'b> {
        match file {
            Some(f) => StepAccess::File(f.path()),
            None => StepAccess::Env(secret),
        }
    }

    fn prepare_entered_file(
        &self,
        secret: &SecretText,
        via_env: bool,
    ) -> Result<Option<PasswordFile>, KeyFlowError> {
        if needs_env_over_file(secret, via_env) {
            Ok(None)
        } else {
            Ok(Some(self.password_file(secret)?))
        }
    }

    /// Whether key `id` opens with `secret`. A check that cannot decide counts as "no".
    fn opens(&self, id: &str, secret: &SecretText) -> Result<bool, KeyFlowError> {
        let file = self.password_file(secret)?;
        Ok(
            match self.list(
                StepAccess::File(file.path()),
                Some(id),
                KeyStep::ProveKey,
                &[secret],
            ) {
                Ok(ListResult::Listed(list)) => list.current().id == id,
                Ok(ListResult::WrongPassword) | Err(KeyFlowError::Unverifiable { .. }) => false,
                Err(e) => return Err(e),
            },
        )
    }

    fn record(&self, kind: FlowKind, before: &KeyList, new_id: Option<&str>) -> FlowRecord {
        FlowRecord {
            kind,
            destination_id: self.destination.id.as_str().to_owned(),
            before_ids: before.entries().iter().map(|e| e.id.clone()).collect(),
            new_id: new_id.map(str::to_owned),
            started: self
                .deps
                .clock
                .now_utc()
                .format(&Rfc3339)
                .unwrap_or_default(),
            pid: std::process::id(),
        }
    }

    /// The key list as the stored password sees it.
    pub fn stored_keys(&self) -> Result<KeyList, KeyFlowError> {
        self.list_stored(KeyStep::ListKeys)
    }

    /// Removes the flow record of this destination (end of a flow whose outcome is known).
    pub fn finish(&self) -> Result<(), KeyFlowError> {
        Ok(self.deps.runtime_dir.remove_record(&self.destination.id)?)
    }

    pub fn add_key(
        &self,
        new: &SecretText,
        kind: FlowKind,
        retries: u32,
    ) -> Result<KeyAdded, KeyFlowError> {
        let before = self.list_stored(KeyStep::ListKeys)?;
        let hint = self.stored_id.borrow().clone();
        self.add_key_with(
            AddAuth {
                access: StepAccess::Stored,
                hint: hint.as_deref(),
                redact: &[new],
            },
            &before,
            new,
            kind,
            retries,
        )
    }

    fn add_key_with(
        &self,
        auth: AddAuth<'_>,
        before: &KeyList,
        new: &SecretText,
        kind: FlowKind,
        retries: u32,
    ) -> Result<KeyAdded, KeyFlowError> {
        if let Some(problem) = password_problem(new) {
            return Err(KeyFlowError::PasswordUnusable(problem));
        }
        let new_file = self.password_file(new)?;
        let new_path = new_file.path().to_path_buf();
        self.require_unused(&new_path, new)?;
        self.deps
            .runtime_dir
            .write_record(&self.record(kind, before, None))?;
        let mut attempt_idx = 0;
        loop {
            let attempt = self.attempt_add(auth, &new_path)?;
            if let Some(id) = attempt.saved_id.as_deref() {
                let _ = self
                    .deps
                    .runtime_dir
                    .write_record(&self.record(kind, before, Some(id)));
            }
            match self.reconcile(auth, new, &new_path, before, attempt.saved_id.as_deref())? {
                Some(added) => {
                    *self.added.borrow_mut() = std::iter::once(&added.entry)
                        .chain(&added.duplicates)
                        .cloned()
                        .collect();
                    self.deps.runtime_dir.write_record(&self.record(
                        kind,
                        before,
                        Some(&added.entry.id),
                    ))?;
                    return Ok(added);
                }
                None if attempt.write_refused => {
                    self.finish()?;
                    return Err(KeyFlowError::ReadOnlyRepository(attempt.detail));
                }
                None if attempt_idx < retries => {
                    attempt_idx += 1;
                    self.require_unused(&new_path, new)?;
                }
                None => {
                    self.finish()?;
                    return Err(KeyFlowError::NotAdded);
                }
            }
        }
    }

    /// No key may open with the new password yet: `key list` with it must exit 12.
    fn require_unused(&self, new_path: &Path, new: &SecretText) -> Result<(), KeyFlowError> {
        match self.list(
            StepAccess::File(new_path),
            None,
            KeyStep::CheckNewPassword,
            &[new],
        )? {
            ListResult::WrongPassword => Ok(()),
            ListResult::Listed(_) => Err(KeyFlowError::PasswordInUse),
        }
    }

    /// One `key add`; returns any parsed new key ID plus whether restic reported a
    /// read-only / write-refusal error. Reconciliation decides whether a key was stored.
    fn attempt_add(&self, auth: AddAuth<'_>, new_path: &Path) -> Result<AddAttempt, KeyFlowError> {
        let args = key_add_args(new_path, auth.hint);
        let out = self.step(KeyStep::AddKey, args, auth.access, self.deps.limits.change)?;
        let saved_id = format!("{}\n{}", out.stdout, out.stderr)
            .lines()
            .find_map(|l| l.trim().strip_prefix("saved new key with ID "))
            .map(str::trim)
            .filter(|id| is_full_key_id(id))
            .map(str::to_owned);
        let write_refused = !out.timed_out
            && !out.succeeded()
            && saved_id.is_none()
            && !out.wrong_password()
            && if out.exit_code == Some(11) {
                is_local_repo_unwritable(&self.destination)
            } else {
                is_write_refusal_error(&out.stderr)
            };
        let detail = if write_refused {
            self.redact_error(&out, auth.redact)
        } else {
            String::new()
        };
        Ok(AddAttempt {
            saved_id,
            write_refused,
            detail,
        })
    }

    /// Finds the keys this flow stored. `None`: proven that no key has the new password (exit 12),
    /// so a retry is safe. A check that cannot decide stops the flow with the record kept.
    fn reconcile(
        &self,
        auth: AddAuth<'_>,
        new: &SecretText,
        new_path: &Path,
        before: &KeyList,
        saved_id: Option<&str>,
    ) -> Result<Option<KeyAdded>, KeyFlowError> {
        match self.list(
            StepAccess::File(new_path),
            saved_id,
            KeyStep::AddKey,
            auth.redact,
        )? {
            ListResult::WrongPassword if saved_id.is_some() => {
                return Err(KeyFlowError::Unverifiable {
                    step: KeyStep::AddKey,
                    message: "restic saved a key, but none opens with the new password".to_owned(),
                });
            }
            ListResult::WrongPassword => return Ok(None),
            ListResult::Listed(_) => {}
        }
        let after = match self.list(auth.access, auth.hint, KeyStep::AddKey, auth.redact)? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::StoredPasswordWrong),
        };
        let mut ours = Vec::new();
        for entry in after.new_since(before) {
            if self.opens(&entry.id, new)? {
                ours.push(entry.clone());
            }
        }
        if ours.is_empty() {
            return Err(KeyFlowError::Unverifiable {
                step: KeyStep::AddKey,
                message: "a key opens with the new password but none of the new keys".to_owned(),
            });
        }
        ours.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
        let adopted = saved_id
            .and_then(|id| ours.iter().position(|e| e.id == id))
            .unwrap_or(0);
        let entry = ours.remove(adopted);
        Ok(Some(KeyAdded {
            destination: self.destination.id.clone(),
            flow: self.flow,
            entry,
            duplicates: ours,
        }))
    }

    /// Rule 2: `snapshots` with the new password through exactly this key exits 0, and the key
    /// list marks it current for that password.
    pub fn prove(&self, added: &KeyAdded, new: &SecretText) -> Result<KeyProven, KeyFlowError> {
        self.prove_key(&added.entry.id, new)?;
        Ok(KeyProven {
            flow: self.flow,
            id: added.entry.id.clone(),
        })
    }

    fn prove_key(&self, id: &str, secret: &SecretText) -> Result<(), KeyFlowError> {
        let file = self.password_file(secret)?;
        self.prove_with(id, StepAccess::File(file.path()), &[secret])
    }

    fn prove_with(
        &self,
        id: &str,
        access: StepAccess<'_>,
        extra_redact: &[&SecretText],
    ) -> Result<(), KeyFlowError> {
        let args = [
            "snapshots",
            "--json",
            "--no-lock",
            "--latest",
            "1",
            "--key-hint",
            id,
        ]
        .map(str::to_owned)
        .to_vec();
        let out = self.step(KeyStep::ProveKey, args, access, self.deps.limits.check)?;
        if out.wrong_password() {
            return Err(KeyFlowError::ProofFailed);
        }
        if !out.succeeded() {
            return Err(KeyFlowError::Unverifiable {
                step: KeyStep::ProveKey,
                message: self.redact_error(&out, extra_redact),
            });
        }
        match self.list(access, Some(id), KeyStep::ProveKey, extra_redact)? {
            ListResult::Listed(list) if list.current().id == id => Ok(()),
            _ => Err(KeyFlowError::ProofFailed),
        }
    }

    /// Rule 3 for an Alltags password: store `new` for the destination and read it back exactly.
    /// On any failure the previous stored password is put back.
    pub fn secure_stored(
        &self,
        added: &KeyAdded,
        new: &SecretText,
    ) -> Result<NewSecretSecured, KeyFlowError> {
        let store = self.deps.secret_store;
        let id = self.destination.id.as_str();
        let fail = |e: SecretError| match e {
            SecretError::LockedOrPromptRequired(msg) => KeyFlowError::SecretStoreLocked(msg),
            other => KeyFlowError::SecretNotSecured(other.to_string()),
        };
        let previous = store.get_secret(id, SECRET_KIND_REPO).map_err(&fail)?;
        let stored = store
            .set_secret(id, SECRET_KIND_REPO, &new.to_secret_value())
            .and_then(|()| store.get_secret(id, SECRET_KIND_REPO));
        match stored {
            Ok(Some(read)) if new.matches_stored(&read) => Ok(NewSecretSecured {
                flow: self.flow,
                id: added.entry.id.clone(),
            }),
            other => {
                if let Some(old) = previous {
                    // Best effort: the old key still exists, so its password must stay usable.
                    let _ = store.set_secret(id, SECRET_KIND_REPO, &old);
                }
                Err(match other {
                    Err(e) => fail(e),
                    _ => KeyFlowError::SecretNotSecured(
                        "the stored password differs from the new one".to_owned(),
                    ),
                })
            }
        }
    }

    /// Rule 3 for a recovery key: the user confirmed the kit as stored safely in this flow.
    pub fn confirm_recovery_kit(
        &self,
        added: &KeyAdded,
        stored_safely: bool,
    ) -> Result<NewSecretSecured, KeyFlowError> {
        if !stored_safely {
            return Err(KeyFlowError::NotConfirmed);
        }
        Ok(NewSecretSecured {
            flow: self.flow,
            id: added.entry.id.clone(),
        })
    }

    /// Rules 4 and 5, then `key remove <target>`. Every check runs right before the removal; the
    /// first failing one refuses without calling `key remove`.
    pub fn remove_key(
        &self,
        grant: &RemovalGrant,
        target: &str,
        role: &ExpectedRole<'_>,
        staying: &[Staying<'_>],
        present: &[&str],
    ) -> Result<(), KeyFlowError> {
        if grant.destination != self.destination.id || grant.flow != self.flow {
            return Err(KeyFlowError::RemovalRefused(
                RemovalRefusal::OtherDestination,
            ));
        }
        self.remove_checked(target, role, staying, present, true)
    }

    /// The key [`Self::add_key`] adopted in this flow and not withdrawn since.
    pub fn added_key(&self) -> Option<KeyEntry> {
        self.added.borrow().first().cloned()
    }

    /// Every key [`Self::add_key`] found for the new password and this flow has not removed
    /// since, the adopted one first.
    pub fn added_keys(&self) -> Vec<KeyEntry> {
        self.added.borrow().clone()
    }

    fn forget_added(&self, id: &str) {
        self.added.borrow_mut().retain(|entry| entry.id != id);
    }

    /// Removes the keys this flow added, when the flow cannot finish: each must open with
    /// `passphrase`, and the stored key stays and is proven first, under the rules of
    /// [`Self::remove_key`]. Without such keys there is nothing to do; a key that cannot be
    /// removed stops the withdrawal and stays in [`Self::added_keys`].
    pub fn withdraw_added_key(&self, passphrase: &SecretText) -> Result<(), KeyFlowError> {
        if self.added.borrow().is_empty() {
            return Ok(());
        }
        let stored = self.list_stored(KeyStep::RemoveKey)?.current().id.clone();
        self.withdraw_with(
            &Staying {
                id: stored,
                access: StayingAccess::Stored,
            },
            passphrase,
            true,
        )
    }

    fn withdraw_with(
        &self,
        staying: &Staying<'_>,
        duplicate_secret: &SecretText,
        check_stored: bool,
    ) -> Result<(), KeyFlowError> {
        let keys = self.added_keys();
        if keys.is_empty() {
            return Ok(());
        }
        for entry in keys.iter().rev() {
            self.remove_checked(
                &entry.id,
                &ExpectedRole::DuplicateOf(duplicate_secret),
                std::slice::from_ref(staying),
                &[],
                check_stored,
            )?;
            self.forget_added(&entry.id);
        }
        Ok(())
    }

    fn remove_checked(
        &self,
        target: &str,
        role: &ExpectedRole<'_>,
        staying: &[Staying<'_>],
        present: &[&str],
        check_stored: bool,
    ) -> Result<(), KeyFlowError> {
        let refuse = |r| Err(KeyFlowError::RemovalRefused(r));
        if staying.is_empty() || staying.iter().any(|s| s.id == target) {
            return refuse(RemovalRefusal::NoStayingKey);
        }
        if !is_full_key_id(target) || present.contains(&target) {
            return refuse(RemovalRefusal::NotListed);
        }
        // The first staying key opens the repository for the list and the removal.
        enum StayingAccessMethod<'b> {
            Stored,
            File(PasswordFile),
            Env(&'b SecretText),
        }
        impl StayingAccessMethod<'_> {
            fn step_access(&self) -> StepAccess<'_> {
                match self {
                    Self::Stored => StepAccess::Stored,
                    Self::File(file) => StepAccess::File(file.path()),
                    Self::Env(secret) => StepAccess::Env(secret),
                }
            }
        }
        let mut files: Vec<(String, StayingAccessMethod<'_>)> = Vec::new();
        let mut extra_redact: Vec<&SecretText> = Vec::new();
        for key in staying {
            let method = match key.access {
                StayingAccess::Stored => StayingAccessMethod::Stored,
                StayingAccess::Secret(secret) => {
                    extra_redact.push(secret);
                    StayingAccessMethod::File(self.password_file(secret)?)
                }
                StayingAccess::SecretEnv(secret) => {
                    extra_redact.push(secret);
                    StayingAccessMethod::Env(secret)
                }
            };
            files.push((key.id.clone(), method));
        }

        for (id, method) in &files {
            self.prove_with(id, method.step_access(), &extra_redact)?;
        }
        let (main_id, main_method) = &files[0];
        let main = main_method.step_access();
        let fresh = match self.list(main, Some(main_id), KeyStep::RemoveKey, &extra_redact)? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::ProofFailed),
        };
        let Some(entry) = fresh.get(target) else {
            return refuse(RemovalRefusal::NotListed);
        };
        if entry.current
            || (check_stored && self.list_stored(KeyStep::RemoveKey)?.current().id == target)
        {
            return refuse(RemovalRefusal::CurrentKey);
        }
        let must_stay = staying
            .iter()
            .map(|s| s.id.as_str())
            .chain(present.iter().copied());
        if must_stay.clone().any(|id| fresh.get(id).is_none()) {
            return refuse(RemovalRefusal::StayingKeyMissing);
        }
        if !self.role_matches(entry, role)? {
            return refuse(RemovalRefusal::RoleMismatch);
        }
        let args = key_remove_args(target, Some(main_id));
        self.step(KeyStep::RemoveKey, args, main, self.deps.limits.change)?;
        let after = match self.list(main, Some(main_id), KeyStep::RemoveKey, &extra_redact)? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::StayingKeyLost),
        };
        if after.get(target).is_some() {
            return Err(KeyFlowError::NotRemoved);
        }
        if must_stay.into_iter().any(|id| after.get(id).is_none()) {
            return Err(KeyFlowError::StayingKeyLost);
        }
        Ok(())
    }

    fn role_matches(
        &self,
        entry: &KeyEntry,
        role: &ExpectedRole<'_>,
    ) -> Result<bool, KeyFlowError> {
        Ok(match role {
            ExpectedRole::RecoveryKey {
                user_name,
                host_name,
                created,
            }
            | ExpectedRole::OldDailyKey {
                user_name,
                host_name,
                created,
            } => {
                entry.user_name == *user_name
                    && entry.host_name == *host_name
                    && created_plausible(created, &entry.created)
            }
            ExpectedRole::DuplicateOf(secret) => self.opens(&entry.id, secret)?,
        })
    }

    /// A new recovery key with `passphrase`, confirmed as stored safely: add (one retry when
    /// nothing was stored), prove, and remove duplicates of this flow. The flow record stays
    /// until the caller has recorded the key and calls [`Self::finish`]; a caller that cannot
    /// record it takes it back with [`Self::withdraw_added_key`].
    pub fn create_recovery_key(
        &self,
        passphrase: &SecretText,
        stored_safely: bool,
    ) -> Result<RecoveryKeyCreated, KeyFlowError> {
        let (entry, _grant) =
            self.add_recovery_key(passphrase, stored_safely, FlowKind::CreateRecoveryKit)?;
        Ok(RecoveryKeyCreated { entry })
    }

    /// Like [`Self::create_recovery_key`], for a key that replaces the recorded recovery key;
    /// the result permits [`Self::remove_old_recovery_key`] in this flow.
    pub fn renew_recovery_key(
        &self,
        passphrase: &SecretText,
        stored_safely: bool,
    ) -> Result<RecoveryKeyRenewed, KeyFlowError> {
        let (entry, grant) =
            self.add_recovery_key(passphrase, stored_safely, FlowKind::RenewRecoveryKit)?;
        Ok(RecoveryKeyRenewed { entry, grant })
    }

    fn add_recovery_key(
        &self,
        passphrase: &SecretText,
        stored_safely: bool,
        kind: FlowKind,
    ) -> Result<(KeyEntry, RemovalGrant), KeyFlowError> {
        if !stored_safely {
            return Err(KeyFlowError::NotConfirmed);
        }
        let added = self.add_key(passphrase, kind, 1)?;
        let proven = self.prove(&added, passphrase)?;
        let secured = self.confirm_recovery_kit(&added, stored_safely)?;
        let grant = RemovalGrant::new(&added, &proven, &secured).ok_or(
            KeyFlowError::RemovalRefused(RemovalRefusal::OtherDestination),
        )?;
        for duplicate in &added.duplicates {
            self.remove_key(
                &grant,
                &duplicate.id,
                &ExpectedRole::DuplicateOf(passphrase),
                &[Staying {
                    id: added.entry.id.clone(),
                    access: StayingAccess::Secret(passphrase),
                }],
                &[],
            )?;
            self.forget_added(&duplicate.id);
        }
        // The stored Alltags key is untouched and still opens the repository.
        let stored_current = self.list_stored(KeyStep::ProveKey)?.current().id.clone();
        self.prove_with(&stored_current, StepAccess::Stored, &[passphrase])?;
        Ok((added.entry, grant))
    }

    /// Removes `old`, the recovery key `renewed` replaces, with the role recorded for it: the
    /// stored key and the new recovery key (opened with `passphrase`) stay, and both are proven
    /// right before the removal.
    pub fn remove_old_recovery_key(
        &self,
        renewed: &RecoveryKeyRenewed,
        passphrase: &SecretText,
        old: &str,
        role: &ExpectedRole<'_>,
    ) -> Result<(), KeyFlowError> {
        let stored = self.list_stored(KeyStep::RemoveKey)?.current().id.clone();
        self.remove_key(
            &renewed.grant,
            old,
            role,
            &[
                Staying {
                    id: stored,
                    access: StayingAccess::Stored,
                },
                Staying {
                    id: renewed.entry.id.clone(),
                    access: StayingAccess::Secret(passphrase),
                },
            ],
            &[],
        )
    }

    /// Removes `target`, a recovery key recorded for a later removal, with the role recorded for
    /// it. The stored key stays and is proven right before the removal; every key in `present`
    /// must still be listed before and after it.
    pub fn remove_pending_key(
        &self,
        target: &str,
        role: &ExpectedRole<'_>,
        present: &[&str],
    ) -> Result<(), KeyFlowError> {
        let stored = self.list_stored(KeyStep::RemoveKey)?.current().id.clone();
        self.remove_checked(
            target,
            role,
            &[Staying {
                id: stored,
                access: StayingAccess::Stored,
            }],
            present,
            true,
        )
    }

    /// The key list as opened by `passphrase` via a private runtime password file.
    pub fn list_with_passphrase(&self, passphrase: &SecretText) -> Result<KeyList, KeyFlowError> {
        self.list_with_entered_password(passphrase, false)
    }

    /// Lists the keys using `entered` directly, choosing `--password-file` (`via_env = false`) or
    /// `RESTIC_PASSWORD` (`via_env = true`).
    pub fn list_with_entered_password(
        &self,
        entered: &SecretText,
        via_env: bool,
    ) -> Result<KeyList, KeyFlowError> {
        let file = self.prepare_entered_file(entered, via_env)?;
        let access = Self::entered_step_access(file.as_ref(), entered);
        match self.list(access, None, KeyStep::ListKeys, &[entered])? {
            ListResult::Listed(list) => Ok(list),
            ListResult::WrongPassword => Err(KeyFlowError::StoredPasswordWrong),
        }
    }

    /// Adds a new everyday key with `new_daily` using `recovery` via `--password-file`.
    pub fn add_daily_key_with_passphrase(
        &self,
        recovery: &SecretText,
        new_daily: &SecretText,
    ) -> Result<DailyKeyConnected, KeyFlowError> {
        self.add_daily_key_with_entered_password(recovery, new_daily, false)
    }

    /// Adds a new everyday key with `new_daily` using `entered` (either `--password-file` or
    /// `RESTIC_PASSWORD` when `via_env` is true), proves both keys, stores only `new_daily`, and
    /// removes any duplicate keys created by retries of this flow.
    pub fn add_daily_key_with_entered_password(
        &self,
        entered: &SecretText,
        new_daily: &SecretText,
        via_env: bool,
    ) -> Result<DailyKeyConnected, KeyFlowError> {
        let rec_file = self.prepare_entered_file(entered, via_env)?;
        let access = Self::entered_step_access(rec_file.as_ref(), entered);
        let before = match self.list(access, None, KeyStep::ListKeys, &[entered])? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::StoredPasswordWrong),
        };
        let recovery_entry = before.current().clone();
        let redact = [entered, new_daily];
        let auth = AddAuth {
            access,
            hint: Some(&recovery_entry.id),
            redact: &redact,
        };
        let added = self.add_key_with(
            auth,
            &before,
            new_daily,
            FlowKind::ConnectRecoveryPassphrase,
            1,
        )?;
        let proven = self.prove(&added, new_daily)?;
        self.prove_with(&recovery_entry.id, access, &redact)?;
        let secured = self.secure_stored(&added, new_daily)?;
        let grant = RemovalGrant::new(&added, &proven, &secured).ok_or(
            KeyFlowError::RemovalRefused(RemovalRefusal::OtherDestination),
        )?;
        for duplicate in &added.duplicates {
            self.remove_key(
                &grant,
                &duplicate.id,
                &ExpectedRole::DuplicateOf(new_daily),
                &[
                    Staying {
                        id: added.entry.id.clone(),
                        access: StayingAccess::Stored,
                    },
                    Staying {
                        id: recovery_entry.id.clone(),
                        access: StayingAccess::for_entered(entered, via_env),
                    },
                ],
                &[],
            )?;
            self.forget_added(&duplicate.id);
        }
        Ok(DailyKeyConnected {
            entry: added.entry,
            recovery_entry,
            grant,
        })
    }

    /// Withdraws any keys added by this flow using `recovery` via `--password-file`.
    pub fn withdraw_added_key_with_passphrase(
        &self,
        recovery: &SecretText,
        new_daily: &SecretText,
    ) -> Result<(), KeyFlowError> {
        self.withdraw_added_key_with_entered_password(recovery, new_daily, false)
    }

    /// Withdraws any keys added by this flow using `entered` instead of the stored password
    /// (used when persisting a newly connected destination fails before completion).
    pub fn withdraw_added_key_with_entered_password(
        &self,
        entered: &SecretText,
        new_daily: &SecretText,
        via_env: bool,
    ) -> Result<(), KeyFlowError> {
        if self.added.borrow().is_empty() {
            return Ok(());
        }
        let recovery_id = self
            .list_with_entered_password(entered, via_env)?
            .current()
            .id
            .clone();
        self.withdraw_with(
            &Staying {
                id: recovery_id,
                access: StayingAccess::for_entered(entered, via_env),
            },
            new_daily,
            false,
        )
    }

    /// Removes `target` as an old everyday key under all five key-write-path rules, proving both
    /// the stored `new_daily_id` key and the `recovery_id` key right before removal.
    pub fn remove_old_daily_key(
        &self,
        grant: &RemovalGrant,
        recovery: &SecretText,
        recovery_id: &str,
        new_daily_id: &str,
        target: &str,
        role: &ExpectedRole<'_>,
    ) -> Result<(), KeyFlowError> {
        self.remove_old_daily_key_with_staying(
            grant,
            &Staying {
                id: recovery_id.to_owned(),
                access: StayingAccess::Secret(recovery),
            },
            new_daily_id,
            target,
            role,
        )
    }

    /// Removes `target` as an old everyday key, proving `new_daily_id` and `recovery` (which may
    /// use file or `RESTIC_PASSWORD` access) right before removal.
    pub fn remove_old_daily_key_with_staying(
        &self,
        grant: &RemovalGrant,
        recovery: &Staying<'_>,
        new_daily_id: &str,
        target: &str,
        role: &ExpectedRole<'_>,
    ) -> Result<(), KeyFlowError> {
        if grant.destination != self.destination.id {
            return Err(KeyFlowError::RemovalRefused(
                RemovalRefusal::OtherDestination,
            ));
        }
        self.remove_checked(
            target,
            role,
            &[
                Staying {
                    id: new_daily_id.to_owned(),
                    access: StayingAccess::Stored,
                },
                Staying {
                    id: recovery.id.clone(),
                    access: match recovery.access {
                        StayingAccess::Stored => StayingAccess::Stored,
                        StayingAccess::Secret(s) => StayingAccess::Secret(s),
                        StayingAccess::SecretEnv(s) => StayingAccess::SecretEnv(s),
                    },
                },
            ],
            &[],
            true,
        )
    }

    /// The directory of this flow's password files.
    pub fn password_dir(&self) -> PathBuf {
        self.deps.runtime_dir.password_dir().to_path_buf()
    }
}

struct AddAttempt {
    saved_id: Option<String>,
    write_refused: bool,
    detail: String,
}

/// Whether `stderr` from `restic key add` indicates the repository refused writing (read-only or
/// append-only), as opposed to wrong password, lock conflict, or transient/generic failures.
pub fn is_write_refusal_error(stderr: &str) -> bool {
    stderr.lines().any(|line| {
        let line_lower = line.to_ascii_lowercase();
        if line_lower.contains("subprocess ssh:")
            || line_lower.contains("unable to start the sftp session")
        {
            return false;
        }
        const OS_OPS: [&str; 7] = [
            "open ", "lstat ", "mkdir ", "stat ", "write ", "rename ", "remove ",
        ];
        let is_os_or_dns_path = OS_OPS.iter().any(|op| {
            line_lower.starts_with(op)
                || line_lower
                    .match_indices(op)
                    .any(|(i, _)| matches!(line_lower.as_bytes()[i - 1], b' ' | b':' | b'\t'))
        }) || line_lower.contains("lookup ");
        let cleaned = if is_os_or_dns_path {
            line.rsplit_once(": ")
                .map_or_else(|| line_lower.clone(), |(_, tail)| tail.to_ascii_lowercase())
        } else {
            line.split_whitespace()
                .filter(|word| {
                    if word.contains('/') || word.contains("://") || word.contains('[') {
                        return false;
                    }
                    let stripped = word
                        .trim_matches(|c: char| !c.is_alphanumeric() && c != ':')
                        .trim_end_matches(':');
                    !stripped.rsplit_once(':').is_some_and(|(host, port)| {
                        !host.is_empty()
                            && !port.is_empty()
                            && port.bytes().all(|b| b.is_ascii_digit())
                    })
                })
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        };
        const MARKERS: [&str; 17] = [
            "403 forbidden",
            "unexpected http response (403)",
            "http 403",
            "405 method not allowed",
            "unexpected http response (405)",
            "http 405",
            "accessdenied",
            "access denied",
            "append-only",
            "append only",
            "immutable",
            "read-only",
            "readonly",
            "ssh_fx_permission_denied",
            "sftp: permission denied",
            "read-only file system",
            "operation not permitted",
        ];
        if MARKERS.iter().any(|m| cleaned.contains(m)) {
            return true;
        }
        cleaned.contains("permission denied")
            && !cleaned.contains("publickey")
            && !cleaned.contains("keyboard-interactive")
    })
}

#[cfg(test)]
mod tests;
