// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Domain rules for connecting an existing repository: key role classification, fallback key
//! listing, destination field normalization and read-only/key-add invariants, connect strategy,
//! shared-repository manual maintenance, and password checks.

use crate::adopt::has_other_host;
use crate::destination::DestinationSetupMode;
use crate::destination::credentials::BackendCredentials;
use crate::keys::list::{KeyEntry, KeyId, KeyList};
use crate::keys::password::{PasswordProblem, check_password};
use crate::meta_snapshot::MetaDocument;
use crate::model::{
    ActiveRecoveryKit, Destination, DestinationId, DestinationKind, DestinationSecretRefs,
    MaintenanceEntrySchedule, MaintenanceSchedule,
};
use crate::snapshot::ResticSnapshot;
use kestic_i18n::codes::KeyRole;

/// Context for classifying each key of a repository into its [`KeyRole`].
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyRoleContext<'a> {
    pub daily_id: Option<&'a str>,
    pub recovery_id: Option<&'a str>,
    pub old_daily_id: Option<&'a str>,
    pub used_recovery: bool,
}

/// Decision of how to finish `ConnectDestination` after listing keys and snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectStrategy {
    AddDailyKey,
    CheckReadOnlyThenDaily,
}

/// Why an entered password is refused before running `ConnectDestination`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectPasswordError {
    Empty,
    ContainsNul,
}

/// Classifies `entry` as `Recovery`, `Daily`, or `Unknown`.
pub fn classify_key_role(entry: &KeyEntry, ctx: KeyRoleContext<'_>) -> KeyRole {
    if ctx.recovery_id == Some(entry.id.as_str()) {
        KeyRole::Recovery
    } else if ctx.daily_id == Some(entry.id.as_str())
        || ctx.old_daily_id == Some(entry.id.as_str())
        || (!ctx.used_recovery && entry.current)
    {
        KeyRole::Daily
    } else {
        KeyRole::Unknown
    }
}

/// Pairs every entry in `entries` with its classified [`KeyRole`].
pub fn classify_key_list<'a>(
    entries: &'a [KeyEntry],
    ctx: KeyRoleContext<'_>,
) -> Vec<(&'a KeyEntry, KeyRole)> {
    entries
        .iter()
        .map(|entry| (entry, classify_key_role(entry, ctx)))
        .collect()
}

/// Fallback key entries when the final `stored_keys()` check transiently fails right after adding
/// and proving `new_daily`: marks `new_daily` as `current` and clears `current` on `initial`.
pub fn recovery_fallback_entries(initial: &KeyList, new_daily: &KeyEntry) -> Vec<KeyEntry> {
    let mut entries = Vec::with_capacity(initial.entries().len() + 1);
    let mut current_daily = new_daily.clone();
    current_daily.current = true;
    entries.push(current_daily);
    for entry in initial.entries() {
        if entry.id == new_daily.id {
            continue;
        }
        let mut past = entry.clone();
        past.current = false;
        entries.push(past);
    }
    entries
}

/// Resets server-owned fields (`secrets`, `read_only`, `password_via_env`, recovery kit) on a
/// newly supplied destination before connecting or adding it.
pub fn normalize_new_destination_fields(dest: &mut Destination) {
    dest.secrets = DestinationSecretRefs::for_destination(&dest.id, &dest.kind);
    dest.read_only = false;
    dest.password_via_env = false;
    dest.maintenance = MaintenanceSchedule::default();
    dest.clear_recovery_kit();
}

/// Applies read-only connect invariants: marks `read_only = true`, records `password_via_env`,
/// sets prune & check schedules to `ManualOnly`, and clears any recovery kit fields.
pub fn apply_read_only_connect_invariants(dest: &mut Destination, password_via_env: bool) {
    dest.read_only = true;
    dest.password_via_env = password_via_env;
    dest.maintenance.prune = MaintenanceEntrySchedule::ManualOnly;
    dest.maintenance.check = MaintenanceEntrySchedule::ManualOnly;
    dest.clear_recovery_kit();
}

/// Updates recovery kit fields on `dest` after adding a daily key on connect: records the
/// entered recovery key when `used_recovery` is true, otherwise clears recovery kit fields.
pub fn apply_key_add_connect_invariants(
    dest: &mut Destination,
    used_recovery: bool,
    entered_entry: Option<&KeyEntry>,
) {
    if used_recovery && let Some(entry) = entered_entry {
        dest.set_active_recovery_kit(
            ActiveRecoveryKit {
                key_id: entry.id.clone(),
                created: Some(entry.created.clone()),
                owner: Some(entry.owner.clone()),
            },
            None,
        );
    } else {
        dest.clear_recovery_kit();
    }
}

/// Whether `current_key_id` is recorded as a recovery key in any metadata document of the
/// repository.
pub fn is_recovery_key_in_meta(meta_docs: &[MetaDocument], current_key_id: &str) -> bool {
    meta_docs
        .iter()
        .any(|d| d.keys.recovery_key_id.as_ref().map(KeyId::as_str) == Some(current_key_id))
}

/// Chooses the connect path: adding a new daily key when connecting with a recovery passphrase or
/// env password, otherwise checking whether the repository refuses writes before daily connect.
pub fn decide_connect_strategy(used_recovery: bool, used_env_password: bool) -> ConnectStrategy {
    if used_recovery || used_env_password {
        ConnectStrategy::AddDailyKey
    } else {
        ConnectStrategy::CheckReadOnlyThenDaily
    }
}

/// Validates `candidate` as a removable old daily key: must not equal `new_daily_key_id` or
/// `recovery_key_id`.
pub fn eligible_old_daily_candidate(
    candidate: Option<KeyEntry>,
    new_daily_key_id: &str,
    recovery_key_id: &str,
) -> Option<KeyEntry> {
    let old = candidate?;
    if old.id.as_str() == new_daily_key_id || old.id.as_str() == recovery_key_id {
        return None;
    }
    Some(old)
}

/// Checks an entered connect password (non-empty, no NUL byte).
pub fn validate_connect_password(password: &str) -> Result<(), ConnectPasswordError> {
    if password.is_empty() {
        Err(ConnectPasswordError::Empty)
    } else if password.contains('\0') {
        Err(ConnectPasswordError::ContainsNul)
    } else {
        Ok(())
    }
}

/// Why a new repository password entered for `AddDestination` is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewDestinationPasswordError {
    Empty,
    ContainsNul,
    InvalidPassword(PasswordProblem),
}

/// Why an old-daily-key offer cannot be redeemed against the current destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferValidationError {
    ReadOnlyDestination,
    NotFound,
    MismatchedOffer,
    DestinationChanged,
}

/// Validates a repository password entered when adding a destination: must not be empty, and
/// `InitNew` applies full key password rules whereas `ConnectExisting` rejects only NUL bytes.
pub fn validate_new_destination_password(
    setup_mode: DestinationSetupMode,
    repo_password: &str,
) -> Result<(), NewDestinationPasswordError> {
    if repo_password.is_empty() {
        return Err(NewDestinationPasswordError::Empty);
    }
    if setup_mode == DestinationSetupMode::InitNew {
        check_password(repo_password).map_err(NewDestinationPasswordError::InvalidPassword)
    } else if repo_password.contains('\0') {
        Err(NewDestinationPasswordError::ContainsNul)
    } else {
        Ok(())
    }
}

/// The first missing credential variable for backends requiring explicit login (`S3`,
/// `Generic`); REST passwords remain optional when the server accepts a user without one.
pub fn missing_login(creds: &BackendCredentials, kind: &DestinationKind) -> Option<String> {
    if matches!(
        kind,
        DestinationKind::S3 { .. } | DestinationKind::Generic { .. }
    ) {
        creds.first_missing(kind).map(|k| k.key_name().into_owned())
    } else {
        None
    }
}

/// Validates an old-daily-key offer against the destination and requested key ID.
pub fn validate_old_daily_key_offer(
    dest: &Destination,
    offer: Option<(&DestinationId, &DestinationKind, &str)>,
    requested_key_id: &str,
) -> Result<(), OfferValidationError> {
    if dest.read_only {
        return Err(OfferValidationError::ReadOnlyDestination);
    }
    let Some((offer_dest_id, offer_dest_kind, offer_old_daily_key_id)) = offer else {
        return Err(OfferValidationError::NotFound);
    };
    if offer_dest_id != &dest.id || offer_old_daily_key_id != requested_key_id {
        return Err(OfferValidationError::MismatchedOffer);
    }
    if offer_dest_kind != &dest.kind {
        return Err(OfferValidationError::DestinationChanged);
    }
    Ok(())
}

/// Sets prune and check of `dest` to `ManualOnly` when its repository holds snapshots of another
/// host (or when `snapshots` could not be listed, i.e. `None`). Returns `true` if shared.
pub fn manual_maintenance_when_shared(
    dest: &mut Destination,
    snapshots: Option<&[ResticSnapshot]>,
    this_hostname: &str,
) -> bool {
    let shared = snapshots.is_none_or(|snaps| has_other_host(snaps, this_hostname));
    if shared {
        dest.maintenance.prune = MaintenanceEntrySchedule::ManualOnly;
        dest.maintenance.check = MaintenanceEntrySchedule::ManualOnly;
    }
    shared
}

#[cfg(test)]
mod tests;
