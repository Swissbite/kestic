// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup execution, exclude-file generation, and backup command-spec construction.

use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, explain_sftp_failure, preflight_check_destination,
    verify_sftp_host_key,
};
use crate::excludes::own_repository_exclude_rule;
use crate::model::{Backup, BackupId, Destination, ModelError, RunId, RunStatus};
use crate::mount::{MountInspector, SourceCheckResult, check_source_status_with, current_home_dir};
use crate::provider::ResolvedRestic;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticRunError, ResticRuntime,
    ResticStreamEvent,
};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors occurring when preparing or running a backup, dry-run, or `forget`.
#[derive(Debug, Error)]
pub enum BackupRunError {
    #[error("unable to determine XDG_STATE_HOME or HOME for state directory")]
    MissingStateDir,
    #[error("source unavailable: {0:?}")]
    SourceUnavailable(SourceCheckResult),
    #[error(transparent)]
    InvalidModel(#[from] ModelError),
    #[error(transparent)]
    Destination(#[from] DestinationError),
    #[error(transparent)]
    Runner(#[from] ResticRunError),
    #[error("failed to parse JSON from restic: {0}")]
    SnapshotParse(#[from] serde_json::Error),
    #[error("operation cancelled")]
    Cancelled,
    #[error("path not found in the snapshot: {0}")]
    PathNotInSnapshot(String),
    /// A restore target refused before anything is written; `path` is the folder concerned.
    #[error("invalid restore target {path}: {reason}")]
    InvalidTarget { path: String, reason: String },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Resolves the canonical Kestic state directory (`$XDG_STATE_HOME/kestic`).
pub fn default_state_dir() -> Result<PathBuf, BackupRunError> {
    let base = if let Some(xdg) = env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg)
    } else if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(home).join(".local").join("state")
    } else {
        return Err(BackupRunError::MissingStateDir);
    };
    Ok(base.join("kestic"))
}

/// Returns `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt`.
pub fn exclude_file_path(state_dir: &Path, backup_id: &BackupId) -> PathBuf {
    state_dir.join("excludes").join(format!("{backup_id}.txt"))
}

pub(super) fn write_exclude_file_at(
    path: &Path,
    backup: &Backup,
    destination: Option<&Destination>,
    home_dir: Option<&Path>,
) -> Result<(), BackupRunError> {
    let parent = path
        .parent()
        .expect("exclude file path always has parent directory");
    fs::create_dir_all(parent)?;

    let auto_rule = destination
        .and_then(|dest| own_repository_exclude_rule(&backup.source.path, dest, home_dir));
    let content = backup
        .excludes
        .to_exclude_file_contents_with_auto(home_dir, auto_rule.as_deref());
    let nonce = RunId::generate().map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = parent.join(format!(".{}.{nonce}.tmp", backup.id));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res?;
    Ok(())
}

pub(super) struct PreviewExcludeGuard(pub(super) Option<PathBuf>);

impl Drop for PreviewExcludeGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Atomically writes `backup.excludes` (plus any automatic own-repository exclude for
/// `destination`) into `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt` using explicit `home_dir`.
fn write_exclude_file_for_destination_with_home(
    state_dir: &Path,
    backup: &Backup,
    destination: Option<&Destination>,
    home_dir: Option<&Path>,
) -> Result<PathBuf, BackupRunError> {
    let path = exclude_file_path(state_dir, &backup.id);
    write_exclude_file_at(&path, backup, destination, home_dir)?;
    Ok(path)
}

/// Atomically writes `backup.excludes` (plus any automatic own-repository exclude for
/// `destination`) into `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt`.
pub fn write_exclude_file_for_destination(
    state_dir: &Path,
    backup: &Backup,
    destination: Option<&Destination>,
) -> Result<PathBuf, BackupRunError> {
    let home = current_home_dir();
    write_exclude_file_for_destination_with_home(state_dir, backup, destination, home.as_deref())
}

/// Atomically writes `backup.excludes` into `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt`
/// using explicit `home_dir`.
pub fn write_exclude_file_with_home(
    state_dir: &Path,
    backup: &Backup,
    home_dir: Option<&Path>,
) -> Result<PathBuf, BackupRunError> {
    write_exclude_file_for_destination_with_home(state_dir, backup, None, home_dir)
}

pub(super) fn build_backup_command_spec_for_exclude_path(
    backup: &Backup,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
    exclude_path: &Path,
    dry_run: bool,
    has_auto_exclude: bool,
) -> ResticCommandSpec {
    let mut args = vec![
        "backup".to_string(),
        "--tag".to_string(),
        backup.tag(),
        "--group-by".to_string(),
        "tags".to_string(),
    ];

    if backup.excludes.has_exclude_file_entries() || has_auto_exclude {
        if backup.excludes.ignore_case {
            args.push("--iexclude-file".to_string());
        } else {
            args.push("--exclude-file".to_string());
        }
        args.push(exclude_path.to_string_lossy().into_owned());
    }
    if backup.excludes.exclude_caches {
        args.push("--exclude-caches".to_string());
    }
    if backup.excludes.one_file_system {
        args.push("--one-file-system".to_string());
    }
    if let Some(ref larger) = backup.excludes.exclude_larger_than {
        let trimmed = larger.trim();
        if !trimmed.is_empty() {
            args.push("--exclude-larger-than".to_string());
            args.push(trimmed.to_string());
        }
    }
    for marker in &backup.excludes.exclude_if_present {
        let trimmed = marker.trim();
        if !trimmed.is_empty() {
            args.push("--exclude-if-present".to_string());
            args.push(trimmed.to_string());
        }
    }
    if dry_run {
        args.push("--dry-run".to_string());
        args.push("-vv".to_string());
    }

    args.push("--".to_string());
    args.push(backup.source.path.to_string_lossy().into_owned());

    ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args)
}

/// Builds the [`ResticCommandSpec`] for displaying `backup` (or `backup --dry-run -vv`) without
/// writing an exclude file to `state_dir`.
pub(crate) fn build_backup_command_spec_for_display(
    backup: &Backup,
    destination: &Destination,
    state_dir: &Path,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
    dry_run: bool,
) -> Result<ResticCommandSpec, BackupRunError> {
    backup.excludes.validate()?;
    let home_dir = current_home_dir();
    let has_auto_exclude =
        own_repository_exclude_rule(&backup.source.path, destination, home_dir.as_deref())
            .is_some();
    let exclude_path = exclude_file_path(state_dir, &backup.id);
    let mut spec = build_backup_command_spec_for_exclude_path(
        backup,
        destination,
        resolved,
        kestic_binary,
        &exclude_path,
        dry_run,
        has_auto_exclude,
    );
    if dry_run {
        spec.low_priority = false;
    }
    Ok(spec)
}

/// Builds the [`ResticCommandSpec`] for running a backup.
pub fn build_backup_command_spec_with_home(
    backup: &Backup,
    destination: &Destination,
    state_dir: &Path,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
    home_dir: Option<&Path>,
) -> Result<ResticCommandSpec, BackupRunError> {
    backup.excludes.validate()?;
    let has_auto_exclude =
        own_repository_exclude_rule(&backup.source.path, destination, home_dir).is_some();
    let exclude_path = write_exclude_file_for_destination_with_home(
        state_dir,
        backup,
        Some(destination),
        home_dir,
    )?;
    Ok(build_backup_command_spec_for_exclude_path(
        backup,
        destination,
        resolved,
        kestic_binary,
        &exclude_path,
        false,
        has_auto_exclude,
    ))
}

/// Builds the [`ResticCommandSpec`] for running a backup.
pub fn build_backup_command_spec(
    backup: &Backup,
    destination: &Destination,
    state_dir: &Path,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    let home = current_home_dir();
    build_backup_command_spec_with_home(
        backup,
        destination,
        state_dir,
        resolved,
        kestic_binary,
        home.as_deref(),
    )
}

/// Checks whether the backup source is currently available using a custom [`MountInspector`].
pub fn check_source_available_with(
    backup: &Backup,
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
) -> Result<(), BackupRunError> {
    match check_source_status_with(backup, home_dir, inspector) {
        SourceCheckResult::Available => Ok(()),
        other => Err(BackupRunError::SourceUnavailable(other)),
    }
}

/// Execution context for running or dry-running a backup with an explicit [`MountInspector`].
pub struct BackupExecutionContext<'a> {
    pub state_dir: &'a Path,
    pub home_dir: Option<&'a Path>,
    pub inspector: &'a dyn MountInspector,
    pub cancel: Option<&'a CancelHandle>,
    pub extra_env: &'a [(&'a str, &'a str)],
}

/// Turns a restic run that ended in an error into the matching [`BackupRunError`].
pub(crate) fn check_command_succeeded(res: &ResticExecutionResult) -> Result<(), BackupRunError> {
    if res.presentation.status == RunStatus::Error {
        return Err(BackupRunError::Destination(
            DestinationError::CommandFailed {
                exit_code: res.exit_code,
                message: res.presentation.detail_or_summary(),
                kind: res.presentation.kind.clone(),
            },
        ));
    }
    Ok(())
}

/// Executes a backup run using explicit [`BackupExecutionContext`].
pub fn execute_backup_with_inspector<F>(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    on_event: F,
) -> Result<ResticExecutionResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    execute_backup_inner(backup, destination, runtime, ctx, true, on_event)
}

/// Like [`execute_backup_with_inspector`], without re-running `ssh-keyscan` when the caller
/// already verified the SFTP host key in the same run.
pub fn execute_backup_after_host_key_check<F>(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    on_event: F,
) -> Result<ResticExecutionResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    execute_backup_inner(backup, destination, runtime, ctx, false, on_event)
}

fn execute_backup_inner<F>(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    verify_host_key: bool,
    on_event: F,
) -> Result<ResticExecutionResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    check_source_available_with(backup, ctx.home_dir, ctx.inspector)?;
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    if verify_host_key {
        verify_sftp_host_key(destination, runtime.ssh_config)?;
    }

    let spec = build_backup_command_spec_with_home(
        backup,
        destination,
        ctx.state_dir,
        runtime.resolved,
        runtime.kestic_binary,
        ctx.home_dir,
    )?
    .with_cache_dir(runtime.cache_dir);
    let res = runtime.run(&spec, destination, ctx.cancel, ctx.extra_env, on_event)?;
    Ok(explain_sftp_failure(destination, res, runtime.ssh_config))
}
