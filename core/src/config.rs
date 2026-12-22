// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! TOML configuration persistence with `config_version` checks.

use crate::atomic_fs::{AtomicWriteOptions, write_atomic};
use crate::manual_hint::DEFAULT_MANUAL_ONLY_HINT_DAYS;
use crate::model::{
    Backup, BackupId, DEFAULT_OVERDUE_THRESHOLD, Destination, DestinationId, DestinationKind,
    KeepCount, ModelError, NotificationSettings, ResticProvider, RetentionPolicy,
};
use crate::mount::current_home_dir;
use crate::restic::install;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::{env, fs};
use thiserror::Error;

/// Highest configuration schema version supported by this build of Kestic.
///
/// - `1`: retention not yet configurable, an empty `retention` table means
///   «no rule set»).
/// - `2`: every backup needs at least one active keep rule.
/// - `3`: network run conditions only for network destinations.
/// - `4`: restic source «Automatic».
pub const CURRENT_CONFIG_VERSION: u32 = 4;

fn default_restic_release_check() -> bool {
    true
}

fn default_overdue_threshold() -> u32 {
    DEFAULT_OVERDUE_THRESHOLD
}

fn default_manual_only_hint_days() -> u32 {
    DEFAULT_MANUAL_ONLY_HINT_DAYS
}

/// Allowed values for `AppConfig::recovery_kit_reminder_months`: Off (`0`), 6, or 12 months.
pub const ALLOWED_KIT_REMINDER_MONTHS: [u32; 3] = [0, 6, 12];

/// Whether `months` is a valid recovery kit test reminder interval (`0`, `6`, or `12`).
pub fn is_valid_recovery_kit_reminder_months(months: u32) -> bool {
    ALLOWED_KIT_REMINDER_MONTHS.contains(&months)
}

/// Errors occurring while locating, loading, validating, or saving `config.toml`.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("unable to determine XDG_CONFIG_HOME or HOME for config.toml")]
    MissingConfigDir,
    #[error(
        "configuration version {found} is newer than supported version {max_supported}; refusing to load or overwrite"
    )]
    UnsupportedVersion { found: u32, max_supported: u32 },
    #[error("configuration file is missing required `config_version` field")]
    MissingVersion,
    #[error("invalid configuration: {0}")]
    Validation(String),
    #[error("destination location already used by '{existing_name}'")]
    DuplicateDestinationLocation { existing_name: String },
    #[error("invalid model data in configuration: {0}")]
    Model(#[from] ModelError),
    #[error("failed to parse TOML configuration: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize TOML configuration: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("I/O error accessing configuration: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Deserialize)]
struct ConfigHeader {
    config_version: Option<u32>,
}

/// `restic_provider` as Kestic wrote it before version 4: `app_managed` still named its binary.
#[derive(Deserialize)]
struct LegacyProviderHeader {
    restic_provider: Option<LegacyProvider>,
}

#[derive(Deserialize)]
struct LegacyProvider {
    kind: String,
    path: Option<PathBuf>,
}

/// Top-level persisted configuration (`$XDG_CONFIG_HOME/kestic/config.toml`).
///
/// Must never store secret values — only Secret Service references.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub config_version: u32,
    #[serde(default)]
    pub restic_provider: ResticProvider,
    /// Look for new restic releases once a week; nothing reads it yet.
    #[serde(default = "default_restic_release_check")]
    pub restic_release_check: bool,
    #[serde(default)]
    pub expert_mode: bool,
    #[serde(default = "default_overdue_threshold")]
    pub default_overdue_threshold: u32,
    /// Days after the last success of a manual-only backup before its card says it has not
    /// been backed up for that long.
    #[serde(default = "default_manual_only_hint_days")]
    pub manual_only_hint_days: u32,
    /// Interval in months between gentle reminders to test the recovery kit (`0` = Off default,
    /// `6`, or `12`).
    #[serde(default)]
    pub recovery_kit_reminder_months: u32,
    #[serde(default)]
    pub notifications: NotificationSettings,
    #[serde(default)]
    pub destinations: Vec<Destination>,
    #[serde(default)]
    pub backups: Vec<Backup>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CURRENT_CONFIG_VERSION,
            restic_provider: ResticProvider::default(),
            restic_release_check: true,
            expert_mode: false,
            default_overdue_threshold: DEFAULT_OVERDUE_THRESHOLD,
            manual_only_hint_days: DEFAULT_MANUAL_ONLY_HINT_DAYS,
            recovery_kit_reminder_months: 0,
            notifications: NotificationSettings::default(),
            destinations: Vec::new(),
            backups: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Validates cross-entity invariants across destinations and backups.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.config_version == 0 {
            return Err(ConfigError::Validation(
                "config_version must be >= 1".to_string(),
            ));
        }
        if self.config_version > CURRENT_CONFIG_VERSION {
            return Err(ConfigError::UnsupportedVersion {
                found: self.config_version,
                max_supported: CURRENT_CONFIG_VERSION,
            });
        }
        if self.default_overdue_threshold == 0 {
            return Err(ConfigError::Validation(
                "default_overdue_threshold must be >= 1".to_string(),
            ));
        }
        if self.manual_only_hint_days == 0 {
            return Err(ConfigError::Validation(
                "manual_only_hint_days must be >= 1".to_string(),
            ));
        }
        if !is_valid_recovery_kit_reminder_months(self.recovery_kit_reminder_months) {
            return Err(ConfigError::Validation(
                "recovery_kit_reminder_months must be 0, 6, or 12".to_string(),
            ));
        }

        let mut dest_ids = BTreeSet::new();
        for dest in &self.destinations {
            dest.validate()?;
            if !dest_ids.insert(&dest.id) {
                return Err(ConfigError::Validation(format!(
                    "duplicate destination id '{}'",
                    dest.id
                )));
            }
        }

        let mut backup_ids = BTreeSet::new();
        for backup in &self.backups {
            backup.validate()?;
            if !backup_ids.insert(&backup.id) {
                return Err(ConfigError::Validation(format!(
                    "duplicate backup id '{}'",
                    backup.id
                )));
            }
            if !dest_ids.contains(&backup.destination_id) {
                return Err(ConfigError::Validation(format!(
                    "backup '{}' references unknown destination '{}'",
                    backup.id, backup.destination_id
                )));
            }
            if matches!(backup.schedule, crate::model::Schedule::OnConnect { .. })
                && let Some(dest) = self.destination(&backup.destination_id)
                && !dest.is_removable_or_legacy_media()
            {
                return Err(ConfigError::Validation(format!(
                    "backup '{}' uses on_connect schedule on non-removable destination '{}'",
                    backup.id, dest.name
                )));
            }
        }

        Ok(())
    }

    /// Looks up a [`Destination`] by ID.
    pub fn destination(&self, id: &DestinationId) -> Option<&Destination> {
        self.destinations.iter().find(|d| &d.id == id)
    }

    /// Finds another configured [`Destination`] targeting the same repository location as `kind`,
    /// optionally excluding `exclude_id` (for editing an existing destination).
    pub fn find_duplicate_destination(
        &self,
        kind: &DestinationKind,
        exclude_id: Option<&DestinationId>,
    ) -> Option<&Destination> {
        self.destinations
            .iter()
            .find(|d| exclude_id != Some(&d.id) && d.kind.same_location(kind))
    }

    /// Like [`Self::find_duplicate_destination`], using `normalize_local` for local paths.
    pub fn find_duplicate_destination_with(
        &self,
        kind: &DestinationKind,
        exclude_id: Option<&DestinationId>,
        normalize_local: impl Fn(&std::path::Path) -> std::path::PathBuf,
    ) -> Option<&Destination> {
        self.destinations.iter().find(|d| {
            exclude_id != Some(&d.id) && d.kind.same_location_with(kind, &normalize_local)
        })
    }

    /// Adds a validated destination to this configuration using lexical duplicate detection.
    pub fn add_destination(&mut self, dest: Destination) -> Result<(), ConfigError> {
        self.add_destination_with(dest, crate::model::normalize_local_path_lexically)
    }

    /// Adds a validated destination using `normalize_local` for local-path duplicate detection.
    pub fn add_destination_with(
        &mut self,
        dest: Destination,
        normalize_local: impl Fn(&std::path::Path) -> std::path::PathBuf,
    ) -> Result<(), ConfigError> {
        dest.validate_input()?;
        if self.destination(&dest.id).is_some() {
            return Err(ConfigError::Validation(format!(
                "duplicate destination id '{}'",
                dest.id
            )));
        }
        if let Some(existing) =
            self.find_duplicate_destination_with(&dest.kind, None, normalize_local)
        {
            return Err(ConfigError::DuplicateDestinationLocation {
                existing_name: existing.name.clone(),
            });
        }
        self.destinations.push(dest);
        Ok(())
    }

    /// Replaces an existing destination by ID using lexical duplicate detection.
    pub fn update_destination(&mut self, dest: Destination) -> Result<(), ConfigError> {
        self.update_destination_with(dest, crate::model::normalize_local_path_lexically)
    }

    /// Replaces an existing destination by ID using `normalize_local` for local-path duplicate
    /// detection.
    pub fn update_destination_with(
        &mut self,
        dest: Destination,
        normalize_local: impl Fn(&std::path::Path) -> std::path::PathBuf,
    ) -> Result<(), ConfigError> {
        dest.validate_input()?;
        let Some(idx) = self.destinations.iter().position(|d| d.id == dest.id) else {
            return Err(ConfigError::Validation(format!(
                "destination '{}' not found",
                dest.id
            )));
        };
        if let Some(existing) =
            self.find_duplicate_destination_with(&dest.kind, Some(&dest.id), normalize_local)
        {
            return Err(ConfigError::DuplicateDestinationLocation {
                existing_name: existing.name.clone(),
            });
        }
        self.destinations[idx] = dest;
        Ok(())
    }

    /// Looks up a [`Backup`] by ID.
    pub fn backup(&self, id: &BackupId) -> Option<&Backup> {
        self.backups.iter().find(|b| &b.id == id)
    }

    /// Removes and returns the [`Backup`] with `id`, or returns an error if not found.
    pub fn remove_backup(&mut self, id: &BackupId) -> Result<Backup, ConfigError> {
        let Some(pos) = self.backups.iter().position(|b| &b.id == id) else {
            return Err(ConfigError::Validation(format!("backup '{id}' not found")));
        };
        Ok(self.backups.remove(pos))
    }

    /// Removes and returns the [`Destination`] with `id` if no [`Backup`] references it.
    ///
    /// If any backup references `id`, returns [`ConfigError::Validation`] listing the referencing
    /// backup names and IDs without modifying `self`.
    pub fn remove_destination(&mut self, id: &DestinationId) -> Result<Destination, ConfigError> {
        let referencing: Vec<String> = self
            .backups
            .iter()
            .filter(|b| &b.destination_id == id)
            .map(|b| format!("{} ({})", b.name, b.id))
            .collect();
        if !referencing.is_empty() {
            return Err(ConfigError::Validation(format!(
                "destination '{id}' is still referenced by backup(s): {}",
                referencing.join(", ")
            )));
        }
        let Some(pos) = self.destinations.iter().position(|d| &d.id == id) else {
            return Err(ConfigError::Validation(format!(
                "destination '{id}' not found"
            )));
        };
        Ok(self.destinations.remove(pos))
    }

    /// Reassigns `backup_id` to `new_dest_id`, keeping `backup.id` unchanged.
    pub fn reassign_backup(
        &mut self,
        backup_id: &BackupId,
        new_dest_id: &DestinationId,
    ) -> Result<(), ConfigError> {
        let Some(dest) = self.destination(new_dest_id) else {
            return Err(ConfigError::Validation(format!(
                "destination '{new_dest_id}' not found"
            )));
        };
        let dest_removable = dest.is_removable_or_legacy_media();
        let dest_name = dest.name.clone();
        let Some(backup) = self.backups.iter_mut().find(|b| &b.id == backup_id) else {
            return Err(ConfigError::Validation(format!(
                "backup '{backup_id}' not found"
            )));
        };
        if matches!(backup.schedule, crate::model::Schedule::OnConnect { .. }) && !dest_removable {
            return Err(ConfigError::Validation(format!(
                "backup '{backup_id}' uses on_connect schedule on non-removable destination '{dest_name}'"
            )));
        }
        backup.reassign_destination(new_dest_id.clone());
        Ok(())
    }
}

/// Formats a single [`Backup`] configuration as pretty TOML without secrets.
pub fn backup_toml_snippet(backup: &crate::model::Backup) -> String {
    toml::to_string_pretty(backup).unwrap_or_default()
}

/// Kestic's data folder from this process's environment (`$XDG_DATA_HOME/kestic`, by default
/// `~/.local/share/kestic`; see [`crate::restic::install::kestic_data_dir`]), where it keeps the
/// restic it manages and its `known_hosts`; `None` without an absolute `HOME`.
pub fn default_data_dir() -> Option<PathBuf> {
    install::kestic_data_dir(
        env::var_os("HOME").as_deref(),
        env::var_os("XDG_DATA_HOME").as_deref(),
    )
}

/// Resolves the canonical configuration file path (`$XDG_CONFIG_HOME/kestic/config.toml`).
pub fn default_config_path() -> Result<PathBuf, ConfigError> {
    let base = if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg)
    } else if let Some(home) = current_home_dir() {
        home.join(".config")
    } else {
        return Err(ConfigError::MissingConfigDir);
    };
    Ok(base.join("kestic").join("config.toml"))
}

/// Parses and validates a TOML configuration string.
pub fn parse_config_str(raw: &str) -> Result<AppConfig, ConfigError> {
    let header: ConfigHeader = toml::from_str(raw)?;
    let version = header.config_version.ok_or(ConfigError::MissingVersion)?;
    if version > CURRENT_CONFIG_VERSION {
        return Err(ConfigError::UnsupportedVersion {
            found: version,
            max_supported: CURRENT_CONFIG_VERSION,
        });
    }
    let mut config: AppConfig = toml::from_str(raw)?;
    let legacy_app_managed_path = if version < 4 {
        toml::from_str::<LegacyProviderHeader>(raw)
            .ok()
            .and_then(|header| header.restic_provider)
            .filter(|provider| provider.kind == "app_managed")
            .and_then(|provider| provider.path)
    } else {
        None
    };
    // Only an old app-managed path needs Kestic's own place, which comes from the environment.
    let own_app_managed = legacy_app_managed_path
        .as_ref()
        .and_then(|_| default_data_dir())
        .map(|dir| install::app_managed_binary(&dir));
    migrate(
        &mut config,
        legacy_app_managed_path,
        own_app_managed.as_deref(),
    );
    config.validate()?;
    Ok(config)
}

/// Upgrades an older configuration in memory to [`CURRENT_CONFIG_VERSION`].
///
/// The next save writes the migrated file; the file on disk stays untouched until then.
///
/// `legacy_app_managed_path` is the binary a version-3 `app_managed` source named,
/// `own_app_managed` Kestic's own place of it (unknown without a home folder).
fn migrate(
    config: &mut AppConfig,
    legacy_app_managed_path: Option<PathBuf>,
    own_app_managed: Option<&Path>,
) {
    if config.config_version < 2 {
        // Version 1 never ran `forget`: an empty retention meant «keep every snapshot».
        // Keep that behaviour explicitly instead of silently applying a preset that
        // would delete snapshots.
        for backup in &mut config.backups {
            if backup.retention == RetentionPolicy::empty() {
                backup.retention.keep_last = Some(KeepCount::Unlimited);
            }
        }
        config.config_version = 2;
    }
    if config.config_version < 3 {
        // A local directory or drive needs no network: drop network conditions that the GUI
        // no longer shows for such destinations, so none stays active unseen.
        let kinds: std::collections::HashMap<_, _> = config
            .destinations
            .iter()
            .map(|d| (d.id.clone(), d.kind.clone()))
            .collect();
        for backup in &mut config.backups {
            if let Some(kind) = kinds.get(&backup.destination_id) {
                backup.run_conditions = backup.run_conditions.clone().for_destination(kind);
            }
        }
        config.config_version = 3;
    }
    if config.config_version < 4 {
        // «Automatic» did not exist before: nobody chose «System» over it, so «System» becomes
        // the new default.
        if config.restic_provider == ResticProvider::System {
            config.restic_provider = ResticProvider::Automatic;
        }
        // «Managed by Kestic» now always means Kestic's own place; a binary elsewhere keeps
        // running as a custom path.
        // Without a home folder Kestic's own place is unknown, and a relative path names no
        // place at all: the source then stays as it is.
        if let Some(path) = legacy_app_managed_path
            && path.is_absolute()
            && config.restic_provider == ResticProvider::AppManaged
            && let Some(own) = own_app_managed
            && !same_place(&path, own)
        {
            config.restic_provider = ResticProvider::Custom { path };
        }
        config.config_version = 4;
    }
}

/// Whether `a` and `b` name the same file: equal after removing `.`, `..` and repeated
/// slashes, the same file through links, or the same name in the same folder through links (the
/// file itself may be missing).
fn same_place(a: &Path, b: &Path) -> bool {
    let folder = |p: &Path| p.parent().and_then(|dir| fs::canonicalize(dir).ok());
    lexically_normal(a) == lexically_normal(b)
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
        || (a.file_name() == b.file_name() && folder(a).is_some() && folder(a) == folder(b))
}

/// `path` with `.` removed and `..` applied to the part before it, without asking the file
/// system.
fn lexically_normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Loads `config.toml` if it exists, returning `Ok(None)` if the file does not exist.
pub fn load_optional_config(path: &Path) -> Result<Option<AppConfig>, ConfigError> {
    match fs::read_to_string(path) {
        Ok(raw) => parse_config_str(&raw).map(Some),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ConfigError::Io(err)),
    }
}

/// Validates and atomically writes `config` as TOML to `path`.
pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), ConfigError> {
    config.validate()?;
    let serialized = toml::to_string_pretty(config)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    write_atomic(
        path,
        serialized.as_bytes(),
        AtomicWriteOptions {
            temp_prefix: file_name,
            ..Default::default()
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn v3_app_managed() -> AppConfig {
        AppConfig {
            config_version: 3,
            restic_provider: ResticProvider::AppManaged,
            ..AppConfig::default()
        }
    }

    /// AC-M5-07-10 (Q5 on the halt issue): the own binary through a linked data folder stays
    /// app-managed also when it is not installed; a relative legacy path stays app-managed; a
    /// binary elsewhere becomes a custom path.
    #[test]
    fn ac_m5_07_10_legacy_app_managed_path_through_links_and_relative() {
        let dir = tempfile::tempdir().expect("dir");
        let real = dir.path().join("real");
        fs::create_dir_all(real.join("kestic")).expect("data dir");
        let link = dir.path().join("link");
        symlink(&real, &link).expect("symlink");
        let own = real.join("kestic").join("restic");
        let migrated = |legacy: &str| {
            let mut config = v3_app_managed();
            migrate(&mut config, Some(PathBuf::from(legacy)), Some(&own));
            config.restic_provider
        };

        let through_link = link.join("kestic").join("restic");
        assert!(!through_link.exists(), "no binary installed");
        assert_eq!(
            migrated(&through_link.to_string_lossy()),
            ResticProvider::AppManaged,
            "linked data folder, no binary"
        );
        assert_eq!(
            migrated("kestic/restic"),
            ResticProvider::AppManaged,
            "relative legacy path"
        );
        assert_eq!(
            migrated("/opt/kestic/restic"),
            ResticProvider::Custom {
                path: PathBuf::from("/opt/kestic/restic")
            },
            "elsewhere"
        );
        let mut config = v3_app_managed();
        migrate(&mut config, Some(PathBuf::from("/opt/kestic/restic")), None);
        assert_eq!(
            config.restic_provider,
            ResticProvider::AppManaged,
            "own place unknown without a home folder"
        );
    }

    /// AC-M9-478-4 (a): default is 0 (Off), missing field in v4 TOML defaults to 0, only 0/6/12
    /// pass validation, and config_version remains 4.
    #[test]
    fn ac_m9_478_4_recovery_kit_reminder_months_config_validation() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.config_version, 4);
        assert_eq!(cfg.recovery_kit_reminder_months, 0);
        assert!(cfg.validate().is_ok());

        let parsed: AppConfig = toml::from_str("config_version = 4\n").expect("parse v4 config");
        assert_eq!(parsed.recovery_kit_reminder_months, 0);
        assert!(parsed.validate().is_ok());

        for ok_val in [0u32, 6, 12] {
            let c = AppConfig {
                recovery_kit_reminder_months: ok_val,
                ..AppConfig::default()
            };
            assert!(is_valid_recovery_kit_reminder_months(ok_val));
            assert!(c.validate().is_ok(), "interval {ok_val} must be accepted");
        }
        for bad_val in [1u32, 3, 9, 24, u32::MAX] {
            let c = AppConfig {
                recovery_kit_reminder_months: bad_val,
                ..AppConfig::default()
            };
            assert!(!is_valid_recovery_kit_reminder_months(bad_val));
            assert!(c.validate().is_err(), "interval {bad_val} must be rejected");
        }
    }
}
