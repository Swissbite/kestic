// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exclude rule types, folder normalization, and line classification.

use crate::model::ModelError;
use crate::mount::normalize_lexical_path;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Parsed single exclude rule entry (glossary: `ExcludeRule::Negated`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "pattern", rename_all = "snake_case")]
pub(crate) enum ExcludeRule {
    Pattern(String),
    Negated(String),
}

impl ExcludeRule {
    /// Parses a non-empty, non-comment line into an [`ExcludeRule`].
    pub(crate) fn parse_line(line: &str) -> Option<Self> {
        match classify_exclude_line(line) {
            ExcludeLineKind::BlankOrComment => None,
            ExcludeLineKind::Negated(pat) => Some(Self::Negated(pat)),
            ExcludeLineKind::PlainPath(pat) | ExcludeLineKind::GlobPattern(pat) => {
                Some(Self::Pattern(pat))
            }
        }
    }
}

/// Standard desktop trash exclusion patterns emitted when `exclude_trash` is active.
pub const TRASH_EXCLUDE_PATTERNS: [&str; 2] = ["$HOME/.local/share/Trash", "**/.Trash-*"];

/// Exclude configuration for a [`Backup`](crate::model::Backup) (glossary: `ExcludeRules`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExcludeRules {
    /// Simple-mode excluded folders (`$HOME/...` inside `$HOME`, `/...` outside `$HOME`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// Expert-mode raw exclude lines (`**`, `!negation`, `$VAR`, `--exclude-file` rules).
    pub lines: Vec<String>,
    /// Passed to `--exclude-caches`.
    pub exclude_caches: bool,
    /// Template: exclude user/per-volume Trash directories.
    pub exclude_trash: bool,
    /// Passed to `--exclude-larger-than <size>` (e.g. `"2G"`, `"500M"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_larger_than: Option<String>,
    /// Use `--iexclude-file` instead of `--exclude-file` (case-insensitive matching).
    pub ignore_case: bool,
    /// Passed via repeatable `--exclude-if-present <entry>` (e.g. `".nobackup"`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude_if_present: Vec<String>,
    /// Passed to `--one-file-system`: other drives and mounts below the source are skipped.
    pub one_file_system: bool,
}

/// Validates restic `--exclude-larger-than` size literal (digits + optional `k/K/m/M/g/G/t/T`).
pub fn validate_exclude_larger_than(raw: &str) -> Result<String, ModelError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ModelError::InvalidBackup(
            "exclude_larger_than must not be blank".to_string(),
        ));
    }
    let last = trimmed.chars().last().expect("non-empty");
    let digits = if matches!(last, 'k' | 'K' | 'm' | 'M' | 'g' | 'G' | 't' | 'T') {
        &trimmed[..trimmed.len() - last.len_utf8()]
    } else {
        trimmed
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ModelError::InvalidBackup(format!(
            "invalid exclude_larger_than size '{raw}'; expected e.g. 500M or 2G"
        )));
    }
    let num: u64 = digits.parse().map_err(|_| {
        ModelError::InvalidBackup(format!("exclude_larger_than number too large: '{raw}'"))
    })?;
    if num == 0 {
        return Err(ModelError::InvalidBackup(
            "exclude_larger_than must be greater than 0".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Normalizes a simple folder exclude rule (`$HOME/...` when under `home_dir`, else absolute).
fn relativize_to_home(norm: &Path, home_dir: Option<&Path>) -> String {
    if let Some(home) = home_dir {
        let norm_home = normalize_lexical_path(home);
        if norm == norm_home {
            return "$HOME".to_string();
        }
        if let Ok(rel) = norm.strip_prefix(&norm_home) {
            return format!("$HOME/{}", rel.to_string_lossy());
        }
    }
    norm.to_string_lossy().into_owned()
}

pub(crate) fn normalize_and_expand_rule(
    trimmed: &str,
    home_dir: Option<&Path>,
) -> (String, PathBuf) {
    let norm = normalize_folder_rule(trimmed, home_dir);
    let key = if norm.is_empty() {
        trimmed.to_string()
    } else {
        norm
    };
    let expanded = expand_folder_rule_path(&key, home_dir);
    (key, expanded)
}

pub fn normalize_folder_rule(raw: &str, home_dir: Option<&Path>) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    let trimmed = raw.trim_start();
    if trimmed == "$HOME" {
        return "$HOME".to_string();
    }
    if let Some(rel) = trimmed.strip_prefix("$HOME/") {
        let rel = rel.trim_start_matches('/');
        if rel.is_empty() {
            return "$HOME".to_string();
        }
        if let Some(home) = home_dir {
            let norm = normalize_lexical_path(&home.join(rel));
            return relativize_to_home(&norm, Some(home));
        }
        return format!("$HOME/{}", rel.trim_end_matches('/'));
    }

    let norm = normalize_lexical_path(Path::new(trimmed));
    relativize_to_home(&norm, home_dir)
}

/// Expands `$HOME` against `home_dir` and normalizes lexical `.` / `..` components.
/// Does not expand `~` (restic exclude files treat `~` literally).
pub fn expand_folder_rule_path(raw: &str, home_dir: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim_start();
    if let Some(home) = home_dir {
        if trimmed == "$HOME" {
            return normalize_lexical_path(home);
        }
        if let Some(rel) = trimmed.strip_prefix("$HOME/") {
            let rel = rel.trim_start_matches('/');
            if rel.is_empty() {
                return normalize_lexical_path(home);
            }
            return normalize_lexical_path(&home.join(rel));
        }
    }
    normalize_lexical_path(Path::new(trimmed))
}

/// Normalizes and deduplicates `candidates` against `existing`, preserving order and pruning
/// already-saved strict child rules beneath newly added parent folders.
pub fn merge_exclude_folders(
    existing: &[String],
    candidates: &[String],
    home_dir: Option<&Path>,
) -> Vec<String> {
    let mut entries: Vec<(String, PathBuf, String)> =
        Vec::with_capacity(existing.len() + candidates.len());
    let mut seen = std::collections::HashSet::with_capacity(existing.len() + candidates.len());

    for item in existing {
        if item.trim().is_empty() {
            continue;
        }
        let trimmed = item.trim_start();
        let (key, expanded) = normalize_and_expand_rule(trimmed, home_dir);
        if seen.insert(key.clone()) {
            entries.push((key, expanded, trimmed.to_string()));
        }
    }

    for item in candidates {
        if item.contains(['\n', '\r', '\0']) || item.trim().is_empty() {
            continue;
        }
        let trimmed = item.trim_start();
        if trimmed.is_empty() || trimmed.starts_with(['!', '#']) {
            continue;
        }
        let is_valid_prefix =
            trimmed.starts_with('/') || trimmed == "$HOME" || trimmed.starts_with("$HOME/");
        let has_parent_ref = trimmed.split('/').any(|c| c == "..");
        if !is_valid_prefix || has_parent_ref {
            continue;
        }
        let (value, expanded_value) = normalize_and_expand_rule(trimmed, home_dir);
        let covered_by_existing_parent = entries
            .iter()
            .any(|(_, existing_expanded, _)| expanded_value.starts_with(existing_expanded));
        if covered_by_existing_parent {
            continue;
        }
        entries.retain(|(existing_key, existing_expanded, _)| {
            let is_child = existing_expanded != &expanded_value
                && existing_expanded.starts_with(&expanded_value);
            if is_child {
                seen.remove(existing_key);
            }
            !is_child
        });
        if seen.insert(value.clone()) {
            entries.push((value.clone(), expanded_value, value));
        }
    }

    entries.into_iter().map(|(_, _, raw)| raw).collect()
}

/// Returns `true` when any rule in `existing_rules` or `pending_rules` is a strict descendant
/// of `rule` (after normalizing `$HOME` / `home_dir`).
pub fn has_excluded_descendant(
    rule: &str,
    existing_rules: &[String],
    pending_rules: &[String],
    home_dir: Option<&Path>,
) -> bool {
    if rule.trim().is_empty() {
        return false;
    }
    let (_, parent_expanded) = normalize_and_expand_rule(rule.trim_start(), home_dir);

    existing_rules
        .iter()
        .chain(pending_rules.iter())
        .any(|candidate| {
            if candidate.trim().is_empty() {
                return false;
            }
            let trimmed = candidate.trim_start();
            if trimmed.starts_with(['!', '#']) {
                return false;
            }
            let (_, candidate_expanded) = normalize_and_expand_rule(trimmed, home_dir);
            candidate_expanded != parent_expanded
                && candidate_expanded.starts_with(&parent_expanded)
        })
}

/// A restic exclude pattern that matches exactly `path`: `\` masks `\ [ ] * ?` for restic's
/// pattern matcher, and `$` becomes `[$]`: restic expands variables in an exclude file but
/// leaves a `$` before `]` alone, and the class then matches a literal `$`. A line break would
/// end the line, so it becomes `?`, which matches it.
pub fn literal_exclude_pattern(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            '\\' | '[' | ']' | '*' | '?' => {
                out.push('\\');
                out.push(c);
            }
            '$' => out.push_str("[$]"),
            '\n' | '\r' => out.push('?'),
            _ => out.push(c),
        }
    }
    out
}

/// The exclude-file line of a normalized folder rule: the folder taken literally, with the
/// `$HOME` prefix Kestic writes itself left a variable.
pub(crate) fn folder_rule_line(norm: &str) -> String {
    if norm == "$HOME" {
        return norm.to_string();
    }
    match norm.strip_prefix("$HOME/") {
        Some(rest) => format!("$HOME/{}", literal_exclude_pattern(rest)),
        None => {
            let pat = literal_exclude_pattern(norm);
            if pat.starts_with('!') || pat.starts_with('#') {
                format!("\\{pat}")
            } else {
                pat
            }
        }
    }
}

impl ExcludeRules {
    /// Creates [`ExcludeRules`] from multi-line expert syntax text input.
    pub fn from_text(text: &str) -> Self {
        let lines = text.lines().map(std::string::ToString::to_string).collect();
        Self {
            folders: Vec::new(),
            lines,
            exclude_caches: false,
            exclude_trash: false,
            exclude_larger_than: None,
            ignore_case: false,
            exclude_if_present: Vec::new(),
            one_file_system: false,
        }
    }

    /// Parses all active [`ExcludeRule`] entries from `self.lines` (ignoring comments and blank lines).
    fn parsed_rules(&self) -> Vec<ExcludeRule> {
        self.lines
            .iter()
            .filter_map(|line| ExcludeRule::parse_line(line))
            .collect()
    }

    /// Returns the number of active expert-syntax rules (shown as «N further rules in restic syntax»).
    pub fn expert_rule_count(&self) -> usize {
        self.parsed_rules().len()
    }

    /// Returns `true` if any rule contributes a line to the generated `--exclude-file`.
    pub(crate) fn has_exclude_file_entries(&self) -> bool {
        self.exclude_trash
            || self.folders.iter().any(|f| !f.trim().is_empty())
            || self.lines.iter().any(|l| !l.trim().is_empty())
    }

    /// Normalizes all folder rules relative to `home_dir`.
    pub fn normalize_folders(&mut self, home_dir: Option<&Path>) {
        let mut out = Vec::with_capacity(self.folders.len());
        for raw in &self.folders {
            let norm = normalize_folder_rule(raw, home_dir);
            if !norm.is_empty() && !out.contains(&norm) {
                out.push(norm);
            }
        }
        self.folders = out;
    }

    /// Serializes all exclude file entries for `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt`
    /// (verbatim expert syntax without regex conversion).
    pub fn to_exclude_file_contents_with_home(&self, home_dir: Option<&Path>) -> String {
        self.to_exclude_file_contents_with_auto(home_dir, None)
    }

    /// Serializes all exclude file entries plus an optional automatic exclude folder rule
    /// (for example, the backup's own local repository when it lies inside the source).
    pub(crate) fn to_exclude_file_contents_with_auto(
        &self,
        home_dir: Option<&Path>,
        auto_folder: Option<&str>,
    ) -> String {
        let mut out = String::new();
        for folder in &self.folders {
            let norm = normalize_folder_rule(folder, home_dir);
            if !norm.is_empty() {
                out.push_str(&folder_rule_line(&norm));
                out.push('\n');
            }
        }
        if self.exclude_trash {
            for pat in TRASH_EXCLUDE_PATTERNS {
                out.push_str(pat);
                out.push('\n');
            }
        }
        for line in &self.lines {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                out.push_str(trimmed);
                out.push('\n');
            }
        }
        // Emit the automatic own-repository rule last so user `!` negations (e.g. `!*`) cannot
        // re-include the repository.
        if let Some(auto_raw) = auto_folder {
            let norm = normalize_folder_rule(auto_raw, home_dir);
            if !norm.is_empty() {
                out.push_str(&folder_rule_line(&norm));
                out.push('\n');
            }
        }
        out
    }

    /// Validates exclude options (`exclude_larger_than`, `folders`, `lines`, `exclude_if_present`).
    pub fn validate(&self) -> Result<(), ModelError> {
        for f in &self.folders {
            if f.contains('\n') || f.contains('\r') || f.contains('\0') {
                return Err(ModelError::InvalidBackup(
                    "exclude folder rule must not contain newlines or NUL".to_string(),
                ));
            }
            let trimmed = f.trim();
            if trimmed.starts_with('!') || trimmed.starts_with('#') {
                return Err(ModelError::InvalidBackup(
                    "exclude folder rule must not start with '!' or '#'".to_string(),
                ));
            }
        }
        for line in &self.lines {
            if line.contains('\n') || line.contains('\r') || line.contains('\0') {
                return Err(ModelError::InvalidBackup(
                    "exclude rule line must not contain newlines or NUL".to_string(),
                ));
            }
        }
        if let Some(ref size) = self.exclude_larger_than
            && !size.trim().is_empty()
        {
            validate_exclude_larger_than(size)?;
        }
        for marker in &self.exclude_if_present {
            if marker.trim().is_empty()
                || marker.contains('\n')
                || marker.contains('\r')
                || marker.contains('\0')
            {
                return Err(ModelError::InvalidBackup(
                    "exclude_if_present filename must not be empty".to_string(),
                ));
            }
        }
        Ok(())
    }
}

/// Classification of a single line in `ExcludeRules::lines`, shared with folder import/cleanup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExcludeLineKind {
    /// Empty, whitespace-only, or `#` comment line.
    BlankOrComment,
    /// Negated rule (`!pattern`).
    Negated(String),
    /// Literal folder/file path without unescaped glob metacharacters (`*`, `?`, `[`).
    PlainPath(String),
    /// Pattern containing unescaped glob metacharacters (`*`, `?`, `[`).
    GlobPattern(String),
}

pub(super) fn has_unescaped_glob_meta(s: &str) -> bool {
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '*' | '?' | '[' => return true,
            _ => {}
        }
    }
    false
}

/// Classifies a raw exclude line into blank/comment, negated, plain path, or glob pattern.
pub fn classify_exclude_line(line: &str) -> ExcludeLineKind {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return ExcludeLineKind::BlankOrComment;
    }
    if let Some(rest) = trimmed.strip_prefix('!') {
        return ExcludeLineKind::Negated(rest.to_string());
    }
    if has_unescaped_glob_meta(trimmed) {
        ExcludeLineKind::GlobPattern(trimmed.to_string())
    } else {
        ExcludeLineKind::PlainPath(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests;
