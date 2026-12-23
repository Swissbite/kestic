// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Detecting and cleaning up non-existent folder entries in `ExcludeRules::folders` and `ExcludeRules::lines`.

use crate::exclude_import::unescape_exclude_path;
use crate::excludes::{ExcludeLineKind, classify_exclude_line, expand_folder_rule_path};
use crate::model::Backup;
use crate::mount::{MountInspector, check_source_status_with, parse_mountinfo};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// A folder entry in `ExcludeRules::folders` whose target path no longer exists on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingExcludedFolder {
    /// 0-based index in `ExcludeRules::folders`.
    pub index: usize,
    /// Original folder rule string (e.g. `"$HOME/OldFolder"` or `"/mnt/data/old"`).
    pub rule: String,
    /// Expanded filesystem path that was checked.
    pub resolved_path: String,
}

/// An unambiguous anchored literal path in `ExcludeRules::lines` whose target path no longer exists on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingExpertExcludeLine {
    /// 1-based line number in `ExcludeRules::lines`.
    pub line_number: usize,
    /// Raw trimmed line from Expert Rules.
    pub raw_line: String,
    /// Expanded filesystem path that was checked.
    pub resolved_path: String,
}

/// Result of scanning `ExcludeRules::folders` and `ExcludeRules::lines` for non-existent paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingExcludeFoldersPlan {
    /// Whether `source_path` is reachable as a directory on disk.
    /// When `false`, `missing_folders` and `missing_expert_lines` are always empty.
    pub source_reachable: bool,
    /// Missing entries from `ExcludeRules::folders`.
    pub missing_folders: Vec<MissingExcludedFolder>,
    /// Missing unambiguous anchored literal paths from `ExcludeRules::lines`.
    pub missing_expert_lines: Vec<MissingExpertExcludeLine>,
}

fn simple_lowercase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '\u{0130}' {
            out.push('i');
        } else {
            for lc in c.to_lowercase() {
                out.push(lc);
            }
        }
    }
    out
}

fn trim_trailing_slashes(s: &str) -> &str {
    let trimmed = s.trim_end_matches('/');
    if trimmed.is_empty() { "/" } else { trimmed }
}

fn has_dangling_ancestor_symlink(target: &Path) -> bool {
    for ancestor in target.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        if let Ok(meta) = std::fs::symlink_metadata(ancestor)
            && meta.file_type().is_symlink()
            && std::fs::metadata(ancestor).is_err()
        {
            return true;
        }
    }
    false
}

fn path_exists_on_disk(target: &Path, ignore_case: bool) -> bool {
    match std::fs::symlink_metadata(target) {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if has_dangling_ancestor_symlink(target) {
                return true;
            }
            if !ignore_case {
                return false;
            }
        }
        Ok(_) | Err(_) => return true,
    }
    let components: Vec<_> = target
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(seg) => Some(seg),
            _ => None,
        })
        .collect();
    if components.is_empty() {
        return true;
    }

    let mut stack = vec![(PathBuf::from("/"), 0usize)];
    let mut visited = 0usize;
    const MAX_VISITED: usize = 256;

    while let Some((current, idx)) = stack.pop() {
        if idx == components.len() {
            return true;
        }
        visited += 1;
        if visited > MAX_VISITED {
            return true;
        }
        let seg = components[idx];
        let target_lower = simple_lowercase(&seg.to_string_lossy());
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return true;
            };
            if simple_lowercase(&entry.file_name().to_string_lossy()) == target_lower {
                let candidate = entry.path();
                if idx + 1 == components.len() {
                    if !matches!(std::fs::symlink_metadata(&candidate), Err(err) if err.kind() == ErrorKind::NotFound)
                    {
                        return true;
                    }
                } else {
                    if let Ok(meta) = std::fs::symlink_metadata(&candidate)
                        && meta.file_type().is_symlink()
                        && std::fs::metadata(&candidate).is_err()
                    {
                        return true;
                    }
                    stack.push((candidate, idx + 1));
                }
            }
        }
    }
    false
}

fn is_path_not_found(target: &Path, ignore_case: bool) -> bool {
    !path_exists_on_disk(target, ignore_case)
}

fn resolve_literal_folder_rule(trimmed: &str, home_dir: Option<&Path>) -> Option<PathBuf> {
    if trimmed.is_empty() || trimmed.contains(['\0', '\r']) {
        return None;
    }
    if trimmed.split('/').any(|c| c == "..") {
        return None;
    }
    if trimmed == "$HOME" || trimmed.starts_with("$HOME/") {
        home_dir?;
        return Some(expand_folder_rule_path(trimmed, home_dir));
    }
    if trimmed.starts_with('/') {
        return Some(PathBuf::from(trim_trailing_slashes(trimmed)));
    }
    None
}

fn resolve_expert_anchored_path(trimmed: &str, home_dir: Option<&Path>) -> Option<PathBuf> {
    if trimmed.contains(['\0', '\r']) {
        return None;
    }
    let ExcludeLineKind::PlainPath(raw) = classify_exclude_line(trimmed) else {
        return None;
    };
    let unescaped = unescape_exclude_path(&raw)?;
    if unescaped.split('/').any(|c| c == "..") {
        return None;
    }
    if raw == "$HOME" || raw.starts_with("$HOME/") {
        let after_home = raw.strip_prefix("$HOME").unwrap_or("");
        if after_home.contains('$') || home_dir.is_none() {
            return None;
        }
        return Some(expand_folder_rule_path(&unescaped, home_dir));
    }
    if raw.starts_with('/') && !raw.contains('$') {
        return Some(PathBuf::from(trim_trailing_slashes(&unescaped)));
    }
    None
}

fn scan_with_reachability(
    source_reachable: bool,
    folders: &[String],
    lines_text: &str,
    home_dir: Option<&Path>,
    ignore_case: bool,
) -> MissingExcludeFoldersPlan {
    if !source_reachable {
        return MissingExcludeFoldersPlan::default();
    }

    let mut missing_folders = Vec::new();
    for (index, rule) in folders.iter().enumerate() {
        let trimmed = rule.trim_start();
        let Some(target) = resolve_literal_folder_rule(trimmed, home_dir) else {
            continue;
        };
        if is_path_not_found(&target, ignore_case) {
            missing_folders.push(MissingExcludedFolder {
                index,
                rule: rule.clone(),
                resolved_path: target.to_string_lossy().into_owned(),
            });
        }
    }

    let mut missing_expert_lines = Vec::new();
    for (idx, raw_line) in lines_text.split('\n').enumerate() {
        let trimmed = raw_line.trim_end_matches('\r').trim();
        let Some(target) = resolve_expert_anchored_path(trimmed, home_dir) else {
            continue;
        };
        if is_path_not_found(&target, ignore_case) {
            missing_expert_lines.push(MissingExpertExcludeLine {
                line_number: idx + 1,
                raw_line: trimmed.to_string(),
                resolved_path: target.to_string_lossy().into_owned(),
            });
        }
    }

    MissingExcludeFoldersPlan {
        source_reachable: true,
        missing_folders,
        missing_expert_lines,
    }
}

/// Checks whether `backup`'s source is reachable on disk (including `SourceKind::Drive` mount checks).
pub fn is_backup_source_reachable(
    backup: &Backup,
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
) -> bool {
    if backup.source.path.as_os_str().is_empty() {
        return false;
    }
    if matches!(backup.source.kind, crate::model::SourceKind::Drive)
        && !inspector
            .read_mountinfo()
            .is_ok_and(|raw| !parse_mountinfo(&raw).is_empty())
    {
        return false;
    }
    check_source_status_with(backup, home_dir, inspector).is_ok()
        && std::fs::metadata(&backup.source.path).is_ok_and(|m| m.is_dir())
}

/// Scans `folders` and `lines_text` for non-existent paths, returning empty results if `source_path` is unreachable.
pub fn scan_missing_exclude_folders(
    source_path: &Path,
    folders: &[String],
    lines_text: &str,
    home_dir: Option<&Path>,
    ignore_case: bool,
) -> MissingExcludeFoldersPlan {
    let source_reachable = !source_path.as_os_str().is_empty()
        && std::fs::metadata(source_path).is_ok_and(|m| m.is_dir());
    scan_with_reachability(source_reachable, folders, lines_text, home_dir, ignore_case)
}

/// Scans `folders` and `lines_text` for `backup` using `inspector` for drive mount reachability.
pub fn scan_missing_exclude_folders_for_backup(
    backup: &Backup,
    folders: &[String],
    lines_text: &str,
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
    ignore_case: bool,
) -> MissingExcludeFoldersPlan {
    let source_reachable = is_backup_source_reachable(backup, home_dir, inspector);
    scan_with_reachability(source_reachable, folders, lines_text, home_dir, ignore_case)
}

fn apply_cleanup_with_plan(
    plan: MissingExcludeFoldersPlan,
    folders: &[String],
    lines_text: &str,
    selected_folder_indices: &[usize],
    selected_line_numbers: &[usize],
) -> (Vec<String>, String) {
    if !plan.source_reachable {
        return (folders.to_vec(), lines_text.to_string());
    }

    let wanted_folders: HashSet<usize> = selected_folder_indices.iter().copied().collect();
    let remove_folders: HashSet<usize> = plan
        .missing_folders
        .into_iter()
        .filter(|m| wanted_folders.contains(&m.index))
        .map(|m| m.index)
        .collect();

    let wanted_lines: HashSet<usize> = selected_line_numbers.iter().copied().collect();
    let remove_lines: HashSet<usize> = plan
        .missing_expert_lines
        .into_iter()
        .filter(|m| wanted_lines.contains(&m.line_number))
        .map(|m| m.line_number)
        .collect();

    let new_folders = folders
        .iter()
        .enumerate()
        .filter(|(idx, _)| !remove_folders.contains(idx))
        .map(|(_, f)| f.clone())
        .collect();

    let new_lines_text = if lines_text.is_empty() || remove_lines.is_empty() {
        lines_text.to_string()
    } else {
        lines_text
            .split('\n')
            .enumerate()
            .filter(|(idx, _)| !remove_lines.contains(&(idx + 1)))
            .map(|(_, line)| line.trim_end_matches('\r'))
            .collect::<Vec<_>>()
            .join("\n")
    };

    (new_folders, new_lines_text)
}

/// Removes selected `selected_folder_indices` from `folders` and `selected_line_numbers` from `lines_text`.
pub fn apply_missing_exclude_cleanup(
    source_path: &Path,
    folders: &[String],
    lines_text: &str,
    selected_folder_indices: &[usize],
    selected_line_numbers: &[usize],
    home_dir: Option<&Path>,
    ignore_case: bool,
) -> (Vec<String>, String) {
    let plan =
        scan_missing_exclude_folders(source_path, folders, lines_text, home_dir, ignore_case);
    apply_cleanup_with_plan(
        plan,
        folders,
        lines_text,
        selected_folder_indices,
        selected_line_numbers,
    )
}

/// Removes selected missing entries for `backup` using `inspector` for drive mount reachability.
pub fn apply_missing_exclude_cleanup_for_backup(
    backup: &Backup,
    folders: &[String],
    lines_text: &str,
    selected: (&[usize], &[usize]),
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
    ignore_case: bool,
) -> (Vec<String>, String) {
    let plan = scan_missing_exclude_folders_for_backup(
        backup,
        folders,
        lines_text,
        home_dir,
        inspector,
        ignore_case,
    );
    apply_cleanup_with_plan(plan, folders, lines_text, selected.0, selected.1)
}

#[cfg(test)]
mod tests;
