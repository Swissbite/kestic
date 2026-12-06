// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup execution with `kestic:<backup-id>` tags, `--group-by tags`, exclude files,
//! dry-run previews, and retention (`forget`) execution.

pub mod progress;

use crate::clock::Clock;
use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, preflight_check_destination,
    preflight_check_with_restic, verify_sftp_host_key,
};
use crate::model::{
    Backup, BackupId, Destination, ModelError, RunId, RunStatus, evaluate_exclude_path,
};
use crate::mount::{
    MountInspector, SourceCheckResult, SourceMount, check_source_status_with, current_home_dir,
    mounts_below_source,
};
use crate::provider::ResolvedRestic;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticFailureKind, ResticRunError,
    ResticRuntime, ResticStreamEvent, run_restic, run_restic_reading, run_restic_streaming,
};
use crate::secrets::SecretStore;
use crate::snapshot::{
    BACKUP_TAG_PREFIX, META_TAG_PREFIX, ResticSnapshot, deserialize_null_default,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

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

fn write_exclude_file_at(
    path: &Path,
    backup: &Backup,
    destination: Option<&Destination>,
    home_dir: Option<&Path>,
) -> Result<(), BackupRunError> {
    let parent = path
        .parent()
        .expect("exclude file path always has parent directory");
    fs::create_dir_all(parent)?;

    let auto_rule = destination.and_then(|dest| {
        crate::excludes::own_repository_exclude_rule(&backup.source.path, dest, home_dir)
    });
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

struct PreviewExcludeGuard(Option<PathBuf>);

impl Drop for PreviewExcludeGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Atomically writes `backup.excludes` (plus any automatic own-repository exclude for
/// `destination`) into `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt` using explicit `home_dir`.
pub fn write_exclude_file_for_destination_with_home(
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

/// Atomically writes `backup.excludes` into `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt`.
pub fn write_exclude_file(state_dir: &Path, backup: &Backup) -> Result<PathBuf, BackupRunError> {
    let home = current_home_dir();
    write_exclude_file_with_home(state_dir, backup, home.as_deref())
}

fn build_backup_command_spec_for_exclude_path(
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
    let has_auto_exclude = crate::excludes::own_repository_exclude_rule(
        &backup.source.path,
        destination,
        home_dir.as_deref(),
    )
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
        crate::excludes::own_repository_exclude_rule(&backup.source.path, destination, home_dir)
            .is_some();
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
    check_source_available_with(backup, ctx.home_dir, ctx.inspector)?;
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;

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
    Ok(crate::destination::explain_sftp_failure(
        destination,
        res,
        runtime.ssh_config,
    ))
}

/// Size estimate for one excluded folder reported alongside backup dry-run preview.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedFolderEstimate {
    pub path: String,
    pub bytes: u64,
}

/// Result of `restic backup --dry-run -vv --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupDryRunResult {
    pub total_files: u64,
    pub total_bytes: u64,
    pub files_new: u64,
    pub files_changed: u64,
    pub files_unmodified: u64,
    pub data_added: u64,
    pub files: Vec<String>,
    pub largest_excluded_folders: Vec<ExcludedFolderEstimate>,
    /// The mount points below the source and whether the backup includes each.
    #[serde(default)]
    pub mounts: Vec<SourceMount>,
    pub cancelled: bool,
    pub transparent_command: String,
}

fn dir_size_bytes(dir: &Path, budget: &mut usize) -> u64 {
    if *budget == 0 {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut sum = 0u64;
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_file() {
            sum = sum.saturating_add(meta.len());
        } else if meta.is_dir() {
            sum = sum.saturating_add(dir_size_bytes(&entry.path(), budget));
        }
    }
    sum
}

/// Estimates largest excluded subdirectories inside `backup.source.path`.
fn compute_largest_excluded_folders(
    backup: &Backup,
    home_dir: Option<&Path>,
    max_results: usize,
) -> Vec<ExcludedFolderEstimate> {
    let root = &backup.source.path;
    if !root.is_dir() || max_results == 0 {
        return Vec::new();
    }
    let mut estimates: BTreeMap<String, u64> = BTreeMap::new();
    let mut stack = vec![root.clone()];
    let mut visited_dirs = 0usize;
    let mut size_budget = 25_000usize;

    while let Some(dir) = stack.pop() {
        if visited_dirs > 5_000 || size_budget == 0 {
            break;
        }
        visited_dirs += 1;
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            let p = entry.path();
            let p_str = p.to_string_lossy();
            let eval = evaluate_exclude_path(&backup.excludes, root, home_dir, &p_str);
            if !eval.included {
                let bytes = dir_size_bytes(&p, &mut size_budget);
                estimates.insert(p_str.into_owned(), bytes);
            } else {
                stack.push(p);
            }
        }
    }

    let mut list: Vec<ExcludedFolderEstimate> = estimates
        .into_iter()
        .map(|(path, bytes)| ExcludedFolderEstimate { path, bytes })
        .collect();
    list.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    list.truncate(max_results);
    list
}

/// Executes `restic backup --dry-run -vv --json` with identical backup arguments.
/// Writes any draft excludes to an isolated temporary preview file that is removed on completion.
pub fn execute_backup_dry_run_with<F>(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    on_event: F,
) -> Result<BackupDryRunResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    check_source_available_with(backup, ctx.home_dir, ctx.inspector)?;
    preflight_check_with_restic(destination, runtime)?;
    backup.excludes.validate()?;

    let preview_nonce = RunId::generate().map_err(|e| std::io::Error::other(e.to_string()))?;
    let preview_exclude_path = ctx
        .state_dir
        .join("excludes")
        .join(format!("{}.preview-{preview_nonce}.txt", backup.id));
    let has_auto_exclude = crate::excludes::own_repository_exclude_rule(
        &backup.source.path,
        destination,
        ctx.home_dir,
    )
    .is_some();
    let _preview_guard = if backup.excludes.has_exclude_file_entries() || has_auto_exclude {
        write_exclude_file_at(
            &preview_exclude_path,
            backup,
            Some(destination),
            ctx.home_dir,
        )?;
        PreviewExcludeGuard(Some(preview_exclude_path.clone()))
    } else {
        PreviewExcludeGuard(None)
    };

    let mut spec = build_backup_command_spec_for_exclude_path(
        backup,
        destination,
        runtime.resolved,
        runtime.kestic_binary,
        &preview_exclude_path,
        true,
        has_auto_exclude,
    )
    .with_cache_dir(runtime.cache_dir);
    spec.low_priority = false;

    run_dry_run_spec(backup, destination, runtime, ctx, &spec, on_event)
}

/// Runs `restic backup --dry-run -vv --json` for an unsaved onboarding draft against an
/// ephemeral local repository under `$XDG_RUNTIME_DIR/kestic/` (mode `0700`, throwaway password
/// file `0600`, cleaned up on `Drop`). Never touches any real destination or `config.toml`.
pub fn execute_ephemeral_backup_dry_run<F>(
    source_path: &Path,
    excludes: crate::model::ExcludeRules,
    destination_local_path: Option<&Path>,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    on_event: F,
) -> Result<BackupDryRunResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    use crate::excludes::own_repository_exclude_rule;
    use crate::keys::files::KeyRuntimeDir;
    use crate::keys::recovery_kit::new_kit_passphrase;
    use crate::model::{DestinationKind, Source};
    use crate::restic::remove_inherited_restic_access;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    struct EphemeralDirGuard(PathBuf);
    impl Drop for EphemeralDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    excludes.validate()?;

    if ctx.cancel.is_some_and(CancelHandle::is_cancelled) {
        return Ok(BackupDryRunResult {
            cancelled: true,
            ..Default::default()
        });
    }

    let key_rt = KeyRuntimeDir::open(runtime.runtime_dir.map(Path::as_os_str))
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let parent_dir = key_rt
        .password_dir()
        .parent()
        .ok_or_else(|| std::io::Error::other("missing kestic runtime dir"))?;

    let nonce = RunId::generate().map_err(|e| std::io::Error::other(e.to_string()))?;
    let ephemeral_root = parent_dir.join(format!("kestic-draft-{nonce}"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&ephemeral_root)?;
    let _ephemeral_guard = EphemeralDirGuard(ephemeral_root.clone());

    let repo_dir = ephemeral_root.join("repo");
    let cache_dir = ephemeral_root.join("cache");
    let pw_file = ephemeral_root.join("pw");
    let exclude_file = ephemeral_root.join("excludes.txt");

    let passphrase = new_kit_passphrase().map_err(|e| std::io::Error::other(e.to_string()))?;
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&pw_file)?;
        f.write_all(passphrase.as_bytes())?;
    }

    let mut init_cmd = std::process::Command::new(&runtime.resolved.binary);
    init_cmd
        .arg("init")
        .arg("-r")
        .arg(&repo_dir)
        .arg("--password-file")
        .arg(&pw_file)
        .env("RESTIC_CACHE_DIR", &cache_dir);
    remove_inherited_restic_access(&mut init_cmd);
    init_cmd.env_remove("RESTIC_PASSWORD_COMMAND");
    let init_out = init_cmd.output()?;
    if !init_out.status.success() {
        return Err(std::io::Error::other(format!(
            "ephemeral restic init failed: {}",
            String::from_utf8_lossy(&init_out.stderr).trim()
        ))
        .into());
    }

    if ctx.cancel.is_some_and(CancelHandle::is_cancelled) {
        return Ok(BackupDryRunResult {
            cancelled: true,
            ..Default::default()
        });
    }

    let mut trailing_excludes = Vec::new();
    if let Some(local_dest) = destination_local_path {
        let local_d = Destination::new(
            "Local",
            DestinationKind::Local {
                path: local_dest.to_path_buf(),
            },
        )
        .map_err(|e| std::io::Error::other(e.to_string()))?;
        if let Some(norm) = own_repository_exclude_rule(source_path, &local_d, ctx.home_dir) {
            trailing_excludes.push(norm);
        }
    }
    let ephemeral_d = Destination::new(
        "EphemeralRoot",
        DestinationKind::Local {
            path: ephemeral_root,
        },
    )
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    if let Some(norm) = own_repository_exclude_rule(source_path, &ephemeral_d, ctx.home_dir) {
        trailing_excludes.push(norm);
    }

    let destination = Destination::new("Ephemeral", DestinationKind::Local { path: repo_dir })
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut backup = Backup::new("Draft", Source::folder(source_path), destination.id.clone())
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    backup.excludes = excludes;

    check_source_available_with(&backup, ctx.home_dir, ctx.inspector)?;

    let has_auto_exclude = !trailing_excludes.is_empty();
    let has_entries = backup.excludes.has_exclude_file_entries() || has_auto_exclude;
    if has_entries {
        write_exclude_file_at(&exclude_file, &backup, Some(&destination), ctx.home_dir)?;
        if !trailing_excludes.is_empty() {
            let mut f = OpenOptions::new().append(true).open(&exclude_file)?;
            for rule in &trailing_excludes {
                writeln!(f, "{}", crate::excludes::folder_rule_line(rule))?;
            }
        }
    }

    let mut spec = build_backup_command_spec_for_exclude_path(
        &backup,
        &destination,
        runtime.resolved,
        runtime.kestic_binary,
        &exclude_file,
        true,
        has_auto_exclude,
    )
    .with_cache_dir(Some(cache_dir.as_path()));
    spec.low_priority = false;
    spec.password_file_override = Some(pw_file);

    run_dry_run_spec(&backup, &destination, runtime, ctx, &spec, on_event)
}

fn run_dry_run_spec<F>(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    spec: &ResticCommandSpec,
    mut on_event: F,
) -> Result<BackupDryRunResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    let transparent_command = format!(
        "{} {}",
        spec.restic_binary.display(),
        spec.subcommand_args.join(" ")
    );

    let mut files = Vec::new();
    let mut scan_total_files = 0u64;
    let mut scan_total_bytes = 0u64;

    let res = runtime.run(spec, destination, ctx.cancel, ctx.extra_env, |ev| {
        if let ResticStreamEvent::VerboseStatus(vs) = ev {
            if vs.action == "scan_finished" {
                if let Some(tf) = vs.total_files {
                    scan_total_files = tf;
                }
                if let Some(ds) = vs.data_size {
                    scan_total_bytes = ds;
                }
            } else if !vs.item.is_empty() && !vs.item.ends_with('/') {
                files.push(vs.item.clone());
            }
        }
        on_event(ev);
    })?;

    if res.presentation.status == RunStatus::Cancelled {
        return Ok(BackupDryRunResult {
            cancelled: true,
            transparent_command,
            ..Default::default()
        });
    }

    check_command_succeeded(&res)?;

    let (total_files, total_bytes, files_new, files_changed, files_unmodified, data_added) =
        if let Some(stats) = &res.stats {
            (
                stats.total_files_processed,
                stats.total_bytes_processed,
                stats.files_new,
                stats.files_changed,
                stats.files_unmodified,
                stats.data_added,
            )
        } else {
            (
                scan_total_files.max(files.len() as u64),
                scan_total_bytes,
                files.len() as u64,
                0,
                0,
                0,
            )
        };

    let largest_excluded_folders = compute_largest_excluded_folders(backup, ctx.home_dir, 10);
    let mounts = ctx.inspector.read_mountinfo().map_or_else(
        |_| Vec::new(),
        |info| mounts_below_source(&backup.source.path, &info, backup.excludes.one_file_system),
    );

    Ok(BackupDryRunResult {
        total_files,
        total_bytes,
        files_new,
        files_changed,
        files_unmodified,
        data_added,
        files,
        largest_excluded_folders,
        mounts,
        cancelled: false,
        transparent_command,
    })
}

/// Builds the plan of a retention run, `restic forget --tag kestic:<backup-id> --group-by tags
/// --keep-… --dry-run --no-lock`: the preview and the run use the same plan. Never passes
/// `--unsafe-allow-remove-all`.
pub fn build_forget_plan_command_spec(
    backup: &Backup,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    backup.retention.validate()?;

    let mut args = vec![
        "forget".to_string(),
        "--tag".to_string(),
        backup.tag(),
        "--group-by".to_string(),
        "tags".to_string(),
    ];
    args.extend(backup.retention.to_forget_args());
    args.push("--dry-run".to_string());
    args.push("--no-lock".to_string());

    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.low_priority = false;
    Ok(spec)
}

/// Builds `restic forget <id…>`, which removes exactly the snapshots `ids` (full IDs, 64 hex
/// digits) and nothing else: no rules and no filter.
pub fn build_forget_ids_command_spec(
    destination: &Destination,
    ids: &[String],
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    if ids.is_empty() {
        return Err(
            ModelError::InvalidBackup("forget needs at least one snapshot ID".into()).into(),
        );
    }
    if let Some(bad) = ids.iter().find(|id| !is_full_snapshot_id(id)) {
        return Err(ModelError::InvalidBackup(format!("not a full snapshot ID: {bad:?}")).into());
    }
    let args = forget_ids_args(ids);
    Ok(ResticCommandSpec::for_destination(
        &resolved.binary,
        kestic_binary,
        destination,
        args,
    ))
}

/// The arguments of `restic forget <id…>`.
pub(crate) fn forget_ids_args(ids: &[String]) -> Vec<String> {
    std::iter::once("forget".to_string())
        .chain(ids.iter().cloned())
        .collect()
}

/// A full restic snapshot ID: 64 lowercase hex digits.
fn is_full_snapshot_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether the retention of `backup_id` may remove `snap`: its only `kestic:` tag is the
/// backup's own, and it is no metadata snapshot. A snapshot with more than one `kestic:` tag
/// (another backup's, the same one twice, or one without an ID) is kept.
fn removable_by(snap: &ResticSnapshot, backup_id: &BackupId) -> bool {
    let own = format!("{BACKUP_TAG_PREFIX}{backup_id}");
    let mut backup_tags = snap
        .tags
        .iter()
        .filter(|t| t.starts_with(BACKUP_TAG_PREFIX));
    let only_own = backup_tags.next() == Some(&own) && backup_tags.next().is_none();
    only_own && !snap.is_meta()
}

/// Single snapshot verdict (keep or remove) in `restic forget --dry-run --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetPreviewSnapshot {
    pub snapshot_id: String,
    pub short_id: String,
    pub time: String,
    pub hostname: String,
    pub paths: Vec<String>,
    /// `"keep"` or `"remove"`.
    pub action: String,
    /// Matched reasons from restic (`Reasons`), e.g. `"daily snapshot"`.
    pub reasons: Vec<String>,
}

/// Parsed preview of `restic forget --dry-run --no-lock --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetPreviewResult {
    pub backup_id: String,
    pub snapshots: Vec<ForgetPreviewSnapshot>,
    pub keep_count: usize,
    pub remove_count: usize,
}

impl ForgetPreviewResult {
    /// Full IDs of the snapshots to remove, newest first.
    pub fn removal_ids(&self) -> Vec<String> {
        self.snapshots
            .iter()
            .filter(|s| s.action == "remove")
            .map(|s| s.snapshot_id.clone())
            .collect()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawForgetReason {
    snapshot: Option<ResticSnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    matches: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawForgetGroup {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    keep: Vec<ResticSnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    remove: Vec<ResticSnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    reasons: Vec<RawForgetReason>,
}

fn forget_preview_snapshot(
    snap: ResticSnapshot,
    action: &str,
    reasons: Vec<String>,
) -> ForgetPreviewSnapshot {
    let short_id = snap
        .short_id
        .unwrap_or_else(|| snap.id.chars().take(8).collect());
    ForgetPreviewSnapshot {
        snapshot_id: snap.id,
        short_id,
        time: snap.time.to_string(),
        hostname: snap.hostname.unwrap_or_default(),
        paths: snap.paths,
        action: action.to_string(),
        reasons,
    }
}

/// Parses JSON array lines emitted by `restic forget --json` (tolerant parsing). A snapshot
/// restic would remove stays `keep` unless the retention of `backup_id` may remove it
/// (only its own `kestic:` tag).
pub fn parse_forget_json_output(
    backup_id: &BackupId,
    log_lines: &[String],
) -> Result<ForgetPreviewResult, serde_json::Error> {
    let mut result = ForgetPreviewResult {
        backup_id: backup_id.as_str().to_string(),
        snapshots: Vec::new(),
        keep_count: 0,
        remove_count: 0,
    };

    for line in log_lines {
        let trimmed = line.trim();
        if !trimmed.starts_with('[') {
            continue;
        }
        let groups: Vec<RawForgetGroup> = serde_json::from_str(trimmed)?;
        for group in groups {
            let mut reasons_by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for r in group.reasons {
                if let Some(snap) = r.snapshot {
                    reasons_by_id.insert(snap.id, r.matches);
                }
            }

            for snap in group.keep {
                let reasons = reasons_by_id.remove(&snap.id).unwrap_or_default();
                result.keep_count += 1;
                result
                    .snapshots
                    .push(forget_preview_snapshot(snap, "keep", reasons));
            }

            for snap in group.remove {
                let action = if removable_by(&snap, backup_id) {
                    result.remove_count += 1;
                    "remove"
                } else {
                    result.keep_count += 1;
                    "keep"
                };
                result
                    .snapshots
                    .push(forget_preview_snapshot(snap, action, Vec::new()));
            }
        }
        break;
    }

    // Sort newest first using parsed RFC 3339 timestamps (handling differing offsets/precision).
    result.snapshots.sort_by(|a, b| {
        let ta = OffsetDateTime::parse(&a.time, &Rfc3339).ok();
        let tb = OffsetDateTime::parse(&b.time, &Rfc3339).ok();
        match (ta, tb) {
            (Some(pa), Some(pb)) => pb.cmp(&pa),
            _ => b.time.cmp(&a.time),
        }
        .then_with(|| a.snapshot_id.cmp(&b.snapshot_id))
    });
    Ok(result)
}

/// Runs the plan `restic forget --dry-run --no-lock` for the retention preview.
pub fn execute_forget_dry_run_with(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ForgetPreviewResult, BackupRunError> {
    preflight_check_with_restic(destination, runtime)?;
    let res = run_forget_plan(backup, destination, runtime, cancel, extra_env)?;
    if res.presentation.status == RunStatus::Cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(&res)?;
    read_forget_plan(&backup.id, &res)
}

fn run_forget_plan(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError> {
    let spec = build_forget_plan_command_spec(
        backup,
        destination,
        runtime.resolved,
        runtime.kestic_binary,
    )?
    .with_cache_dir(runtime.cache_dir);
    Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
}

/// Reads the plan from the JSON line as restic wrote it: redacting a secret that happens to
/// equal a tag or part of an ID would change the data.
fn read_forget_plan(
    backup_id: &BackupId,
    res: &ResticExecutionResult,
) -> Result<ForgetPreviewResult, BackupRunError> {
    if res.stdout_json_array.is_none() && !res.log_lines.iter().all(|l| l.trim().is_empty()) {
        return Err(BackupRunError::Io(std::io::Error::new(
            ErrorKind::InvalidData,
            "restic forget exited 0 without a JSON plan",
        )));
    }
    let lines: Vec<String> = res
        .stdout_json_array
        .iter()
        .map(|line| line.0.clone())
        .collect();
    Ok(parse_forget_json_output(backup_id, &lines)?)
}

/// One retention run of a backup: the plan, then one `restic forget <id…>` with the snapshots
/// the plan removes, when there are any.
#[derive(Debug)]
pub struct RetentionRun {
    pub plan: ResticExecutionResult,
    pub forget: Option<ResticExecutionResult>,
    /// The snapshot IDs passed to `forget`; empty when it did not run.
    pub forget_ids: Vec<String>,
    /// Cancelled during the plan, before `forget`, or during `forget` before it could finish.
    pub cancelled: bool,
    /// Why no `forget` could follow a plan that ran: its output was unreadable, or `forget`
    /// could not be started.
    pub error: Option<BackupRunError>,
}

impl RetentionRun {
    /// The restic calls in the order they ran.
    pub fn results(&self) -> impl Iterator<Item = &ResticExecutionResult> {
        std::iter::once(&self.plan).chain(self.forget.as_ref())
    }

    /// The call that decides the outcome: `forget` when it ran, else the plan.
    pub fn last(&self) -> &ResticExecutionResult {
        self.forget.as_ref().unwrap_or(&self.plan)
    }

    /// Whether the retention is done: not cancelled, no error and the deciding call ended with
    /// exit 0.
    pub fn succeeded(&self) -> bool {
        !self.cancelled && self.error.is_none() && self.last().exit_code == 0
    }

    /// Number of snapshots removed; `None` unless the run succeeded.
    pub fn removed_count(&self) -> Option<u64> {
        if !self.succeeded() {
            return None;
        }
        u64::try_from(self.forget_ids.len()).ok()
    }
}

/// Runs the retention of `backup`: the plan, then `forget <id…>` with its remove list
/// ([`ForgetPreviewResult::removal_ids`]); no `forget` when the list is empty, the plan failed
/// or the run was cancelled. Once the plan ran, every later error is kept in
/// [`RetentionRun::error`], so the plan stays on record.
pub fn execute_retention(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<RetentionRun, BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    let plan = run_forget_plan(backup, destination, runtime, cancel, extra_env)?;
    let mut run = RetentionRun {
        cancelled: plan.cancelled,
        plan,
        forget: None,
        forget_ids: Vec::new(),
        error: None,
    };
    if run.cancelled || run.plan.exit_code != 0 {
        return Ok(run);
    }
    let ids = match read_forget_plan(&backup.id, &run.plan) {
        Ok(plan) => plan.removal_ids(),
        Err(err) => {
            run.error = Some(err);
            return Ok(run);
        }
    };
    if ids.is_empty() {
        return Ok(run);
    }
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        run.cancelled = true;
        return Ok(run);
    }
    let forget =
        build_forget_ids_command_spec(destination, &ids, runtime.resolved, runtime.kestic_binary)
            .and_then(|spec| {
                let spec = spec.with_cache_dir(runtime.cache_dir);
                Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
            });
    run.forget_ids = ids;
    match forget {
        Ok(forget) => {
            run.cancelled = forget.cancelled && forget.exit_code != 0;
            run.forget = Some(forget);
        }
        Err(err) => run.error = Some(err),
    }
    Ok(run)
}

/// Helper distinguishing Exit 11 (exclusive lock contention during `forget`).
pub fn is_forget_lock_failure(res: &ResticExecutionResult) -> bool {
    res.exit_code == 11 || res.presentation.kind == ResticFailureKind::RepositoryLocked
}

/// Lists all snapshots in `destination` belonging strictly to `backup_id` (`kestic:<backup-id>`).
pub fn list_snapshots_for_backup(
    backup_id: &BackupId,
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    let filter = [
        "--tag".to_string(),
        format!("{BACKUP_TAG_PREFIX}{backup_id}"),
    ];
    run_snapshots_listing(access, &filter)
}

/// Lists the metadata snapshots of `backup_id` (tag `kestic-meta:<id>`).
pub fn list_meta_snapshots_for_backup(
    backup_id: &BackupId,
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    let filter = ["--tag".to_string(), format!("{META_TAG_PREFIX}{backup_id}")];
    run_snapshots_listing(access, &filter)
}

/// What a `restic snapshots` call needs to reach a destination.
pub struct SnapshotListAccess<'a> {
    pub destination: &'a Destination,
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub secret_store: &'a dyn SecretStore,
    pub clock: &'a dyn Clock,
    pub extra_env: &'a [(&'a str, &'a str)],
    /// The session's `$XDG_RUNTIME_DIR` (see [`ResticRuntime::runtime_dir`]).
    pub runtime_dir: Option<&'a Path>,
    /// The ssh configuration file (see [`ResticRuntime::ssh_config`]).
    pub ssh_config: Option<&'a Path>,
}

/// CPU and IO priority of a restic call that reads or restores snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Priority {
    /// A query or a dry run the user waits for.
    Normal,
    /// A restore run.
    Low,
}

/// The restic call of `args` in the destination of `access`.
fn spec_for(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
) -> ResticCommandSpec {
    let mut spec = ResticCommandSpec::for_destination(
        &access.resolved.binary,
        access.kestic_binary,
        access.destination,
        args,
    )
    .with_ssh_config(access.ssh_config);
    spec.low_priority = priority == Priority::Low;
    spec
}

/// The arguments of `restic snapshots` with the extra `filter` arguments.
pub(crate) fn snapshots_args(filter: &[String]) -> Vec<String> {
    let mut args = vec!["snapshots".to_string(), "--no-lock".to_string()];
    args.extend(filter.iter().cloned());
    args
}

/// A call cancelled before restic started (e.g. while the destination was checked) starts no
/// process.
fn refuse_if_cancelled(cancel: Option<&CancelHandle>) -> Result<(), BackupRunError> {
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(BackupRunError::Cancelled);
    }
    Ok(())
}

/// A restic call that was cancelled while it ran is `Cancelled`.
fn unless_cancelled(res: ResticExecutionResult) -> Result<ResticExecutionResult, BackupRunError> {
    if res.cancelled {
        return Err(BackupRunError::Cancelled);
    }
    Ok(res)
}

/// Runs restic with `args` at normal priority, handing every stdout line unredacted to
/// `on_line`; a cancelled call is `Cancelled`. Whether restic succeeded is left to the caller.
pub(crate) fn run_streaming(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, BackupRunError> {
    run_streaming_at(access, args, Priority::Normal, cancel, on_line)
}

/// [`run_streaming`] at `priority`.
pub(crate) fn run_streaming_at(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, BackupRunError> {
    unless_cancelled(run_streaming_to_end(
        access, args, priority, cancel, on_line,
    )?)
}

/// [`run_streaming_at`], but a call cancelled while restic ran returns its result (with
/// `cancelled` set), so the caller keeps what restic reported until then. A call cancelled
/// before it starts is `Cancelled`.
pub(crate) fn run_streaming_to_end(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, BackupRunError> {
    refuse_if_cancelled(cancel)?;
    Ok(run_restic_streaming(
        &spec_for(access, args, priority),
        access.destination,
        Some(access.secret_store),
        access.clock,
        cancel,
        access.extra_env,
        on_line,
    )?)
}

/// Runs restic with `args` at normal priority and hands its whole stdout to `read` as a stream;
/// a cancelled call is `Cancelled`. Whether restic succeeded is left to the caller.
pub(crate) fn run_reading(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    cancel: Option<&CancelHandle>,
    read: &mut dyn FnMut(&mut dyn BufRead),
) -> Result<ResticExecutionResult, BackupRunError> {
    refuse_if_cancelled(cancel)?;
    let res = run_restic_reading(
        &spec_for(access, args, Priority::Normal),
        access.destination,
        Some(access.secret_store),
        access.clock,
        cancel,
        access.extra_env,
        read,
    )?;
    unless_cancelled(res)
}

/// Lists every snapshot in a destination with one `restic snapshots` call, without any tag
/// filter (backup, metadata and foreign snapshots alike).
pub fn list_destination_snapshots(
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    run_snapshots_listing(access, &[])
}

fn run_snapshots_listing(
    access: &SnapshotListAccess<'_>,
    filter: &[String],
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    preflight_check_with_restic(
        access.destination,
        &ResticRuntime {
            resolved: access.resolved,
            kestic_binary: access.kestic_binary,
            secret_store: access.secret_store,
            clock: access.clock,
            cache_dir: None,
            runtime_dir: access.runtime_dir,
            ssh_config: access.ssh_config,
        },
    )?;

    let spec = spec_for(access, snapshots_args(filter), Priority::Normal);

    let res = run_restic(
        &spec,
        access.destination,
        Some(access.secret_store),
        access.clock,
        None,
        access.extra_env,
        |_| {},
    )?;

    check_command_succeeded(&res)?;

    // `restic snapshots --json` outputs a JSON array line.
    match &res.stdout_json_array {
        Some(line) => Ok(serde_json::from_str(line.0.trim())?),
        None => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A restic call cancelled before it starts spawns no process: with a restic binary that
    /// does not exist, it ends as cancelled, not with the error of a failed start.
    #[test]
    fn cancelled_call_starts_no_restic() {
        use crate::clock::FakeClock;
        use crate::model::DestinationKind;
        use crate::secrets::InMemorySecretStore;

        let tmp = tempfile::TempDir::new().expect("tempdir");
        let resolved = ResolvedRestic {
            binary: tmp.path().join("no-such-restic"),
            version: semver::Version::new(0, 18, 0),
        };
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: tmp.path().join("repo"),
            },
        )
        .expect("dest");
        let store = InMemorySecretStore::default();
        let clock = FakeClock::new(time::macros::datetime!(2026-11-15 14:32:00 UTC));
        let kestic_bin = tmp.path().join("kestic");
        let access = SnapshotListAccess {
            destination: &dest,
            resolved: &resolved,
            kestic_binary: &kestic_bin,
            secret_store: &store,
            clock: &clock,
            extra_env: &[],
            runtime_dir: Some(kestic_test_support::runtime_dir::private_runtime_dir()),
            ssh_config: None,
        };
        let cancel = CancelHandle::new();
        cancel.cancel();
        let streamed = run_streaming_at(
            &access,
            vec!["version".to_string()],
            Priority::Low,
            Some(&cancel),
            &mut |_| {},
        );
        assert!(
            matches!(streamed, Err(BackupRunError::Cancelled)),
            "streaming: {:?}",
            streamed.map(|r| r.exit_code)
        );
        let read = run_reading(
            &access,
            vec!["version".to_string()],
            Some(&cancel),
            &mut |_| {},
        );
        assert!(
            matches!(read, Err(BackupRunError::Cancelled)),
            "reading: {:?}",
            read.map(|r| r.exit_code)
        );
    }
}
