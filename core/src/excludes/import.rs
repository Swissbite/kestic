// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Importing anchored plain folder paths from Expert Rules into `ExcludeRules::folders`.

use crate::excludes::{
    ExcludeLineKind, classify_exclude_line, expand_folder_rule_path, merge_exclude_folders,
    normalize_and_expand_rule, normalize_folder_rule,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Reason why an active Expert Rules line stays in Expert Rules during folder import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSkipReason {
    /// Line contains unescaped glob metacharacters (`*`, `?`, `[`, including `[$]`).
    GlobPattern,
    /// Negated exception rule (`!...`).
    Negation,
    /// Plain path appearing after an earlier `!` negation (moving it before `lines` would flip order).
    AfterNegation,
    /// Relative pattern without leading `/` or `$HOME`.
    RelativePath,
    /// Contains a `..` parent traversal segment.
    ParentTraversal,
    /// Contains an unsupported `$VAR` or `~` reference.
    UnsupportedVar,
    /// Path exists on disk as a regular file (or non-directory).
    NotADirectory,
    /// Invalid pattern syntax (e.g. trailing `\`, `\/`, or control characters).
    InvalidSyntax,
}

/// An Expert Rules line that can be imported into `ExcludeRules::folders`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportableExcludeFolder {
    /// 1-based line number in Expert Rules.
    pub line_number: usize,
    /// Raw trimmed line from Expert Rules.
    pub raw_line: String,
    /// Unescaped, `$HOME`-normalized folder path for `ExcludeRules::folders`.
    pub normalized_path: String,
    /// Whether the path currently exists as a directory on disk.
    pub exists_on_disk: bool,
    /// Whether `normalized_path` is already present in or covered by `ExcludeRules::folders`.
    pub already_in_folders: bool,
}

/// An active Expert Rules line that remains in Expert Rules after folder import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptExpertRule {
    /// 1-based line number in Expert Rules.
    pub line_number: usize,
    /// Raw trimmed line from Expert Rules.
    pub raw_line: String,
    /// Why this rule stays in Expert Rules.
    pub reason: ImportSkipReason,
}

/// Preview plan for importing plain folder paths from Expert Rules into `ExcludeRules::folders`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludeFolderImportPlan {
    /// Plain anchored folder paths eligible for import.
    pub importable: Vec<ImportableExcludeFolder>,
    /// Active Expert Rules that stay unchanged in Expert Rules.
    pub kept: Vec<KeptExpertRule>,
}

/// Unescapes backslash-escaped literal characters (`\\`, `\*`, `\?`, `\[`, `\]`, `\!`, `\#`).
/// Returns `None` for invalid restic exclude syntax (trailing `\`, `\/`, or trailing `\ `).
pub(crate) fn unescape_exclude_path(raw: &str) -> Option<String> {
    if raw.ends_with(r"\ ") {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('/') | None => return None,
                Some(next) => out.push(next),
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn classify_import_candidate(
    trimmed: &str,
    seen_negation: bool,
) -> Result<String, ImportSkipReason> {
    if trimmed.contains(['\0', '\r']) {
        return Err(ImportSkipReason::InvalidSyntax);
    }
    match classify_exclude_line(trimmed) {
        ExcludeLineKind::BlankOrComment => Err(ImportSkipReason::RelativePath),
        ExcludeLineKind::Negated(_) => Err(ImportSkipReason::Negation),
        ExcludeLineKind::GlobPattern(_) => Err(ImportSkipReason::GlobPattern),
        ExcludeLineKind::PlainPath(raw) => {
            if seen_negation {
                return Err(ImportSkipReason::AfterNegation);
            }
            let is_home = raw == "$HOME" || raw.starts_with("$HOME/");
            let is_abs = raw.starts_with('/');
            if !is_home && !is_abs {
                if raw.starts_with('$') || raw == "~" || raw.starts_with("~/") {
                    return Err(ImportSkipReason::UnsupportedVar);
                }
                return Err(ImportSkipReason::RelativePath);
            }
            let after_prefix = raw.strip_prefix("$HOME").unwrap_or(&raw);
            if after_prefix.contains('$') {
                return Err(ImportSkipReason::UnsupportedVar);
            }
            let Some(unescaped) = unescape_exclude_path(&raw) else {
                return Err(ImportSkipReason::InvalidSyntax);
            };
            if unescaped.split('/').any(|c| c == "..") {
                return Err(ImportSkipReason::ParentTraversal);
            }
            Ok(unescaped)
        }
    }
}

fn is_already_in_folders(
    normalized: &str,
    existing_folders: &[String],
    home_dir: Option<&Path>,
) -> bool {
    let expanded = expand_folder_rule_path(normalized, home_dir);
    existing_folders.iter().any(|existing| {
        let trimmed = existing.trim_start();
        if trimmed.is_empty() {
            return false;
        }
        let (_, existing_expanded) = normalize_and_expand_rule(trimmed, home_dir);
        expanded.starts_with(&existing_expanded)
    })
}

/// Fast syntax-only check whether `lines_text` has at least one anchored plain path before any `!` negation.
pub fn has_importable_exclude_folders(lines_text: &str) -> bool {
    let mut seen_negation = false;
    for raw_line in lines_text.lines() {
        let trimmed = raw_line.trim();
        match classify_exclude_line(trimmed) {
            ExcludeLineKind::BlankOrComment => {}
            ExcludeLineKind::Negated(_) => seen_negation = true,
            _ => {
                if classify_import_candidate(trimmed, seen_negation).is_ok() {
                    return true;
                }
            }
        }
    }
    false
}

/// Analyses `lines_text` against `existing_folders` and disk metadata to build an import preview plan.
pub fn plan_exclude_folder_import(
    existing_folders: &[String],
    lines_text: &str,
    home_dir: Option<&Path>,
) -> ExcludeFolderImportPlan {
    let mut plan = ExcludeFolderImportPlan::default();
    let mut seen_negation = false;

    for (idx, raw_line) in lines_text.split('\n').enumerate() {
        let trimmed = raw_line.trim_end_matches('\r').trim();
        if matches!(
            classify_exclude_line(trimmed),
            ExcludeLineKind::BlankOrComment
        ) {
            continue;
        }
        let line_number = idx + 1;
        if matches!(classify_exclude_line(trimmed), ExcludeLineKind::Negated(_)) {
            seen_negation = true;
            plan.kept.push(KeptExpertRule {
                line_number,
                raw_line: trimmed.to_string(),
                reason: ImportSkipReason::Negation,
            });
            continue;
        }
        match classify_import_candidate(trimmed, seen_negation) {
            Err(reason) => plan.kept.push(KeptExpertRule {
                line_number,
                raw_line: trimmed.to_string(),
                reason,
            }),
            Ok(unescaped) => {
                let norm = normalize_folder_rule(&unescaped, home_dir);
                if norm.is_empty() {
                    plan.kept.push(KeptExpertRule {
                        line_number,
                        raw_line: trimmed.to_string(),
                        reason: ImportSkipReason::RelativePath,
                    });
                    continue;
                }
                let exists_on_disk =
                    if home_dir.is_none() && (norm == "$HOME" || norm.starts_with("$HOME/")) {
                        false
                    } else {
                        let expanded = expand_folder_rule_path(&norm, home_dir);
                        match std::fs::metadata(&expanded) {
                            Ok(meta) if !meta.is_dir() => {
                                plan.kept.push(KeptExpertRule {
                                    line_number,
                                    raw_line: trimmed.to_string(),
                                    reason: ImportSkipReason::NotADirectory,
                                });
                                continue;
                            }
                            Ok(_) => true,
                            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => true,
                            Err(_) => {
                                if std::fs::symlink_metadata(&expanded).is_ok() {
                                    plan.kept.push(KeptExpertRule {
                                        line_number,
                                        raw_line: trimmed.to_string(),
                                        reason: ImportSkipReason::NotADirectory,
                                    });
                                    continue;
                                }
                                false
                            }
                        }
                    };
                let already_in_folders = is_already_in_folders(&norm, existing_folders, home_dir);
                plan.importable.push(ImportableExcludeFolder {
                    line_number,
                    raw_line: trimmed.to_string(),
                    normalized_path: norm,
                    exists_on_disk,
                    already_in_folders,
                });
            }
        }
    }

    plan
}

/// Imports the selected 1-based `selected_line_numbers` from `lines_text` into `existing_folders`,
/// returning `(new_folders, new_lines_text)` without altering restic exclude semantics.
pub fn apply_exclude_folder_import(
    existing_folders: &[String],
    lines_text: &str,
    selected_line_numbers: &[usize],
    home_dir: Option<&Path>,
) -> (Vec<String>, String) {
    let plan = plan_exclude_folder_import(existing_folders, lines_text, home_dir);
    let selected_set: std::collections::HashSet<usize> =
        selected_line_numbers.iter().copied().collect();

    let mut candidates = Vec::new();
    let mut removed_lines = std::collections::HashSet::new();
    for item in plan.importable {
        if selected_set.contains(&item.line_number) {
            candidates.push(item.normalized_path);
            removed_lines.insert(item.line_number);
        }
    }

    let new_folders = merge_exclude_folders(existing_folders, &candidates, home_dir);
    if lines_text.is_empty() || removed_lines.is_empty() {
        return (new_folders, lines_text.to_string());
    }

    let remaining: Vec<&str> = lines_text
        .split('\n')
        .enumerate()
        .filter(|(idx, _)| !removed_lines.contains(&(idx + 1)))
        .map(|(_, line)| line.trim_end_matches('\r'))
        .collect();
    (new_folders, remaining.join("\n"))
}

#[cfg(test)]
mod tests;
