// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `restore_preview` snapshot query: target suggestion, target check and, at the original
//! location or in a folder with content, the dry runs of `restic restore`. A finished preview
//! keeps the parameters it was made for, so `StartRestore` can tell whether it fits.

use crate::dbus_api::{
    RestorePreviewResultDto, RestorePreviewTargetDto, RestoreSuggestionDto, RestoreTargetCheckDto,
    SnapshotQueryRequest,
};
use crate::i18n::{i18n, tr};
use crate::service::error::{KesticServiceErr, invalid};
use kestic_core::backup::{BackupRunError, SnapshotListAccess};
use kestic_core::config::AppConfig;
use kestic_core::model::{BackupId, Destination, DestinationKind};
use kestic_core::mount::{MountInspector, SystemMountInspector, current_home_dir};
use kestic_core::restic::CancelHandle;
use kestic_core::restore::preview::{
    PreviewClassification, PreviewRun, execute_preview, mounts_written_into, walk_folder,
    writes_into_folders,
};
use kestic_core::restore::target::{
    FolderWords, PreviewFingerprint, SuggestionInput, TargetCheck, check_target, current_uid,
    lies_inside, original_location, preview_required, suggested_new_folder,
};
use kestic_core::restore::{
    RestorePlan, RestoreTarget, RestoreTargetKind, folder_instead_of_large,
    folder_instead_of_unmatchable, normalize_selection, resolve_plan,
};
use kestic_core::schedule::scheduler::{TimezoneSpec, to_local_offset};
use kestic_core::snapshot::ls::{normalize_snapshot_path, validate_snapshot_id};
use kestic_core::snapshot::query_list::{HeldResult, PageRequest};
use kestic_core::snapshot::{ResticSnapshot, SnapshotId};
use kestic_i18n::codes::{RestoreOverwrite, RestoreTargetCode};
use kestic_i18n::messages::restored_message;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// A checked restore request: full snapshot ID, normalised selection and target.
#[derive(Debug, Clone)]
pub(super) struct RestoreParams {
    pub snapshot_id: SnapshotId,
    pub selection: Vec<String>,
    pub target: Option<RestoreTarget>,
    pub overwrite: RestoreOverwrite,
}

/// Checks the snapshot ID, the selection and the target folder of a restore or its preview;
/// an empty, relative path, one with a `..` segment or a NUL is refused before restic runs.
pub(super) fn check_params(
    snapshot_id: &str,
    selection: &[String],
    target: Option<&RestoreTarget>,
    overwrite: RestoreOverwrite,
) -> Result<RestoreParams, KesticServiceErr> {
    validate_snapshot_id(snapshot_id).map_err(invalid)?;
    let snapshot_id = SnapshotId::parse_full(snapshot_id.to_ascii_lowercase()).map_err(invalid)?;
    // restic cannot match a name that is not UTF-8; its folder can be restored instead.
    if let Some((path, folder)) = selection
        .iter()
        .find_map(|p| folder_instead_of_unmatchable(p).map(|f| (p, f)))
    {
        return Err(invalid(format!(
            "{path}: the name is not valid UTF-8; restore its folder {folder} instead"
        )));
    }
    let selection = normalize_selection(selection).map_err(invalid)?;
    if let Some(folder) = folder_instead_of_large(&selection) {
        return Err(invalid(format!(
            "the selection is too large for one restore; restore its folder {folder} instead"
        )));
    }
    let target = target
        .map(|t| {
            let dir = normalize_snapshot_path(t.dir()).map_err(invalid)?;
            if dir == "/" {
                return Err(invalid("/ is never a restore target"));
            }
            Ok(match t {
                RestoreTarget::NewFolder { .. } => RestoreTarget::NewFolder { dir },
                RestoreTarget::Original { .. } => RestoreTarget::Original { dir },
            })
        })
        .transpose()?;
    Ok(RestoreParams {
        snapshot_id,
        selection,
        target,
        overwrite,
    })
}

/// The `restore_preview` fields of a snapshot query request.
pub(super) fn parse_preview_request(
    request: &SnapshotQueryRequest,
) -> Result<RestoreParams, KesticServiceErr> {
    let snapshot_id = request
        .snapshot_id
        .as_deref()
        .ok_or_else(|| invalid("restore_preview query without snapshot_id"))?;
    check_params(
        snapshot_id,
        request.selection.as_deref().unwrap_or_default(),
        request.target.as_ref(),
        request.overwrite.unwrap_or_default(),
    )
}

/// What a preview or a restore needs to know about the configuration.
#[derive(Clone)]
pub(super) struct RestoreContext {
    pub destination: Destination,
    /// `(id, name)` of every configured backup.
    pub backups: Vec<(String, String)>,
    /// The repository folders of all local destinations; a restore never writes into them.
    repositories: Vec<PathBuf>,
    /// Kestic's own configuration and data folders; a restore never writes into them.
    pub(super) kestic_dirs: Vec<PathBuf>,
    pub timezone: TimezoneSpec,
    pub mount_inspector: Arc<dyn MountInspector>,
}

impl RestoreContext {
    pub(super) fn from_config(
        config: &AppConfig,
        destination: Destination,
        timezone: TimezoneSpec,
    ) -> Self {
        Self {
            backups: config
                .backups
                .iter()
                .map(|b| (b.id.as_str().to_string(), b.name.clone()))
                .collect(),
            repositories: config
                .destinations
                .iter()
                .chain(std::iter::once(&destination))
                .filter_map(|d| match &d.kind {
                    DestinationKind::Local { path } => Some(path.clone()),
                    DestinationKind::Rest { .. }
                    | DestinationKind::Sftp { .. }
                    | DestinationKind::S3 { .. }
                    | DestinationKind::Generic { .. } => None,
                })
                .collect(),
            destination,
            kestic_dirs: Vec::new(),
            timezone,
            mount_inspector: Arc::new(SystemMountInspector),
        }
    }

    /// With a custom mount inspector (for deterministic tests).
    pub(super) fn with_mount_inspector(mut self, inspector: Arc<dyn MountInspector>) -> Self {
        self.mount_inspector = inspector;
        self
    }

    /// With Kestic's own folders: the folder of `config_path`, `state_dir` and the data folder.
    pub(super) fn with_kestic_dirs(mut self, config_path: &Path, state_dir: &Path) -> Self {
        self.kestic_dirs = config_path
            .parent()
            .map(Path::to_path_buf)
            .into_iter()
            .chain(std::iter::once(state_dir.to_path_buf()))
            .chain(kestic_core::config::default_data_dir())
            .collect();
        self
    }

    /// The configured backup the snapshot belongs to (its only configured `kestic:` tag).
    pub(super) fn backup_of(&self, snapshot: &ResticSnapshot) -> Option<(BackupId, String)> {
        let configured: Vec<&str> = self.backups.iter().map(|(id, _)| id.as_str()).collect();
        let id = snapshot.assigned_backup(&configured)?;
        let name = self
            .backups
            .iter()
            .find(|(bid, _)| bid == id)
            .map(|(_, name)| name.clone())?;
        Some((BackupId::parse(id).ok()?, name))
    }

    /// The repository folders of all local destinations; a restore never writes into them.
    pub(super) fn repositories(&self) -> &[PathBuf] {
        &self.repositories
    }

    /// Updates the tracked repository path when a removable destination shifts mountpoint.
    pub(super) fn replace_repository_path(
        &mut self,
        old_kind: &DestinationKind,
        new_kind: &DestinationKind,
    ) {
        if let (
            DestinationKind::Local { path: old_path },
            DestinationKind::Local { path: new_path },
        ) = (old_kind, new_kind)
            && old_path != new_path
        {
            for repo in &mut self.repositories {
                if repo == old_path {
                    repo.clone_from(new_path);
                }
            }
            if !self.repositories.iter().any(|r| r == new_path) {
                self.repositories.push(new_path.clone());
            }
        }
    }

    /// The suggested new folder for a restore of `snapshot`.
    fn suggestion(&self, snapshot: &ResticSnapshot) -> PathBuf {
        let home = current_home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let restored = tr(&restored_message());
        let not_assigned = i18n("not assigned").to_string();
        let backup = self.backup_of(snapshot);
        let time = OffsetDateTime::parse(&snapshot.time, &Rfc3339)
            .map_or(OffsetDateTime::UNIX_EPOCH, |t| {
                to_local_offset(t, &self.timezone)
            });
        let short_id = snapshot
            .short_id
            .clone()
            .unwrap_or_else(|| snapshot.id.short().to_string());
        suggested_new_folder(&SuggestionInput {
            home: &home,
            words: FolderWords {
                restored: &restored,
                not_assigned: &not_assigned,
            },
            backup_name: backup.as_ref().map(|(_, name)| name.as_str()),
            destination_name: &self.destination.name,
            snapshot_short_id: &short_id,
            snapshot_time: time,
        })
    }
}

/// A finished preview with the parameters it was made for.
pub(super) struct HeldPreview {
    pub(super) fingerprint: PreviewFingerprint,
    pub(super) plan: RestorePlan,
    pub suggestion: RestoreSuggestionDto,
    pub target: RestoreTarget,
    pub check: TargetCheck,
    pub(super) classification: PreviewClassification,
    /// Mount points below the restored paths that the restore would write into.
    pub mount_warnings: Vec<String>,
    /// The dry runs ran (the target needed a preview and could be written to).
    pub(super) dry_run: bool,
    /// The configured backup of the snapshot, if any.
    pub backup: Option<(BackupId, String)>,
    /// A restore was accepted with this preview; it does not count for another one.
    pub(super) used: bool,
}

impl HeldPreview {
    pub(super) fn held_bytes(&self) -> u64 {
        HeldResult::held_bytes(&self.classification)
    }

    pub(super) fn page(&mut self, page: &PageRequest) -> RestorePreviewResultDto {
        let counts = self.classification.counts;
        RestorePreviewResultDto {
            suggestion: self.suggestion.clone(),
            target: RestorePreviewTargetDto {
                target: self.target.clone(),
                check: RestoreTargetCheckDto {
                    code: self.check.code,
                    detail: self.check.resolved.to_string_lossy().into_owned(),
                },
            },
            new_files: counts.new_files,
            overwritten_files: counts.overwritten_files,
            kept_files: counts.kept_files,
            identical_files: counts.identical_files,
            bytes_to_write: counts.bytes_to_write,
            entries: self.classification.page(page),
            notes: self.classification.notes.clone(),
            mount_warnings: self.mount_warnings.clone(),
        }
    }
}

/// Runs a preview: suggestion and check always, the dry runs only where a preview is required
/// and the target can be written to.
pub(super) fn execute_restore_preview(
    access: &SnapshotListAccess<'_>,
    ctx: &RestoreContext,
    params: &RestoreParams,
    cancel: Option<&CancelHandle>,
    limit_bytes: u64,
) -> Result<HeldPreview, BackupRunError> {
    let target_kind = params
        .target
        .as_ref()
        .map_or(RestoreTargetKind::NewFolder, RestoreTarget::kind);
    let resolved = resolve_plan(
        access,
        &params.snapshot_id,
        &params.selection,
        target_kind,
        cancel,
    )?;
    let snapshot = resolved.snapshot;
    let plan = resolved.plan;
    let new_folder = ctx.suggestion(&snapshot);
    let suggestion = RestoreSuggestionDto {
        new_folder: new_folder.to_string_lossy().into_owned(),
        original: original_location(
            &resolved.original_folder,
            &snapshot,
            current_home_dir().as_deref(),
        ),
    };
    let target = params
        .target
        .clone()
        .unwrap_or_else(|| RestoreTarget::NewFolder {
            dir: suggestion.new_folder.clone(),
        });
    if target.is_original() && suggestion.original.mapped_dir.as_deref() != Some(target.dir()) {
        return Err(BackupRunError::InvalidTarget {
            path: target.dir().to_string(),
            reason: "not the original location of the selection".to_string(),
        });
    }
    let mut check = check_target(&target, ctx.repositories());
    if !check.resolved_is_utf8() {
        return Err(BackupRunError::InvalidTarget {
            path: check.resolved.to_string_lossy().into_owned(),
            reason: "the real path of the target folder is not valid UTF-8".to_string(),
        });
    }
    // A target in Kestic's own folders would overwrite the daemon's settings and history.
    if check.usable() && lies_inside(&check.resolved, &ctx.kestic_dirs) {
        check.code = RestoreTargetCode::KesticData;
    }
    let mut dry_run = preview_required(&target, &check) && check.usable();
    let (classification, mount_warnings) = if dry_run {
        let tree = walk_folder(access, &plan, &params.selection, cancel, limit_bytes)?;
        let reaches = |folders: &[PathBuf]| {
            writes_into_folders(&tree, &plan, &params.selection, &check.resolved, folders)
        };
        // The selection would write into a repository, or into the folders the daemon itself
        // runs on: refused without a dry run.
        let refused = if reaches(ctx.repositories()) {
            Some(RestoreTargetCode::InsideRepository)
        } else if reaches(&ctx.kestic_dirs) {
            Some(RestoreTargetCode::KesticData)
        } else {
            None
        };
        if let Some(code) = refused {
            check.code = code;
            dry_run = false;
            (PreviewClassification::empty(), Vec::new())
        } else {
            // restic leaves `uid` out of the snapshot when it is 0 (a snapshot made by root).
            let foreign_owner = snapshot.uid.unwrap_or(0) != current_uid();
            let run = PreviewRun {
                plan: &plan,
                tree: &tree,
                target: &check.resolved,
                overwrite: params.overwrite,
                foreign_owner,
                limit_bytes,
            };
            let classification = execute_preview(access, &run, cancel)?;
            // A preview that stopped at the memory limit classified nothing: no restore can
            // rely on it.
            let mount_warnings = if classification.is_too_large() {
                dry_run = false;
                Vec::new()
            } else {
                let mountinfo = ctx.mount_inspector.read_mountinfo().unwrap_or_default();
                mounts_written_into(&tree, &plan, &params.selection, &check.resolved, &mountinfo)
            };
            (classification, mount_warnings)
        }
    } else {
        (PreviewClassification::empty(), Vec::new())
    };
    Ok(HeldPreview {
        fingerprint: fingerprint(ctx, params, &target, &check),
        plan,
        suggestion,
        target,
        check,
        classification,
        mount_warnings,
        dry_run,
        backup: ctx.backup_of(&snapshot),
        used: false,
    })
}

/// The parameters a preview or a restore stands for.
pub(super) fn fingerprint(
    ctx: &RestoreContext,
    params: &RestoreParams,
    target: &RestoreTarget,
    check: &TargetCheck,
) -> PreviewFingerprint {
    PreviewFingerprint {
        destination_id: ctx.destination.id.as_str().to_string(),
        snapshot_id: params.snapshot_id.as_str().to_string(),
        selection: params.selection.clone(),
        original: target.is_original(),
        target: check.resolved.clone(),
        overwrite: params.overwrite,
    }
}

#[cfg(test)]
mod tests;
