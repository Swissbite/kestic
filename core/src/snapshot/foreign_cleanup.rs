// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Guided cleanup planner and execution for foreign `kestic:<id>` backups and orphaned
//! `kestic-meta:<old>` snapshots.

use crate::backup::{BackupRunError, build_forget_ids_command_spec, check_command_succeeded};
use crate::destination::preflight_check_with_restic;
use crate::maintenance::{build_prune_command_spec, parse_prune_freed_bytes};
use crate::model::{Backup, Destination, ModelError, RunStatus};
use crate::restic::command_kinds::for_display;
use crate::restic::{CancelHandle, ResticExecutionResult, ResticRuntime};
use crate::snapshot::ResticSnapshot;
use crate::snapshot::delete::{
    MAX_DELETE_SNAPSHOT_IDS, build_forget_prune_dry_run_command_spec,
    list_destination_snapshots_for_delete,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Foreign (non-configured) `kestic:<id>` snapshot group offered in guided cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignBackupGroup {
    pub backup_id: String,
    pub hostnames: Vec<String>,
    pub snapshot_count: usize,
    pub snapshot_ids: Vec<String>,
    pub meta_snapshot_ids: Vec<String>,
    pub is_described: bool,
}

/// Orphaned `kestic-meta:<old>` snapshot group after a completed adoption where zero
/// `kestic:<old>` data snapshots remain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanedMetaGroup {
    pub old_backup_id: String,
    pub adopted_by_backup_id: String,
    pub snapshot_ids: Vec<String>,
}

/// Inventory of foreign `kestic:<id>` backups and orphaned `kestic-meta:<old>` snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignCleanupInventory {
    pub foreign_backups: Vec<ForeignBackupGroup>,
    pub orphaned_meta: Vec<OrphanedMetaGroup>,
}

/// Preview of a guided foreign cleanup operation before confirmation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignCleanupPreview {
    pub selected_foreign_backups: Vec<ForeignBackupGroup>,
    pub selected_orphaned_meta: Vec<OrphanedMetaGroup>,
    pub total_snapshot_count: usize,
    pub estimated_freed_bytes: Option<u64>,
    pub transparent_command: String,
}

/// Validated selection of foreign backup groups, orphaned metadata groups, and deduplicated
/// snapshot IDs to delete.
pub type SelectedForeignCleanup = (Vec<ForeignBackupGroup>, Vec<OrphanedMetaGroup>, Vec<String>);

/// Result of running `restic forget <id…>` in chunks of `MAX_DELETE_SNAPSHOT_IDS`, preserving
/// already-completed chunk results even if a later chunk is cancelled or fails.
#[derive(Debug, Default)]
pub struct ChunkedForgetOutcome {
    pub results: Vec<ResticExecutionResult>,
    pub cancelled: bool,
    pub error: Option<BackupRunError>,
}

/// Inventories foreign `kestic:<id>` backups and orphaned `kestic-meta:<old>` snapshots.
pub fn plan_foreign_cleanup_inventory(
    snapshots: &[ResticSnapshot],
    backups: &[Backup],
) -> ForeignCleanupInventory {
    let configured_ids: HashSet<&str> = backups.iter().map(|b| b.id.as_str()).collect();
    let adopted_from_map: BTreeMap<&str, &str> = backups
        .iter()
        .filter_map(|b| {
            b.adopted_from
                .as_ref()
                .map(|old| (old.as_str(), b.id.as_str()))
        })
        .collect();

    let mut meta_by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut any_data_for_id: HashSet<String> = HashSet::new();
    let mut foreign_groups: BTreeMap<String, (BTreeSet<String>, Vec<String>)> = BTreeMap::new();

    for snap in snapshots {
        if snap.is_meta() {
            for meta_id in snap.meta_backup_ids() {
                meta_by_id
                    .entry(meta_id.to_string())
                    .or_default()
                    .push(snap.id.as_str().to_string());
            }
            continue;
        }

        for bid in snap.backup_ids() {
            any_data_for_id.insert(bid.to_string());
        }

        let Some(unique_id) = snap.unique_backup_id() else {
            continue;
        };
        if configured_ids.contains(unique_id) {
            continue;
        }

        let entry = foreign_groups
            .entry(unique_id.to_string())
            .or_insert_with(|| (BTreeSet::new(), Vec::new()));
        if let Some(host) = snap.hostname.as_deref().filter(|h| !h.is_empty()) {
            entry.0.insert(host.to_string());
        }
        entry.1.push(snap.id.as_str().to_string());
    }

    let foreign_backups = foreign_groups
        .into_iter()
        .map(|(backup_id, (hosts, snapshot_ids))| {
            let meta_snapshot_ids = meta_by_id.remove(&backup_id).unwrap_or_default();
            let is_described = !meta_snapshot_ids.is_empty();
            ForeignBackupGroup {
                backup_id,
                hostnames: hosts.into_iter().collect(),
                snapshot_count: snapshot_ids.len(),
                snapshot_ids,
                meta_snapshot_ids,
                is_described,
            }
        })
        .collect();

    let orphaned_meta = adopted_from_map
        .into_iter()
        .filter_map(|(old_id, adopted_by)| {
            if configured_ids.contains(old_id) || any_data_for_id.contains(old_id) {
                return None;
            }
            let snapshot_ids = meta_by_id.get(old_id)?.clone();
            if snapshot_ids.is_empty() {
                return None;
            }
            Some(OrphanedMetaGroup {
                old_backup_id: old_id.to_string(),
                adopted_by_backup_id: adopted_by.to_string(),
                snapshot_ids,
            })
        })
        .collect();

    ForeignCleanupInventory {
        foreign_backups,
        orphaned_meta,
    }
}

/// Validates selected foreign backup IDs and orphaned meta old-IDs against `snapshots` and
/// `backups`, returning the filtered selection and full deduplicated snapshot IDs to delete.
pub fn validate_and_select_foreign_cleanup(
    snapshots: &[ResticSnapshot],
    backups: &[Backup],
    foreign_backup_ids: &[String],
    orphaned_meta_old_ids: &[String],
) -> Result<SelectedForeignCleanup, BackupRunError> {
    if foreign_backup_ids.is_empty() && orphaned_meta_old_ids.is_empty() {
        return Err(ModelError::InvalidBackup(
            "foreign cleanup requires at least one selected group".into(),
        )
        .into());
    }

    let inventory = plan_foreign_cleanup_inventory(snapshots, backups);
    let mut selected_foreign = Vec::new();
    let mut selected_orphaned_meta = Vec::new();
    let mut all_ids = BTreeSet::new();

    for req_id in foreign_backup_ids {
        let group = inventory
            .foreign_backups
            .iter()
            .find(|g| &g.backup_id == req_id)
            .cloned()
            .ok_or_else(|| {
                ModelError::InvalidBackup(format!(
                    "foreign backup {req_id} not found on destination"
                ))
            })?;
        for id in &group.snapshot_ids {
            all_ids.insert(id.clone());
        }
        for id in &group.meta_snapshot_ids {
            all_ids.insert(id.clone());
        }
        selected_foreign.push(group);
    }

    for req_old_id in orphaned_meta_old_ids {
        let group = inventory
            .orphaned_meta
            .iter()
            .find(|g| &g.old_backup_id == req_old_id)
            .cloned()
            .ok_or_else(|| {
                ModelError::InvalidBackup(format!(
                    "orphaned metadata {req_old_id} not found on destination"
                ))
            })?;
        for id in &group.snapshot_ids {
            all_ids.insert(id.clone());
        }
        selected_orphaned_meta.push(group);
    }

    Ok((
        selected_foreign,
        selected_orphaned_meta,
        all_ids.into_iter().collect(),
    ))
}

/// Executes the read-only preview (`snapshots --no-lock` + `forget --prune --dry-run --no-lock`
/// when <= 1000 IDs are selected) for guided foreign cleanup.
pub fn execute_foreign_cleanup_preview(
    destination: &Destination,
    backups: &[Backup],
    foreign_backup_ids: &[String],
    orphaned_meta_old_ids: &[String],
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ForeignCleanupPreview, BackupRunError> {
    if destination.read_only {
        return Err(ModelError::InvalidBackup(format!(
            "destination '{}' is read-only",
            destination.name
        ))
        .into());
    }
    preflight_check_with_restic(destination, runtime)?;
    let snapshots = list_destination_snapshots_for_delete(destination, runtime, cancel, extra_env)?;
    let (selected_foreign, selected_orphaned_meta, all_ids) = validate_and_select_foreign_cleanup(
        &snapshots,
        backups,
        foreign_backup_ids,
        orphaned_meta_old_ids,
    )?;

    let estimated_freed_bytes = if all_ids.len() <= MAX_DELETE_SNAPSHOT_IDS {
        let spec = build_forget_prune_dry_run_command_spec(
            destination,
            &all_ids,
            runtime.resolved,
            runtime.kestic_binary,
        )?
        .with_cache_dir(runtime.cache_dir);
        let res = runtime.run(&spec, destination, cancel, extra_env, |_| {})?;
        if res.presentation.status == RunStatus::Cancelled {
            return Err(BackupRunError::Cancelled);
        }
        check_command_succeeded(&res)?;
        parse_prune_freed_bytes(&res.log_lines)
    } else {
        None
    };

    let mut cmd_parts = Vec::new();
    for chunk in all_ids.chunks(MAX_DELETE_SNAPSHOT_IDS) {
        let spec = build_forget_ids_command_spec(
            destination,
            chunk,
            runtime.resolved,
            runtime.kestic_binary,
        )?;
        cmd_parts.push(for_display(spec).to_transparent_shell_command());
    }
    let prune_spec = build_prune_command_spec(
        destination,
        false,
        false,
        runtime.resolved,
        runtime.kestic_binary,
    );
    cmd_parts.push(for_display(prune_spec).to_transparent_shell_command());

    Ok(ForeignCleanupPreview {
        selected_foreign_backups: selected_foreign,
        selected_orphaned_meta,
        total_snapshot_count: all_ids.len(),
        estimated_freed_bytes,
        transparent_command: cmd_parts.join(" && "),
    })
}

/// Executes `restic forget <id…>` chunked into batches of `MAX_DELETE_SNAPSHOT_IDS` (1000),
/// returning every completed chunk's execution result even if a later chunk is cancelled or fails.
pub fn execute_foreign_cleanup_forget_chunked_runs(
    destination: &Destination,
    ids: &[String],
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> ChunkedForgetOutcome {
    let mut out = ChunkedForgetOutcome::default();
    if ids.is_empty() {
        return out;
    }
    for chunk in ids.chunks(MAX_DELETE_SNAPSHOT_IDS) {
        if cancel.is_some_and(CancelHandle::is_cancelled) {
            out.cancelled = true;
            return out;
        }
        let spec = match build_forget_ids_command_spec(
            destination,
            chunk,
            runtime.resolved,
            runtime.kestic_binary,
        ) {
            Ok(s) => s.with_cache_dir(runtime.cache_dir),
            Err(err) => {
                out.error = Some(err);
                return out;
            }
        };
        match runtime.run(&spec, destination, cancel, extra_env, |_| {}) {
            Ok(res) => {
                let failed = res.exit_code != 0;
                let cancelled = res.cancelled && failed;
                out.results.push(res);
                if cancelled {
                    out.cancelled = true;
                    return out;
                }
                if failed {
                    return out;
                }
            }
            Err(err) => {
                out.error = Some(BackupRunError::Runner(err));
                return out;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
