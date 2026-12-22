// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Client-supplied destination input DTO separated from daemon-owned fields.

use crate::destination::update::apply_destination_edit;
use crate::model::{
    Destination, DestinationId, DestinationKind, DestinationSecretRefs, MaintenanceSchedule,
    ModelError, UntaggedRetentionConfig, validate_destination_input_fields,
};
use serde::{Deserialize, Serialize};

/// Client-supplied destination fields accepted by D-Bus write/test methods (`AddDestination`,
/// `ConnectDestination`, `UpdateDestination`, `TestDestinationConnection`).
///
/// Deliberately omits all daemon-owned fields (`secrets`, `recovery_kit`,
/// `daily_key_pending_removal`, `read_only`, `password_via_env`, `maintenance`) so client JSON
/// can never forge or overwrite server state. Deserializing a full [`Destination`] JSON ignores
/// those extra fields for wire compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<DestinationId>,
    pub name: String,
    pub kind: DestinationKind,
}

impl DestinationInput {
    pub fn new(name: impl Into<String>, kind: DestinationKind) -> Self {
        Self {
            id: None,
            name: name.into(),
            kind,
        }
    }

    pub fn with_id(id: DestinationId, name: impl Into<String>, kind: DestinationKind) -> Self {
        Self {
            id: Some(id),
            name: name.into(),
            kind,
        }
    }

    /// Validates this client input using the strict entry rules.
    pub fn validate(&self) -> Result<(), ModelError> {
        validate_destination_input_fields(&self.name, &self.kind)
    }

    /// Converts validated client input into a fresh [`Destination`] with canonical `secrets` and
    /// clean daemon-owned defaults (generates a fresh [`DestinationId`] when `self.id` is `None`).
    pub fn into_new_destination(mut self) -> Result<Destination, ModelError> {
        let id = match self.id.take() {
            Some(id) => id,
            None => DestinationId::generate()?,
        };
        self.into_destination_with_id(id)
    }

    /// Converts validated client input into a [`Destination`] with explicit `id` and clean
    /// daemon-owned defaults.
    pub fn into_destination_with_id(self, id: DestinationId) -> Result<Destination, ModelError> {
        self.validate()?;
        let secrets = DestinationSecretRefs::for_destination(&id, &self.kind);
        let dest = Destination {
            id,
            name: self.name,
            kind: self.kind,
            secrets,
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
        dest.validate_input()?;
        Ok(dest)
    }

    /// Applies validated client edits onto `current`, deriving canonical `secrets`, preserving
    /// `maintenance`, and preserving or clearing `recovery_kit`/`read_only`/`password_via_env`
    /// depending on `new_repository`.
    pub fn apply_to_existing(
        &self,
        current: &Destination,
        new_repository: bool,
    ) -> Result<Destination, ModelError> {
        self.validate()?;
        let mut updated = Destination {
            id: current.id.clone(),
            name: self.name.clone(),
            kind: self.kind.clone(),
            secrets: DestinationSecretRefs::for_destination(&current.id, &self.kind),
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
        apply_destination_edit(current, &mut updated, new_repository);
        updated.validate_input()?;
        Ok(updated)
    }
}

impl From<&Destination> for DestinationInput {
    fn from(dest: &Destination) -> Self {
        Self {
            id: Some(dest.id.clone()),
            name: dest.name.clone(),
            kind: dest.kind.clone(),
        }
    }
}

impl From<Destination> for DestinationInput {
    fn from(dest: Destination) -> Self {
        Self {
            id: Some(dest.id),
            name: dest.name,
            kind: dest.kind,
        }
    }
}
