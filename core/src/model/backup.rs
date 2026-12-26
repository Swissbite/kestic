// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup aggregate and nested-source conflict detection.

use super::ids::{BackupId, DestinationId, ModelError};
use crate::backup::source::Source;
use crate::excludes::ExcludeRules;
use crate::mount::normalize_lexical_path;
use crate::removable::UNPLUGGED_REMINDER_DAYS_RANGE;
use crate::retention::RetentionPolicy;
use crate::schedule::{RunConditions, Schedule};
use crate::snapshot::{BACKUP_TAG_PREFIX, META_TAG_PREFIX};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Backup definition: Source -> Destination pair (glossary: `Backup`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    pub id: BackupId,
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
    /// Optional per-backup override for missed-slot overdue threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overdue_threshold: Option<u32>,
    /// Optional per-backup threshold (days) before reminding about a disconnected removable drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unplugged_reminder_days: Option<u32>,
    /// The backup of another computer this one was taken over from; its ID stays listed as
    /// adoptable elsewhere, but not on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_from: Option<BackupId>,
}

fn validate_source_path(path: &Path) -> Result<(), ModelError> {
    if path.as_os_str().is_empty() {
        return Err(ModelError::InvalidBackup(
            "backup source path must not be empty".to_string(),
        ));
    }
    let Some(utf8) = path.to_str() else {
        return Err(ModelError::InvalidBackup(
            "backup source path must be valid UTF-8".to_string(),
        ));
    };
    if utf8.contains('\0') {
        return Err(ModelError::InvalidBackup(
            "backup source path must not contain NUL".to_string(),
        ));
    }
    if !path.is_absolute() {
        return Err(ModelError::InvalidBackup(format!(
            "backup source path must be absolute: '{}'",
            path.display()
        )));
    }
    Ok(())
}

impl Backup {
    /// Creates a new validated [`Backup`] with a fresh random [`BackupId`].
    pub fn new(
        name: impl Into<String>,
        source: Source,
        destination_id: DestinationId,
    ) -> Result<Self, ModelError> {
        let id = BackupId::generate()?;
        Self::with_id(id, name, source, destination_id)
    }

    /// Creates a validated [`Backup`] with a pre-assigned [`BackupId`].
    pub fn with_id(
        id: BackupId,
        name: impl Into<String>,
        source: Source,
        destination_id: DestinationId,
    ) -> Result<Self, ModelError> {
        let backup = Self {
            id,
            name: name.into(),
            source,
            destination_id,
            excludes: ExcludeRules::default(),
            schedule: Schedule::default(),
            run_conditions: RunConditions::default(),
            retention: RetentionPolicy::default(),
            overdue_threshold: None,
            unplugged_reminder_days: None,
            adopted_from: None,
        };
        backup.validate()?;
        Ok(backup)
    }

    /// Effective overdue threshold in missed slots (`>= 1`), falling back to `global_default`.
    pub(crate) fn effective_overdue_threshold(&self, global_default: u32) -> u32 {
        self.overdue_threshold.unwrap_or(global_default).max(1)
    }

    /// Renames the backup while keeping its [`BackupId`] immutable.
    pub fn rename(&mut self, name: impl Into<String>) -> Result<(), ModelError> {
        let next = name.into();
        if next.trim().is_empty() {
            return Err(ModelError::InvalidBackup(
                "backup name must not be empty".to_string(),
            ));
        }
        self.name = next;
        Ok(())
    }

    /// Updates the backup source while keeping its [`BackupId`] immutable.
    pub fn set_source(&mut self, source: Source) -> Result<(), ModelError> {
        validate_source_path(&source.path)?;
        self.source = source;
        Ok(())
    }

    /// Assigns this backup to another [`DestinationId`], keeping `self.id` stable.
    pub(crate) fn reassign_destination(&mut self, destination_id: DestinationId) {
        self.destination_id = destination_id;
    }

    /// Returns the restic snapshot tag identifying this backup (`kestic:<backup-id>`).
    pub fn tag(&self) -> String {
        format!("{BACKUP_TAG_PREFIX}{}", self.id)
    }

    /// Returns the restic metadata snapshot tag (`kestic-meta:<backup-id>`).
    pub fn meta_tag(&self) -> String {
        format!("{META_TAG_PREFIX}{}", self.id)
    }

    /// Validates invariants on this backup definition.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.name.trim().is_empty() {
            return Err(ModelError::InvalidBackup(
                "backup name must not be empty".to_string(),
            ));
        }
        validate_source_path(&self.source.path)?;
        if matches!(self.overdue_threshold, Some(0)) {
            return Err(ModelError::InvalidBackup(
                "overdue_threshold must be at least 1".to_string(),
            ));
        }
        if let Some(days) = self.unplugged_reminder_days
            && !UNPLUGGED_REMINDER_DAYS_RANGE.contains(&days)
        {
            return Err(ModelError::InvalidBackup(format!(
                "unplugged_reminder_days must be between {} and {}, got {days}",
                UNPLUGGED_REMINDER_DAYS_RANGE.start(),
                UNPLUGGED_REMINDER_DAYS_RANGE.end()
            )));
        }
        self.schedule.validate()?;
        self.excludes.validate()?;
        self.retention.validate()?;
        Ok(())
    }
}

/// Relationship between two nested source paths on the same destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NestedRelationship {
    /// Candidate source is a subdirectory of `other_backup` (`candidate` inside `other`).
    ContainedIn,
    /// Candidate source encloses `other_backup` (`other` inside `candidate`).
    Contains,
    /// Identical normalized source path.
    SamePath,
}

/// Warning entry for nested sources on the same destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedSourceConflict {
    pub other_backup_id: BackupId,
    pub other_backup_name: String,
    pub other_source_path: PathBuf,
    pub relationship: NestedRelationship,
}

fn classify_component_nesting(a: &Path, b: &Path) -> Option<NestedRelationship> {
    let na = normalize_lexical_path(a);
    let nb = normalize_lexical_path(b);
    let ca: Vec<_> = na.components().collect();
    let cb: Vec<_> = nb.components().collect();
    if ca.is_empty() || cb.is_empty() {
        return None;
    }
    if ca == cb {
        Some(NestedRelationship::SamePath)
    } else if ca.starts_with(&cb) {
        Some(NestedRelationship::ContainedIn)
    } else if cb.starts_with(&ca) {
        Some(NestedRelationship::Contains)
    } else {
        None
    }
}

/// Checks whether `candidate_path` on `candidate_dest` nests with any existing backup
/// (excluding `candidate_id` if editing an existing backup).
pub fn check_nested_sources_for_candidate(
    candidate_id: Option<&BackupId>,
    candidate_path: &Path,
    candidate_dest: &DestinationId,
    backups: &[Backup],
) -> Vec<NestedSourceConflict> {
    let mut conflicts = Vec::new();
    for other in backups {
        if candidate_id == Some(&other.id) {
            continue;
        }
        if &other.destination_id != candidate_dest {
            continue;
        }
        if let Some(rel) = classify_component_nesting(candidate_path, &other.source.path) {
            conflicts.push(NestedSourceConflict {
                other_backup_id: other.id.clone(),
                other_backup_name: other.name.clone(),
                other_source_path: other.source.path.clone(),
                relationship: rel,
            });
        }
    }
    conflicts
}

/// Computes all nested-source conflicts across `backups` (bidirectional: both sides get a warning,
/// strictly per destination and using component-wise path matching).
pub fn find_nested_source_warnings(
    backups: &[Backup],
) -> HashMap<BackupId, Vec<NestedSourceConflict>> {
    let mut map: HashMap<BackupId, Vec<NestedSourceConflict>> = HashMap::new();
    for b in backups {
        let conflicts = check_nested_sources_for_candidate(
            Some(&b.id),
            &b.source.path,
            &b.destination_id,
            backups,
        );
        if !conflicts.is_empty() {
            map.insert(b.id.clone(), conflicts);
        }
    }
    map
}
