// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Public types, proof tokens, time limits, and error definitions for [`super::flow::KeyFlow`].

use crate::clock::Clock;
use crate::keys::files::{KeyFilesError, KeyRuntimeDir};
use crate::keys::list::{KeyEntry, KeyList, created_plausible};
use crate::keys::recovery_kit::PasswordProblem;
use crate::keys::runner::StepAccess;
use crate::keys::secret_text::SecretText;
use crate::provider::ResolvedRestic;
use crate::secrets::SecretStore;
use std::path::Path;
use std::time::Duration;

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

/// How to open the repository with a key that stays.
#[derive(Clone, Copy)]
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

pub(super) fn needs_env_over_file(secret: &SecretText, via_env: bool) -> bool {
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
    pub(super) recovery_entry: KeyEntry,
    pub(super) grant: super::flow::RemovalGrant,
}

impl DailyKeyConnected {
    /// Consumes this result into its key entries and the grant required by
    /// [`super::flow::KeyFlow::remove_old_daily_key_with_staying`].
    pub fn into_parts(self) -> (KeyEntry, KeyEntry, super::flow::RemovalGrant) {
        (self.entry, self.recovery_entry, self.grant)
    }
}

/// The recovery key a flow created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryKeyCreated {
    pub entry: KeyEntry,
}

/// A new recovery key that replaces an older one, with the permission of this flow to remove
/// the older key. Only [`super::flow::KeyFlow::renew_recovery_key`] makes one.
pub struct RecoveryKeyRenewed {
    pub entry: KeyEntry,
    pub(super) grant: super::flow::RemovalGrant,
}

/// A new everyday key added, proven, and secured in the password store during a repository
/// password change, together with the grant required to remove the previous everyday key.
pub struct DailyKeyChanged {
    pub entry: KeyEntry,
    pub(super) grant: super::flow::RemovalGrant,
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

pub(super) enum ListResult {
    Listed(KeyList),
    WrongPassword,
}

#[derive(Clone, Copy)]
pub(super) struct AddAuth<'a> {
    pub(super) access: StepAccess<'a>,
    pub(super) hint: Option<&'a str>,
    pub(super) redact: &'a [&'a SecretText],
}

pub(super) struct AddAttempt {
    pub(super) saved_id: Option<String>,
    pub(super) write_refused: bool,
    pub(super) detail: String,
}
