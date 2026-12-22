// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Detecting and cleaning up non-existent folder entries in `ExcludeRules::folders` and `ExcludeRules::lines`.

use crate::exclude_import::unescape_exclude_path;
use crate::excludes::{ExcludeLineKind, classify_exclude_line, expand_folder_rule_path};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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

/// An unambiguous literal path in `ExcludeRules::lines` whose target path no longer exists on disk.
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
    /// Whether `source_path` exists as a directory on disk.
    /// When `false`, `missing_folders` and `missing_expert_lines` are always empty.
    pub source_reachable: bool,
    /// Missing entries from `ExcludeRules::folders`.
    pub missing_folders: Vec<MissingExcludedFolder>,
    /// Missing unambiguous literal paths from `ExcludeRules::lines`.
    pub missing_expert_lines: Vec<MissingExpertExcludeLine>,
}

fn resolve_expert_literal_path(
    trimmed: &str,
    source_path: &Path,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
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
    if raw.starts_with('/') {
        if raw.contains('$') {
            return None;
        }
        return Some(PathBuf::from(&unescaped));
    }
    if raw.starts_with('$') || raw == "~" || raw.starts_with("~/") || raw.contains('$') {
        return None;
    }
    let clean = unescaped.trim_end_matches('/');
    if clean.is_empty() || !clean.contains('/') {
        return None;
    }
    Some(source_path.join(clean))
}

/// Scans `folders` and `lines_text` for non-existent paths, returning empty results if `source_path` is unreachable.
pub fn scan_missing_exclude_folders(
    source_path: &Path,
    folders: &[String],
    lines_text: &str,
    home_dir: Option<&Path>,
) -> MissingExcludeFoldersPlan {
    let source_reachable = !source_path.as_os_str().is_empty()
        && std::fs::metadata(source_path).is_ok_and(|m| m.is_dir());
    if !source_reachable {
        return MissingExcludeFoldersPlan::default();
    }

    let mut missing_folders = Vec::new();
    for (index, rule) in folders.iter().enumerate() {
        let trimmed = rule.trim();
        if trimmed.is_empty()
            || (home_dir.is_none() && (trimmed == "$HOME" || trimmed.starts_with("$HOME/")))
        {
            continue;
        }
        let expanded = expand_folder_rule_path(trimmed, home_dir);
        let target = if expanded.is_relative() {
            source_path.join(&expanded)
        } else {
            expanded
        };
        if std::fs::metadata(&target).is_err() {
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
        let Some(target) = resolve_expert_literal_path(trimmed, source_path, home_dir) else {
            continue;
        };
        if std::fs::metadata(&target).is_err() {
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

/// Removes selected `selected_folder_indices` from `folders` and `selected_line_numbers` from `lines_text`.
pub fn apply_missing_exclude_cleanup(
    source_path: &Path,
    folders: &[String],
    lines_text: &str,
    selected_folder_indices: &[usize],
    selected_line_numbers: &[usize],
    home_dir: Option<&Path>,
) -> (Vec<String>, String) {
    let plan = scan_missing_exclude_folders(source_path, folders, lines_text, home_dir);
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
