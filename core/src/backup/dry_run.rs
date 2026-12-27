// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup dry-run preview execution (`restic backup --dry-run -vv --json`) and excluded-folder
//! size estimation.

use super::run::{
    BackupExecutionContext, BackupRunError, PreviewExcludeGuard,
    build_backup_command_spec_for_exclude_path, check_command_succeeded,
    check_source_available_with, write_exclude_file_at,
};
use crate::destination::preflight_check_with_restic;
use crate::excludes::{folder_rule_line, own_repository_exclude_rule};
use crate::keys::files::KeyRuntimeDir;
use crate::keys::recovery_kit::new_kit_passphrase;
use crate::model::{
    Backup, Destination, DestinationKind, ExcludeRules, RunId, RunStatus, Source,
    evaluate_exclude_path,
};
use crate::mount::{SourceMount, SourceMountState, mounts_below_source, normalize_lexical_path};
use crate::process::bounded_command;
use crate::restic::command_kinds::for_display;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticRuntime, ResticStreamEvent,
    remove_inherited_restic_access,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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
    let has_auto_exclude =
        own_repository_exclude_rule(&backup.source.path, destination, ctx.home_dir).is_some();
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
    excludes: ExcludeRules,
    destination_local_path: Option<&Path>,
    runtime: &ResticRuntime<'_>,
    ctx: &BackupExecutionContext<'_>,
    on_event: F,
) -> Result<BackupDryRunResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    struct EphemeralDirGuard(PathBuf);
    impl Drop for EphemeralDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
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
    DirBuilder::new().mode(0o700).create(&ephemeral_root)?;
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

    let mut init_cmd = Command::new(&runtime.resolved.binary);
    init_cmd
        .arg("init")
        .arg("-r")
        .arg(&repo_dir)
        .arg("--password-file")
        .arg(&pw_file)
        .env("RESTIC_CACHE_DIR", &cache_dir);
    remove_inherited_restic_access(&mut init_cmd);
    init_cmd.env_remove("RESTIC_PASSWORD_COMMAND");
    let init_out = bounded_command::output_within(init_cmd, Duration::from_secs(30))?;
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
                writeln!(f, "{}", folder_rule_line(rule))?;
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
    let transparent_command = format_dry_run_transparent_command(spec);

    let mut files = Vec::new();
    let mut included_dirs = Vec::new();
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
            } else if !vs.item.is_empty() {
                if let Some(dir) = vs.item.strip_suffix('/') {
                    let dir = if dir.is_empty() { "/" } else { dir };
                    included_dirs.push(dir.to_string());
                } else {
                    files.push(vs.item.clone());
                }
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
    let raw_mounts = ctx.inspector.read_mountinfo().map_or_else(
        |_| Vec::new(),
        |info| mounts_below_source(&backup.source.path, &info, backup.excludes.one_file_system),
    );
    let (norm_files, norm_dirs) =
        canonicalize_dry_run_paths(&backup.source.path, &files, &included_dirs);
    let mounts = derive_mount_states(&raw_mounts, &norm_files, &norm_dirs, &backup.excludes);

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

const CACHEDIR_TAG_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

fn canonicalize_dry_run_paths(
    raw_source: &Path,
    files: &[String],
    included_dirs: &[String],
) -> (Vec<String>, Vec<String>) {
    let Ok(canonical_source) = fs::canonicalize(raw_source) else {
        return (files.to_vec(), included_dirs.to_vec());
    };
    let lexical_source = normalize_lexical_path(raw_source);
    if canonical_source == lexical_source {
        return (files.to_vec(), included_dirs.to_vec());
    }
    let remap = |p: &String| -> String {
        let path = Path::new(p);
        if let Ok(rel) = path.strip_prefix(&lexical_source) {
            canonical_source.join(rel).to_string_lossy().into_owned()
        } else if let Ok(rel) = path.strip_prefix(raw_source) {
            canonical_source.join(rel).to_string_lossy().into_owned()
        } else {
            p.clone()
        }
    };
    (
        files.iter().map(remap).collect(),
        included_dirs.iter().map(remap).collect(),
    )
}

fn has_valid_cachedir_tag(tag_path: &Path) -> Option<bool> {
    let meta = fs::metadata(tag_path).ok()?;
    if !meta.is_file() {
        return Some(false);
    }
    let mut f = fs::File::open(tag_path).ok()?;
    let mut buf = [0u8; CACHEDIR_TAG_SIGNATURE.len()];
    let ok = f.read_exact(&mut buf).is_ok() && buf == CACHEDIR_TAG_SIGNATURE;
    Some(ok)
}

fn marker_matches_header(marker_path: &Path, header: &str) -> bool {
    let Ok(meta) = fs::metadata(marker_path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let Ok(mut f) = fs::File::open(marker_path) else {
        return false;
    };
    let expected = header.as_bytes();
    let mut buf = vec![0u8; expected.len()];
    f.read_exact(&mut buf).is_ok() && buf == expected
}

fn is_excluded_by_marker(mount_path: &Path, files: &[String], excludes: &ExcludeRules) -> bool {
    if excludes.exclude_caches {
        let tag_path = mount_path.join("CACHEDIR.TAG");
        match has_valid_cachedir_tag(&tag_path) {
            Some(true) => return true,
            Some(false) => {}
            None => {
                if files.iter().any(|f| Path::new(f) == tag_path) {
                    return true;
                }
            }
        }
    }
    for raw_marker in &excludes.exclude_if_present {
        let trimmed = raw_marker.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (filename, header) = match trimmed.split_once(':') {
            Some((f, h)) => (f, Some(h)),
            None => (trimmed, None),
        };
        let marker_path = mount_path.join(filename);
        if fs::symlink_metadata(&marker_path).is_ok() {
            let matched = match header {
                None => true,
                Some(h) => marker_matches_header(&marker_path, h),
            };
            if matched {
                return true;
            }
        } else if files.iter().any(|f| Path::new(f) == marker_path) {
            return true;
        }
    }
    false
}

/// Derives each mount's [`SourceMountState`] and `will_be_backed_up` from the dry-run output
/// (`files` and `included_dirs`) and the backup's exclude rules (`exclude_caches`,
/// `exclude_if_present`).
pub fn derive_mount_states(
    mounts: &[SourceMount],
    files: &[String],
    included_dirs: &[String],
    excludes: &ExcludeRules,
) -> Vec<SourceMount> {
    mounts
        .iter()
        .map(|mount| {
            if !mount.will_be_backed_up {
                return SourceMount {
                    mount_point: mount.mount_point.clone(),
                    will_be_backed_up: false,
                    state: SourceMountState::OnlyThisFileSystem,
                };
            }
            let mount_path = Path::new(&mount.mount_point);
            let backed_up = !is_excluded_by_marker(mount_path, files, excludes)
                && (files.iter().any(|f| Path::new(f).starts_with(mount_path))
                    || included_dirs
                        .iter()
                        .any(|d| Path::new(d).starts_with(mount_path)));
            SourceMount {
                mount_point: mount.mount_point.clone(),
                will_be_backed_up: backed_up,
                state: if backed_up {
                    SourceMountState::BackedUp
                } else {
                    SourceMountState::Excluded
                },
            }
        })
        .collect()
}

fn format_dry_run_transparent_command(spec: &ResticCommandSpec) -> String {
    for_display(spec.clone()).to_transparent_shell_command()
}

#[cfg(test)]
mod tests;
