// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Client-supplied backup input DTO separated from daemon-owned fields (`adopted_from`).

use crate::model::{
    Backup, BackupId, DestinationId, ExcludeRules, ModelError, RetentionPolicy, RunConditions,
    Schedule, Source,
};
use serde::{Deserialize, Serialize};

/// Client-supplied backup fields accepted by D-Bus write methods (`AddBackup`, `UpdateBackup`).
///
/// Deliberately omits daemon-owned `adopted_from` so client JSON can never inject or clear
/// adoption provenance. Full [`Backup`] JSON deserializes cleanly for wire compatibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<BackupId>,
    pub name: String,
    pub source: Source,
    pub destination_id: DestinationId,
    #[serde(default)]
    pub excludes: ExcludeRules,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default)]
    pub run_conditions: RunConditions,
    #[serde(default)]
    pub retention: RetentionPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overdue_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unplugged_reminder_days: Option<u32>,
}

impl BackupInput {
    /// Builds a new [`Backup`] (`adopted_from = None`) without validating yet (for handlers that
    /// normalize excludes and re-detect drives before calling `Backup::validate`).
    pub fn into_new_backup_unvalidated(self) -> Result<Backup, ModelError> {
        let id = match self.id {
            Some(id) => id,
            None => BackupId::generate()?,
        };
        Ok(Backup {
            id,
            name: self.name,
            source: self.source,
            destination_id: self.destination_id,
            excludes: self.excludes,
            schedule: self.schedule,
            run_conditions: self.run_conditions,
            retention: self.retention,
            overdue_threshold: self.overdue_threshold,
            unplugged_reminder_days: self.unplugged_reminder_days,
            adopted_from: None,
        })
    }

    /// Builds and validates a new [`Backup`] (`adopted_from = None`).
    pub fn into_new_backup(self) -> Result<Backup, ModelError> {
        let backup = self.into_new_backup_unvalidated()?;
        backup.validate()?;
        Ok(backup)
    }

    /// Applies client edits onto `existing`, keeping `existing.id` and daemon-owned
    /// `existing.adopted_from` intact, without validating yet (for handlers that normalize
    /// excludes and re-detect drives before calling `Backup::validate`).
    pub fn apply_to_existing_unvalidated(self, existing: &Backup) -> Backup {
        Backup {
            id: existing.id.clone(),
            name: self.name,
            source: self.source,
            destination_id: self.destination_id,
            excludes: self.excludes,
            schedule: self.schedule,
            run_conditions: self.run_conditions,
            retention: self.retention,
            overdue_threshold: self.overdue_threshold,
            unplugged_reminder_days: self.unplugged_reminder_days,
            adopted_from: existing.adopted_from.clone(),
        }
    }

    /// Applies client edits onto `existing`, preserving `existing.id` and `existing.adopted_from`,
    /// and validates the result.
    pub fn apply_to_existing(self, existing: &Backup) -> Result<Backup, ModelError> {
        let updated = self.apply_to_existing_unvalidated(existing);
        updated.validate()?;
        Ok(updated)
    }
}

impl From<&Backup> for BackupInput {
    fn from(backup: &Backup) -> Self {
        Self {
            id: Some(backup.id.clone()),
            name: backup.name.clone(),
            source: backup.source.clone(),
            destination_id: backup.destination_id.clone(),
            excludes: backup.excludes.clone(),
            schedule: backup.schedule.clone(),
            run_conditions: backup.run_conditions.clone(),
            retention: backup.retention.clone(),
            overdue_threshold: backup.overdue_threshold,
            unplugged_reminder_days: backup.unplugged_reminder_days,
        }
    }
}

impl From<Backup> for BackupInput {
    fn from(backup: Backup) -> Self {
        Self {
            id: Some(backup.id),
            name: backup.name,
            source: backup.source,
            destination_id: backup.destination_id,
            excludes: backup.excludes,
            schedule: backup.schedule,
            run_conditions: backup.run_conditions,
            retention: backup.retention,
            overdue_threshold: backup.overdue_threshold,
            unplugged_reminder_days: backup.unplugged_reminder_days,
        }
    }
}
