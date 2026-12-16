// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Targeted snapshot deletion by ID (`forget <id…>` + `prune`) with preview and validation.

use crate::backup::{BackupRunError, check_command_succeeded, snapshots_args};
use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, preflight_check_destination, preflight_check_with_restic,
    verify_sftp_host_key,
};
use crate::maintenance::{
    PRUNE_JSON_MIN_VERSION, build_prune_command_spec, parse_prune_freed_bytes,
};
use crate::model::{Backup, BackupId, Destination, ModelError, RunStatus};
use crate::provider::ResolvedRestic;
use crate::restic::{CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticRuntime};
use crate::snapshot::ResticSnapshot;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// Maximum number of snapshot IDs accepted in a single delete request (stays well below `E2BIG`).
pub const MAX_DELETE_SNAPSHOT_IDS: usize = 1000;

/// Single snapshot entry shown in a delete-snapshots preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSnapshotTarget {
    pub snapshot_id: String,
    pub short_id: String,
    pub time: String,
    pub hostname: String,
    pub paths: Vec<String>,
    pub backup_id: BackupId,
    pub backup_name: String,
}

/// Warning emitted when a delete batch removes all remaining snapshots of a configured backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteBackupWarning {
    pub backup_id: BackupId,
    pub backup_name: String,
    pub total_snapshots: usize,
}

/// Result of `StartDeleteSnapshotsPreview` (`snapshots --no-lock` + `forget --prune --dry-run --no-lock`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSnapshotsPreview {
    pub snapshots: Vec<DeleteSnapshotTarget>,
    pub estimated_freed_bytes: Option<u64>,
    pub removes_all_for_backups: Vec<DeleteBackupWarning>,
    pub transparent_command: String,
}

fn is_full_lowercase_hex_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validates and canonicalizes snapshot IDs for deletion: non-empty, `<= MAX_DELETE_SNAPSHOT_IDS`,
/// no duplicates, and each must be 64 lowercase hex digits (`0-9`, `a-f`).
pub fn validate_delete_snapshot_ids(ids: &[String]) -> Result<Vec<String>, BackupRunError> {
    if ids.is_empty() {
        return Err(ModelError::InvalidBackup(
            "snapshot deletion requires at least one snapshot ID".into(),
        )
        .into());
    }
    if ids.len() > MAX_DELETE_SNAPSHOT_IDS {
        return Err(ModelError::InvalidBackup(format!(
            "cannot delete more than {MAX_DELETE_SNAPSHOT_IDS} snapshots at once"
        ))
        .into());
    }
    let mut seen = BTreeSet::new();
    for id in ids {
        if !is_full_lowercase_hex_id(id) {
            return Err(
                ModelError::InvalidBackup(format!("invalid full snapshot ID: {id:?}")).into(),
            );
        }
        if !seen.insert(id.clone()) {
            return Err(ModelError::InvalidBackup(format!("duplicate snapshot ID: {id}")).into());
        }
    }
    Ok(seen.into_iter().collect())
}

const SNAPSHOT_NOT_FOUND_SUFFIX: &str = "not found on destination";

/// Returns whether `err` indicates that a targeted snapshot no longer exists on the destination.
pub fn is_snapshot_missing_error(err: &BackupRunError) -> bool {
    matches!(err, BackupRunError::InvalidModel(ModelError::InvalidBackup(detail)) if detail.ends_with(SNAPSHOT_NOT_FOUND_SUFFIX))
}

/// Verifies every ID in `ids` exists in `snapshots`, is not a metadata snapshot, and belongs solely
/// to one configured backup in `backups`. Also computes per-backup all-snapshots-deleted warnings.
pub fn plan_delete_snapshots(
    ids: &[String],
    snapshots: &[ResticSnapshot],
    backups: &[Backup],
) -> Result<(Vec<DeleteSnapshotTarget>, Vec<DeleteBackupWarning>), BackupRunError> {
    let canonical = validate_delete_snapshot_ids(ids)?;
    let backup_by_id: HashMap<&str, &Backup> = backups.iter().map(|b| (b.id.as_str(), b)).collect();
    let configured_ids: Vec<&str> = backups.iter().map(|b| b.id.as_str()).collect();
    let snap_by_id: HashMap<&str, &ResticSnapshot> =
        snapshots.iter().map(|s| (s.id.as_str(), s)).collect();

    let mut targets = Vec::with_capacity(canonical.len());
    let mut selected_per_backup: BTreeMap<&str, usize> = BTreeMap::new();

    for id in &canonical {
        let snap = snap_by_id.get(id.as_str()).copied().ok_or_else(|| {
            ModelError::InvalidBackup(format!("snapshot {id} {SNAPSHOT_NOT_FOUND_SUFFIX}"))
        })?;
        if snap.is_meta() {
            return Err(ModelError::InvalidBackup(format!(
                "metadata snapshot {id} cannot be deleted"
            ))
            .into());
        }
        let backup_id_str = snap.assigned_backup(&configured_ids).ok_or_else(|| {
            ModelError::InvalidBackup(format!(
                "snapshot {id} does not belong to a single configured backup"
            ))
        })?;
        let backup = backup_by_id[backup_id_str];
        *selected_per_backup.entry(backup_id_str).or_insert(0) += 1;
        targets.push(DeleteSnapshotTarget {
            snapshot_id: snap.id.as_str().to_string(),
            short_id: snap
                .short_id
                .clone()
                .unwrap_or_else(|| snap.id.short().to_string()),
            time: snap.time.clone(),
            hostname: snap.hostname.clone().unwrap_or_default(),
            paths: snap.paths.clone(),
            backup_id: backup.id.clone(),
            backup_name: backup.name.clone(),
        });
    }

    let mut total_per_backup: HashMap<&str, usize> = HashMap::new();
    for snap in snapshots {
        if snap.is_meta() {
            continue;
        }
        if let Some(bid) = snap.assigned_backup(&configured_ids) {
            *total_per_backup.entry(bid).or_insert(0) += 1;
        }
    }

    let warnings = selected_per_backup
        .into_iter()
        .filter_map(|(bid, selected)| {
            let total = total_per_backup.get(bid).copied().unwrap_or(0);
            if selected >= total && total > 0 {
                let b = backup_by_id[bid];
                Some(DeleteBackupWarning {
                    backup_id: b.id.clone(),
                    backup_name: b.name.clone(),
                    total_snapshots: total,
                })
            } else {
                None
            }
        })
        .collect();

    Ok((targets, warnings))
}

/// Builds `restic forget --prune --dry-run --no-lock [--json] <id…>` for previewing space freed.
pub fn build_forget_prune_dry_run_command_spec(
    destination: &Destination,
    ids: &[String],
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    let canonical = validate_delete_snapshot_ids(ids)?;
    let mut args = vec![
        "forget".to_string(),
        "--prune".to_string(),
        "--dry-run".to_string(),
        "--no-lock".to_string(),
    ];
    args.extend(canonical);
    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.json_output = resolved.version >= PRUNE_JSON_MIN_VERSION;
    spec.low_priority = false;
    Ok(spec)
}

/// Lists snapshots of `destination` with `--no-lock`.
pub fn list_destination_snapshots_for_delete(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(BackupRunError::Cancelled);
    }
    let mut spec = ResticCommandSpec::for_destination(
        &runtime.resolved.binary,
        runtime.kestic_binary,
        destination,
        snapshots_args(&[]),
    )
    .with_cache_dir(runtime.cache_dir);
    spec.low_priority = false;
    let res = runtime.run(&spec, destination, cancel, extra_env, |_| {})?;
    if res.cancelled || res.presentation.status == RunStatus::Cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(&res)?;
    let snapshots = match &res.stdout_json_array {
        Some(line) => serde_json::from_str(line.0.trim())?,
        None => Vec::new(),
    };
    Ok(snapshots)
}

/// Executes the read-only preview (`snapshots --no-lock` + `forget --prune --dry-run --no-lock`).
pub fn execute_delete_snapshots_preview(
    destination: &Destination,
    ids: &[String],
    backups: &[Backup],
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<DeleteSnapshotsPreview, BackupRunError> {
    if destination.read_only {
        return Err(ModelError::InvalidBackup(format!(
            "destination '{}' is read-only",
            destination.name
        ))
        .into());
    }
    let canonical = validate_delete_snapshot_ids(ids)?;
    preflight_check_with_restic(destination, runtime)?;

    let snapshots = list_destination_snapshots_for_delete(destination, runtime, cancel, extra_env)?;
    let (targets, warnings) = plan_delete_snapshots(&canonical, &snapshots, backups)?;

    let spec = build_forget_prune_dry_run_command_spec(
        destination,
        &canonical,
        runtime.resolved,
        runtime.kestic_binary,
    )?
    .with_cache_dir(runtime.cache_dir);

    let res = runtime.run(&spec, destination, cancel, extra_env, |_| {})?;
    if res.presentation.status == RunStatus::Cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(&res)?;

    let estimated_freed_bytes = parse_prune_freed_bytes(&res.log_lines);
    let forget_cmd = crate::backup::build_forget_ids_command_spec(
        destination,
        &canonical,
        runtime.resolved,
        runtime.kestic_binary,
    )?
    .to_transparent_shell_command();
    let prune_cmd = build_prune_command_spec(
        destination,
        false,
        false,
        runtime.resolved,
        runtime.kestic_binary,
    )
    .to_transparent_shell_command();

    Ok(DeleteSnapshotsPreview {
        snapshots: targets,
        estimated_freed_bytes,
        removes_all_for_backups: warnings,
        transparent_command: format!("{forget_cmd} && {prune_cmd}"),
    })
}

/// Executes `restic forget <id…>` for confirmed IDs (never `--unsafe-allow-remove-all`).
pub fn execute_delete_forget_ids(
    destination: &Destination,
    ids: &[String],
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;
    let canonical = validate_delete_snapshot_ids(ids)?;
    let spec = crate::backup::build_forget_ids_command_spec(
        destination,
        &canonical,
        runtime.resolved,
        runtime.kestic_binary,
    )?
    .with_cache_dir(runtime.cache_dir);
    Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
}

#[cfg(test)]
mod tests;
