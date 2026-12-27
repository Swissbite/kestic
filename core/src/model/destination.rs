// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination aggregate, recovery kit state, and maintenance schedule.

use super::destination_kind::{DestinationKind, normalize_rest_url_to_ascii, refuse_rest_login};
use super::ids::{DestinationId, ModelError};
use crate::destination::local::NotALocalPath;
use crate::destination::{generic, local, s3, sftp};
use crate::keys::list::{KeyId, KeyOwner};
use crate::removable::{is_legacy_removable_mount_path, validate_removable_metadata};
use crate::retention::RetentionPolicy;
use crate::schedule::{NthWeekday, TimeOfDay, Weekday};
use crate::secrets::SecretKind;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::ops::Not;
use std::path::{Path, PathBuf};

/// Per-event notification toggles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    pub on_error: bool,
    pub on_warning: bool,
    pub on_overdue: bool,
    pub on_maintenance_failed: bool,
    pub on_restic_update: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            on_error: true,
            on_warning: true,
            on_overdue: true,
            on_maintenance_failed: true,
            on_restic_update: true,
        }
    }
}

/// Secret Service reference keys for a [`Destination`] (never plaintext values).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationSecretRefs {
    /// Reference key for the repository password in [`crate::secrets::SecretStore`].
    pub repo_password_ref: String,
    /// Optional reference key for REST server password in [`crate::secrets::SecretStore`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest_password_ref: Option<String>,
    /// Reference key for the S3 access key ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) s3_access_key_ref: Option<String>,
    /// Reference key for the S3 secret access key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) s3_secret_key_ref: Option<String>,
    /// Reference keys of the secret variables of a generic destination, by variable name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) env_refs: std::collections::BTreeMap<String, String>,
}

impl DestinationSecretRefs {
    /// Derives canonical Secret Service reference keys for a destination of `kind`.
    pub fn for_destination(id: &DestinationId, kind: &DestinationKind) -> Self {
        let slot_ref = |wanted: &SecretKind| {
            kind.backend_secret_slots()
                .iter()
                .any(|s| &s.kind == wanted)
                .then(|| format!("kestic:dest:{id}:{wanted}"))
        };
        Self {
            repo_password_ref: format!("kestic:dest:{id}:repo"),
            rest_password_ref: slot_ref(&SecretKind::Rest),
            s3_access_key_ref: slot_ref(&SecretKind::S3AccessKey),
            s3_secret_key_ref: slot_ref(&SecretKind::S3SecretKey),
            env_refs: match kind {
                DestinationKind::Generic { env, .. } => env
                    .iter()
                    .filter(|v| v.secret)
                    .map(|v| {
                        let kind = generic::secret_kind(&v.name);
                        (v.name.clone(), format!("kestic:dest:{id}:{kind}"))
                    })
                    .collect(),
                _ => std::collections::BTreeMap::new(),
            },
        }
    }
}

/// Calendar schedule for `prune` / `check` destination maintenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MaintenanceEntrySchedule {
    ManualOnly,
    Daily {
        #[serde(flatten)]
        time: TimeOfDay,
    },
    Weekly {
        weekday: Weekday,
        #[serde(flatten)]
        time: TimeOfDay,
    },
    Monthly {
        nth: NthWeekday,
        weekday: Weekday,
        #[serde(flatten)]
        time: TimeOfDay,
    },
}

impl MaintenanceEntrySchedule {
    fn default_prune() -> Self {
        Self::Weekly {
            weekday: Weekday::Sunday,
            time: TimeOfDay::NOON,
        }
    }

    fn default_check() -> Self {
        Self::Monthly {
            nth: NthWeekday::First,
            weekday: Weekday::Sunday,
            time: TimeOfDay::NOON,
        }
    }

    fn validate(&self) -> Result<(), ModelError> {
        Ok(())
    }
}

/// Maintenance schedule on a [`Destination`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSchedule {
    pub prune: MaintenanceEntrySchedule,
    pub check: MaintenanceEntrySchedule,
}

/// Opt-in retention configuration for untagged (non-Kestic) snapshots on a [`Destination`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UntaggedRetentionConfig {
    pub enabled: bool,
    /// Optional custom tag filter (must not start with `kestic:` or `kestic-meta:`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_filter: Option<String>,
    pub policy: RetentionPolicy,
}

impl UntaggedRetentionConfig {
    /// Returns `true` when this config equals the default disabled state.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Validates the optional custom tag filter and retention policy.
    pub fn validate(&self) -> Result<(), ModelError> {
        if let Some(tag) = &self.tag_filter {
            let trimmed = tag.trim();
            if trimmed.is_empty()
                || tag.contains('\0')
                || tag.contains('\n')
                || tag.contains('\r')
                || trimmed.contains(',')
                || trimmed.starts_with(crate::snapshot::BACKUP_TAG_PREFIX)
                || trimmed.starts_with(crate::snapshot::META_TAG_PREFIX)
            {
                return Err(ModelError::InvalidDestination(
                    "untagged retention custom tag must be non-empty and must not use kestic: or kestic-meta: prefixes"
                        .to_string(),
                ));
            }
        }
        self.policy.validate()?;
        Ok(())
    }
}

impl Default for MaintenanceSchedule {
    fn default() -> Self {
        Self {
            prune: MaintenanceEntrySchedule::default_prune(),
            check: MaintenanceEntrySchedule::default_check(),
        }
    }
}

impl MaintenanceSchedule {
    pub fn validate(&self) -> Result<(), ModelError> {
        self.prune.validate()?;
        self.check.validate()?;
        Ok(())
    }
}

/// The location part of a generic repository URL for comparing: without trailing slashes,
/// except one right after a colon, where `remote:/` (the root) and `remote:` (the remote's own
/// folder) are different folders.
pub(super) fn generic_location(url: &str) -> String {
    let url = url.trim();
    let trimmed = url.trim_end_matches('/');
    if trimmed.ends_with(':') && trimmed.len() < url.len() {
        format!("{trimmed}/")
    } else {
        trimmed.to_string()
    }
}

/// Recorded active recovery kit metadata (the key created or connected as the destination's kit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveRecoveryKit {
    pub key_id: KeyId,
    /// `created` of the recovery key as `key list` printed it when the kit was made.
    pub created: Option<String>,
    /// Structured `{ user, host }` owner of the recovery key, for the role check before a later removal.
    pub owner: Option<KeyOwner>,
}

/// Cohesive recovery-kit state recorded on a [`Destination`].
///
/// Always carries at least an `active` kit or a `pending_removal` key (an empty state is
/// represented as `Destination::recovery_kit == None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryKitState {
    pub active: Option<ActiveRecoveryKit>,
    pub pending_removal: Option<PendingKeyRemoval>,
}

impl RecoveryKitState {
    /// Builds a state containing only an active recovery kit.
    pub fn active(key_id: KeyId, created: Option<String>, owner: Option<KeyOwner>) -> Self {
        Self {
            active: Some(ActiveRecoveryKit {
                key_id,
                created,
                owner,
            }),
            pending_removal: None,
        }
    }

    /// Builds a state containing only a key pending removal (e.g. an aborted first kit flow).
    pub fn pending_only(pending: PendingKeyRemoval) -> Self {
        Self {
            active: None,
            pending_removal: Some(pending),
        }
    }

    /// Validates recovery kit invariants: non-empty state, non-blank metadata, and distinct
    /// active vs. pending-removal key IDs.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.active.is_none() && self.pending_removal.is_none() {
            return Err(ModelError::InvalidDestination(
                "recovery_kit must have an active kit or a pending removal".to_string(),
            ));
        }
        if let Some(active) = &self.active
            && active
                .created
                .as_deref()
                .is_some_and(|s| s.trim().is_empty())
        {
            return Err(ModelError::InvalidDestination(
                "recovery kit created timestamp must not be empty".to_string(),
            ));
        }
        if let Some(pending) = &self.pending_removal
            && pending.created.trim().is_empty()
        {
            return Err(ModelError::InvalidDestination(
                "pending recovery key removal created must not be empty".to_string(),
            ));
        }
        if let (Some(active), Some(pending)) = (&self.active, &self.pending_removal)
            && active.key_id == pending.key_id
        {
            return Err(ModelError::InvalidDestination(
                "recovery kit active key_id must not equal pending_removal key_id".to_string(),
            ));
        }
        Ok(())
    }
}

/// Validation strictness for destination fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DestinationValidationMode {
    /// Load-time / persisted rules: keeps legacy saved configs readable.
    Persisted,
    /// Strict entry rules for newly entered, added, or edited destinations.
    Input,
}

fn validate_destination_fields(
    name: &str,
    kind: &DestinationKind,
    mode: DestinationValidationMode,
) -> Result<(), ModelError> {
    if name.trim().is_empty() {
        return Err(ModelError::InvalidDestination(
            "destination name must not be empty".to_string(),
        ));
    }
    match kind {
        DestinationKind::Local { path } => {
            if path.as_os_str().is_empty() {
                return Err(ModelError::InvalidDestination(
                    "local destination path must not be empty".to_string(),
                ));
            }
            // restic gets the path as text: another path would be written to.
            let Some(text) = path.to_str().filter(|t| !t.contains('\0')) else {
                return Err(ModelError::InvalidDestination(format!(
                    "local destination path must be valid UTF-8 without NUL characters: ‘{}’",
                    path.display()
                )));
            };
            if local::kio_address_scheme(text).is_some() {
                return Err(NotALocalPath(local::address_for_display(text)).into());
            }
            if !path.is_absolute() {
                return Err(ModelError::InvalidDestination(format!(
                    "local destination path must be absolute: ‘{}’",
                    path.display()
                )));
            }
        }
        DestinationKind::Rest { url, .. } => {
            normalize_rest_url_to_ascii(url)?;
            if mode == DestinationValidationMode::Input {
                refuse_rest_login(url)?;
            }
        }
        DestinationKind::Sftp {
            host,
            port,
            user,
            path,
        } => {
            sftp::validate(host, *port, user, path)?;
            if mode == DestinationValidationMode::Input {
                sftp::refuse_parent_segments(path)?;
            }
        }
        DestinationKind::S3 {
            endpoint,
            bucket,
            path,
            region,
        } => {
            s3::validate(endpoint, bucket, path.as_deref())?;
            s3::validate_region(region.as_deref())?;
        }
        DestinationKind::Generic { url, env } => {
            generic::validate_url(url)?;
            match mode {
                DestinationValidationMode::Persisted => generic::validate_saved_env(env)?,
                DestinationValidationMode::Input => generic::validate_env(env)?,
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_destination_input_fields(
    name: &str,
    kind: &DestinationKind,
) -> Result<(), ModelError> {
    validate_destination_fields(name, kind, DestinationValidationMode::Input)
}

/// Configured backup repository (glossary: `Destination`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub id: DestinationId,
    pub name: String,
    pub kind: DestinationKind,
    pub secrets: DestinationSecretRefs,
    /// Cohesive recovery-kit state (active kit and/or key pending removal).
    pub recovery_kit: Option<RecoveryKitState>,
    /// An old everyday key that still has to be removed after the repository password was changed.
    pub daily_key_pending_removal: Option<PendingKeyRemoval>,
    /// Server-owned flag set when connecting to a read-only or append-only repository.
    pub read_only: bool,
    /// Server-owned flag set when a read-only destination's password has edge whitespace and must
    /// reach restic via `RESTIC_PASSWORD`.
    pub password_via_env: bool,
    pub maintenance: MaintenanceSchedule,
    /// Opt-in automatic retention for snapshots without any `kestic:` / `kestic-meta:` tag.
    pub untagged_retention: UntaggedRetentionConfig,
    /// Daemon-managed flag set when a local destination lives on removable/USB media.
    pub is_removable: bool,
    /// Daemon-managed filesystem UUID for removable drive tracking and shifted mountpoints.
    pub fs_uuid: Option<String>,
    /// Daemon-managed drive label captured from UDisks2.
    pub drive_label: Option<String>,
    /// Daemon-managed subpath of `DestinationKind::Local.path` relative to the drive mountpoint.
    pub mount_relative_path: Option<PathBuf>,
}

/// Flat TOML / D-Bus JSON representation of [`Destination`] for deserialization, preserving
/// existing `config.toml` keys and wire compatibility.
#[derive(Deserialize)]
struct DestinationWire {
    id: DestinationId,
    name: String,
    kind: DestinationKind,
    secrets: DestinationSecretRefs,
    #[serde(default)]
    recovery_kit_key_id: Option<KeyId>,
    #[serde(default)]
    recovery_kit_created: Option<String>,
    #[serde(default)]
    recovery_kit_user_host: Option<KeyOwner>,
    #[serde(default)]
    recovery_kit_pending_removal: Option<PendingKeyRemoval>,
    #[serde(default)]
    daily_key_pending_removal: Option<PendingKeyRemoval>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    password_via_env: bool,
    #[serde(default)]
    maintenance: MaintenanceSchedule,
    #[serde(default)]
    untagged_retention: UntaggedRetentionConfig,
    #[serde(default)]
    is_removable: bool,
    #[serde(default)]
    fs_uuid: Option<String>,
    #[serde(default)]
    drive_label: Option<String>,
    #[serde(default)]
    mount_relative_path: Option<PathBuf>,
}

/// Borrowed flat TOML / D-Bus JSON view of [`Destination`] for zero-allocation serialization.
#[derive(Serialize)]
struct DestinationWireRef<'a> {
    id: &'a DestinationId,
    name: &'a str,
    kind: &'a DestinationKind,
    secrets: &'a DestinationSecretRefs,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_key_id: Option<&'a KeyId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_created: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_user_host: Option<&'a KeyOwner>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_pending_removal: Option<&'a PendingKeyRemoval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    daily_key_pending_removal: Option<&'a PendingKeyRemoval>,
    #[serde(skip_serializing_if = "Not::not")]
    read_only: bool,
    #[serde(skip_serializing_if = "Not::not")]
    password_via_env: bool,
    maintenance: &'a MaintenanceSchedule,
    #[serde(skip_serializing_if = "UntaggedRetentionConfig::is_default")]
    untagged_retention: &'a UntaggedRetentionConfig,
    #[serde(skip_serializing_if = "Not::not")]
    is_removable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    fs_uuid: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    drive_label: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mount_relative_path: Option<&'a Path>,
}

impl Serialize for Destination {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let active = self.recovery_kit.as_ref().and_then(|s| s.active.as_ref());
        let pending = self
            .recovery_kit
            .as_ref()
            .and_then(|s| s.pending_removal.as_ref());
        let wire = DestinationWireRef {
            id: &self.id,
            name: &self.name,
            kind: &self.kind,
            secrets: &self.secrets,
            recovery_kit_key_id: active.map(|a| &a.key_id),
            recovery_kit_created: active.and_then(|a| a.created.as_deref()),
            recovery_kit_user_host: active.and_then(|a| a.owner.as_ref()),
            recovery_kit_pending_removal: pending,
            daily_key_pending_removal: self.daily_key_pending_removal.as_ref(),
            read_only: self.read_only,
            password_via_env: self.password_via_env,
            maintenance: &self.maintenance,
            untagged_retention: &self.untagged_retention,
            is_removable: self.is_removable,
            fs_uuid: self.fs_uuid.as_deref(),
            drive_label: self.drive_label.as_deref(),
            mount_relative_path: self.mount_relative_path.as_deref(),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Destination {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = DestinationWire::deserialize(deserializer)?;
        let active = match wire.recovery_kit_key_id {
            Some(key_id) => Some(ActiveRecoveryKit {
                key_id,
                created: wire.recovery_kit_created,
                owner: wire.recovery_kit_user_host,
            }),
            None => {
                if wire.recovery_kit_created.is_some() || wire.recovery_kit_user_host.is_some() {
                    return Err(serde::de::Error::custom(
                        "recovery_kit_created and recovery_kit_user_host require recovery_kit_key_id",
                    ));
                }
                None
            }
        };
        let recovery_kit = if active.is_some() || wire.recovery_kit_pending_removal.is_some() {
            let state = RecoveryKitState {
                active,
                pending_removal: wire.recovery_kit_pending_removal,
            };
            state.validate().map_err(serde::de::Error::custom)?;
            Some(state)
        } else {
            None
        };
        if let Some(daily) = &wire.daily_key_pending_removal {
            daily
                .validate("pending daily key removal")
                .map_err(serde::de::Error::custom)?;
            if let Some(active) = recovery_kit.as_ref().and_then(|s| s.active.as_ref())
                && active.key_id == daily.key_id
            {
                return Err(serde::de::Error::custom(
                    "recovery kit active key_id must not equal daily_key_pending_removal key_id",
                ));
            }
        }
        Ok(Self {
            id: wire.id,
            name: wire.name,
            kind: wire.kind,
            secrets: wire.secrets,
            recovery_kit,
            daily_key_pending_removal: wire.daily_key_pending_removal,
            read_only: wire.read_only,
            password_via_env: wire.password_via_env,
            maintenance: wire.maintenance,
            untagged_retention: wire.untagged_retention,
            is_removable: wire.is_removable,
            fs_uuid: wire.fs_uuid,
            drive_label: wire.drive_label,
            mount_relative_path: wire.mount_relative_path,
        })
    }
}

/// A key that is due for removal, with the data its role is checked against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingKeyRemoval {
    pub key_id: KeyId,
    #[serde(rename = "user_host")]
    pub owner: KeyOwner,
    pub created: String,
}

impl PendingKeyRemoval {
    /// Validates that creation timestamp is non-blank (`key_id` and `owner` are validated types).
    pub fn validate(&self, label: &str) -> Result<(), ModelError> {
        if self.created.trim().is_empty() {
            return Err(ModelError::InvalidDestination(format!(
                "{label} created must not be empty"
            )));
        }
        Ok(())
    }
}

/// The recorded recovery key ID that counts as a kit: an empty or blank entry is no kit.
pub(crate) fn recorded_kit_key(recovery_kit_key_id: Option<&str>) -> Option<&str> {
    recovery_kit_key_id.filter(|id| !id.trim().is_empty())
}

impl Destination {
    /// The recorded active recovery kit entry, if any.
    pub fn active_recovery_kit(&self) -> Option<&ActiveRecoveryKit> {
        self.recovery_kit
            .as_ref()
            .and_then(|state| state.active.as_ref())
    }

    /// The ID of the recovery key whose kit was recorded, if the destination has a kit.
    pub fn recovery_kit_key(&self) -> Option<&str> {
        self.active_recovery_kit()
            .map(|active| active.key_id.as_str())
    }

    /// The recovery key still pending removal, if any.
    pub fn pending_kit_removal(&self) -> Option<&PendingKeyRemoval> {
        self.recovery_kit
            .as_ref()
            .and_then(|state| state.pending_removal.as_ref())
    }

    /// Whether a recovery kit is recorded for this destination.
    pub fn has_recovery_kit(&self) -> bool {
        self.recovery_kit_key().is_some()
    }

    /// Records `active` as the active recovery kit, optionally updating `pending_removal`
    /// (preserves any existing `pending_removal` when `pending` is `None`).
    pub fn set_active_recovery_kit(
        &mut self,
        active: ActiveRecoveryKit,
        pending: Option<PendingKeyRemoval>,
    ) {
        let existing_pending = self
            .recovery_kit
            .take()
            .and_then(|state| state.pending_removal);
        self.recovery_kit = Some(RecoveryKitState {
            active: Some(active),
            pending_removal: pending.or(existing_pending),
        });
    }

    /// Records `pending` as a key due for removal, preserving any active recovery kit.
    pub fn set_pending_kit_removal(&mut self, pending: PendingKeyRemoval) {
        let active = self.recovery_kit.take().and_then(|state| state.active);
        self.recovery_kit = Some(RecoveryKitState {
            active,
            pending_removal: Some(pending),
        });
    }

    /// Clears `pending_removal`, collapsing `recovery_kit` to `None` when no active kit remains.
    pub fn clear_pending_kit_removal(&mut self) {
        if let Some(state) = &mut self.recovery_kit {
            state.pending_removal = None;
            if state.active.is_none() {
                self.recovery_kit = None;
            }
        }
    }

    /// Forgets the recovery kit and everything recorded with it.
    pub fn clear_recovery_kit(&mut self) {
        self.recovery_kit = None;
        self.daily_key_pending_removal = None;
    }

    /// Takes the recovery kit and everything recorded with it from `other`.
    pub fn take_recovery_kit_from(&mut self, other: &Destination) {
        self.recovery_kit = other.recovery_kit.clone();
        self.daily_key_pending_removal = other.daily_key_pending_removal.clone();
    }

    /// Whether this destination is removable (persisted metadata or tightened legacy `/media` /
    /// `/run/media/<user>` path fallback).
    pub fn is_removable_or_legacy_media(&self) -> bool {
        self.is_removable
            || matches!(&self.kind, DestinationKind::Local { path } if is_legacy_removable_mount_path(path))
    }

    /// Clears all daemon-managed removable drive metadata.
    pub fn clear_removable_metadata(&mut self) {
        self.is_removable = false;
        self.fs_uuid = None;
        self.drive_label = None;
        self.mount_relative_path = None;
    }

    /// Copies daemon-managed removable drive metadata from `other`.
    pub fn take_removable_metadata_from(&mut self, other: &Destination) {
        self.is_removable = other.is_removable;
        self.fs_uuid = other.fs_uuid.clone();
        self.drive_label = other.drive_label.clone();
        self.mount_relative_path = other.mount_relative_path.clone();
    }
}

impl Destination {
    /// Creates a new validated [`Destination`] with a freshly generated [`DestinationId`].
    pub fn new(name: impl Into<String>, kind: DestinationKind) -> Result<Self, ModelError> {
        let id = DestinationId::generate()?;
        Self::with_id(id, name, kind)
    }

    /// Creates a validated [`Destination`] with a pre-assigned [`DestinationId`].
    pub fn with_id(
        id: DestinationId,
        name: impl Into<String>,
        kind: DestinationKind,
    ) -> Result<Self, ModelError> {
        let name = name.into();
        let dest = Self {
            secrets: DestinationSecretRefs::for_destination(&id, &kind),
            id,
            name,
            kind,
            recovery_kit: None,
            daily_key_pending_removal: None,
            read_only: false,
            password_via_env: false,
            maintenance: MaintenanceSchedule::default(),
            untagged_retention: UntaggedRetentionConfig::default(),
            is_removable: false,
            fs_uuid: None,
            drive_label: None,
            mount_relative_path: None,
        };
        dest.validate()?;
        Ok(dest)
    }

    fn validate_with_mode(&self, mode: DestinationValidationMode) -> Result<(), ModelError> {
        validate_destination_fields(&self.name, &self.kind, mode)?;
        if self.secrets.repo_password_ref.trim().is_empty() {
            return Err(ModelError::InvalidDestination(
                "repo_password_ref must not be empty".to_string(),
            ));
        }
        if let Some(kit) = &self.recovery_kit {
            kit.validate()?;
        }
        if let Some(daily) = &self.daily_key_pending_removal {
            daily.validate("pending daily key removal")?;
            if let Some(kit_id) = self.recovery_kit_key()
                && kit_id == daily.key_id.as_str()
            {
                return Err(ModelError::InvalidDestination(
                    "recovery kit active key_id must not equal daily_key_pending_removal key_id"
                        .to_string(),
                ));
            }
        }
        self.maintenance.validate()?;
        if !self.untagged_retention.is_default() {
            self.untagged_retention.validate()?;
        }
        validate_removable_metadata(
            &self.kind,
            self.is_removable,
            self.fs_uuid.as_deref(),
            self.drive_label.as_deref(),
            self.mount_relative_path.as_deref(),
        )?;
        Ok(())
    }

    /// Validates persisted invariants on this destination (load-time rules, secrets reference,
    /// cohesive `RecoveryKitState`, and maintenance schedule).
    pub fn validate(&self) -> Result<(), ModelError> {
        self.validate_with_mode(DestinationValidationMode::Persisted)
    }

    /// Validates persisted invariants plus the strict entry rules for a destination that is
    /// entered, added, or changed (no login in REST URL, no `..` in SFTP path, no reserved
    /// variable names in Generic env).
    pub fn validate_input(&self) -> Result<(), ModelError> {
        self.validate_with_mode(DestinationValidationMode::Input)
    }
}
