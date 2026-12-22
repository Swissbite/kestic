// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Domain rules for editing the connection of a saved destination: credential resolution across
//! same-server vs. server-change edits, repository ID comparison, password validation, and
//! preserved destination fields.

use crate::clock::Clock;
use crate::destination::connect::{ConnectPasswordError, validate_connect_password};
use crate::destination::credentials::BackendCredentials;
use crate::destination::repo_identity::{
    RepositoryId, RepositoryMatch, connection_changed, decide, same_server,
};
use crate::destination::{
    DestinationError, DestinationSetupMode, RepoPasswordDelivery,
    check_existing_repository_with_delivery, local,
};
use crate::keys::password::{PasswordProblem, check_password};
use crate::model::{Destination, DestinationKind, DestinationSecretRefs, ResticProvider};
use crate::provider::{ResticProviderError, resolve_and_check_in};
use crate::restic::ResticRuntime;
use crate::secrets::{InMemorySecretStore, SecretError, SecretStore};
use std::ffi::OsStr;
use std::path::Path;

/// Why an edited connection could not be checked.
#[derive(Debug)]
pub enum DestinationEditError {
    /// A credential the backend needs is neither entered nor saved for this server: the variable
    /// restic reads it from.
    CredentialsRequired(String),
    MissingRepoPassword,
    NotWritable(String),
    Secret(SecretError),
    Restic(ResticProviderError),
    Destination(DestinationError),
}

impl From<SecretError> for DestinationEditError {
    fn from(err: SecretError) -> Self {
        Self::Secret(err)
    }
}

impl From<DestinationError> for DestinationEditError {
    fn from(err: DestinationError) -> Self {
        Self::Destination(err)
    }
}

/// Outcome of checking an edited destination connection.
#[derive(Debug, Clone)]
pub enum DestinationEditVerdict {
    /// The destination's own repository: the credentials to save and the repository ID to store.
    Same {
        credentials: BackendCredentials,
        repository_id: RepositoryId,
    },
    /// Another repository, or none Kestic could compare with: the ID found at the edited
    /// connection and the one Kestic knows, when it knows one.
    Other {
        found: RepositoryId,
        expected: Option<RepositoryId>,
    },
}

/// Dependencies needed to check an edited destination connection against restic.
#[derive(Clone, Copy)]
pub struct DestinationEditDeps<'a> {
    pub provider: &'a ResticProvider,
    pub kestic_binary: &'a Path,
    pub secret_store: &'a (dyn SecretStore + Send + Sync),
    pub clock: &'a dyn Clock,
    pub runtime_dir: Option<&'a Path>,
    pub ssh_config: Option<&'a Path>,
    pub program_search_path: Option<&'a OsStr>,
}

/// Inputs for checking an edit of a saved destination.
pub struct DestinationEditCheck<'a> {
    pub saved: &'a Destination,
    pub edited: &'a Destination,
    pub entered: BackendCredentials,
    pub stored_id: Option<RepositoryId>,
    pub deps: DestinationEditDeps<'a>,
}

/// Why an entered repository password in `UpdateDestination` is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationUpdatePasswordError {
    InvalidPassword(PasswordProblem),
    ContainsNul,
}

/// Resolves credentials for an edited connection: entered ones completed with stored ones only
/// when staying on the same server. A REST password is required after a server change only if
/// one was stored for the previous server.
pub fn resolve_edit_credentials(
    saved: &Destination,
    edited: &Destination,
    entered: &BackendCredentials,
    store: &dyn SecretStore,
) -> Result<BackendCredentials, DestinationEditError> {
    let on_same_server = same_server(&saved.kind, &edited.kind);
    let credentials = if on_same_server {
        entered.clone().or_stored(edited, store)?
    } else {
        entered.clone()
    };
    let Some(missing) = credentials.first_missing(&edited.kind) else {
        return Ok(credentials);
    };
    let required = match edited.kind {
        DestinationKind::Rest { .. } => {
            !on_same_server && !BackendCredentials::load_stored(saved, store)?.is_empty()
        }
        _ => true,
    };
    if required {
        let name = edited
            .kind
            .backend_secret_slots()
            .into_iter()
            .find(|slot| slot.kind == missing)
            .map_or_else(|| missing.key_name().into_owned(), |slot| slot.env_name);
        return Err(DestinationEditError::CredentialsRequired(name));
    }
    Ok(credentials)
}

/// Compares a repository ID found at an unchanged connection with the stored ID: when no ID was
/// stored yet, the found ID counts as the destination's own; otherwise it must match.
pub fn decide_unchanged_connection(
    stored_id: Option<&RepositoryId>,
    found: &RepositoryId,
) -> RepositoryMatch {
    match stored_id {
        Some(stored) if stored != found => RepositoryMatch::Other,
        _ => RepositoryMatch::Same,
    }
}

/// Formats the `OtherRepository` detail: short ID found, followed by short ID expected if known.
pub fn other_repository_detail(found: &RepositoryId, expected: Option<&RepositoryId>) -> String {
    match expected {
        Some(expected) => format!("{} {}", found.short(), expected.short()),
        None => found.short().to_string(),
    }
}

/// Whether `UpdateDestination` edits the connection (address/kind change, entered credentials, or
/// re-initializing in place).
pub fn update_edits_connection(
    saved: &Destination,
    updated: &Destination,
    entered: &BackendCredentials,
    setup_mode: DestinationSetupMode,
) -> bool {
    connection_changed(&saved.kind, &updated.kind)
        || !entered.is_empty()
        || setup_mode == DestinationSetupMode::InitNew
}

/// Validates `repo_password` for `UpdateDestination`: `InitNew` applies full key password rules,
/// while `ConnectExisting` rejects only NUL bytes.
pub fn validate_update_password(
    setup_mode: DestinationSetupMode,
    repo_password: &str,
) -> Result<(), DestinationUpdatePasswordError> {
    if setup_mode == DestinationSetupMode::InitNew {
        check_password(repo_password).map_err(DestinationUpdatePasswordError::InvalidPassword)
    } else if repo_password.contains('\0') {
        Err(DestinationUpdatePasswordError::ContainsNul)
    } else {
        Ok(())
    }
}

/// Copies daemon-owned destination fields (`secrets`, `maintenance`, `recovery_kit`, `read_only`,
/// `password_via_env`) onto `updated` before saving: `secrets` are always derived canonically from
/// `updated`'s ID and kind; a newly initialized repository clears kit/read-only/env-password
/// flags, while a regular edit preserves them from `current`.
pub fn apply_destination_edit(
    current: &Destination,
    updated: &mut Destination,
    new_repository: bool,
) {
    updated.secrets = DestinationSecretRefs::for_destination(&updated.id, &updated.kind);
    updated.maintenance = current.maintenance.clone();
    if new_repository {
        updated.clear_recovery_kit();
        updated.read_only = false;
        updated.password_via_env = false;
        updated.untagged_retention = crate::model::UntaggedRetentionConfig::default();
    } else {
        updated.take_recovery_kit_from(current);
        updated.read_only = current.read_only;
        updated.password_via_env = current.password_via_env;
        updated.untagged_retention = current.untagged_retention.clone();
    }
    if !connection_changed(&current.kind, &updated.kind) {
        updated.take_removable_metadata_from(current);
    }
}

/// Validates a new repository password entered for changing the stored password: must be
/// non-empty and free of NUL bytes.
pub fn validate_password_change(new_password: &str) -> Result<(), ConnectPasswordError> {
    validate_connect_password(new_password)
}

/// Applies the `password_via_env` outcome of a verified password change to `dest`, returning
/// `true` when `dest.password_via_env` changed and configuration must be saved.
pub fn apply_password_change(dest: &mut Destination, used_env_password: bool) -> bool {
    if dest.password_via_env == used_env_password {
        return false;
    }
    dest.password_via_env = used_env_password;
    true
}

/// Whether a newly read repository ID should be persisted for `dest`: only when none was stored
/// yet, or when the same ID gained or changed its format version.
pub fn should_remember_repository_id(
    stored_id: Option<&RepositoryId>,
    found: &RepositoryId,
) -> bool {
    match stored_id {
        None => true,
        Some(known) => {
            *known == *found
                && found.format_version().is_some()
                && known.format_version() != found.format_version()
        }
    }
}

/// A local folder Kestic is to write the next backups to must be writable.
fn check_writable(kind: &DestinationKind) -> Result<(), DestinationEditError> {
    let DestinationKind::Local { path } = kind else {
        return Ok(());
    };
    local::probe_writable(path).map_err(|err| DestinationEditError::NotWritable(err.to_string()))
}

/// Checks an edited destination connection: resolves credentials, enforces local writability on
/// connection change, loads the stored repo password, probes the edited address (and saved
/// address concurrently when no repository ID is stored yet), and decides `Same` vs. `Other`.
pub fn check_edited_connection(
    check: &DestinationEditCheck<'_>,
) -> Result<DestinationEditVerdict, DestinationEditError> {
    let store = check.deps.secret_store;
    let credentials = resolve_edit_credentials(check.saved, check.edited, &check.entered, store)?;
    let changed = connection_changed(&check.saved.kind, &check.edited.kind);
    if changed && !check.saved.read_only {
        check_writable(&check.edited.kind)?;
    }
    let delivery = if check.saved.password_via_env {
        RepoPasswordDelivery::Env
    } else {
        RepoPasswordDelivery::Command
    };
    let password = store
        .get_secret(&check.saved.id, &crate::secrets::SecretKind::Repo)?
        .ok_or(DestinationEditError::MissingRepoPassword)?;
    let resolved = resolve_and_check_in(check.deps.provider, check.deps.program_search_path)
        .map_err(DestinationEditError::Restic)?;
    let temp_store = InMemorySecretStore::new();
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: check.deps.kestic_binary,
        secret_store: &temp_store,
        clock: check.deps.clock,
        cache_dir: None,
        runtime_dir: check.deps.runtime_dir,
        ssh_config: check.deps.ssh_config,
    };
    let read_edited = || {
        check_existing_repository_with_delivery(
            check.edited,
            &password,
            &credentials,
            &runtime,
            delivery,
        )
    };
    if !changed {
        let repository_id = read_edited()?;
        return Ok(
            match decide_unchanged_connection(check.stored_id.as_ref(), &repository_id) {
                RepositoryMatch::Other => DestinationEditVerdict::Other {
                    found: repository_id,
                    expected: check.stored_id.clone(),
                },
                RepositoryMatch::Same => DestinationEditVerdict::Same {
                    credentials,
                    repository_id,
                },
            },
        );
    }
    let (found, known) = match &check.stored_id {
        Some(stored) => (read_edited(), Some(stored.clone())),
        None => {
            let saved_credentials = BackendCredentials::load_stored(check.saved, store)?;
            std::thread::scope(|scope| {
                let at_saved = scope.spawn(|| {
                    let saved_store = InMemorySecretStore::new();
                    let saved_runtime = ResticRuntime {
                        resolved: &resolved,
                        kestic_binary: check.deps.kestic_binary,
                        secret_store: &saved_store,
                        clock: check.deps.clock,
                        cache_dir: None,
                        runtime_dir: check.deps.runtime_dir,
                        ssh_config: check.deps.ssh_config,
                    };
                    check_existing_repository_with_delivery(
                        check.saved,
                        &password,
                        &saved_credentials,
                        &saved_runtime,
                        delivery,
                    )
                    .ok()
                });
                let found = read_edited();
                (found, at_saved.join().ok().flatten())
            })
        }
    };
    let found = found?;
    Ok(match decide(known.as_ref(), &found) {
        RepositoryMatch::Same => DestinationEditVerdict::Same {
            credentials,
            repository_id: found,
        },
        RepositoryMatch::Other => DestinationEditVerdict::Other {
            found,
            expected: known,
        },
    })
}

#[cfg(test)]
mod tests;
