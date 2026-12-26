// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exclude rules editor form state, lint fix application, and folder picker.

use super::import::has_importable_exclude_folders;
use super::lint::{ExcludeLintKind, ExcludeLintWarning};
use super::rules::{ExcludeRules, expand_folder_rule_path, normalize_folder_rule};
use crate::mount::normalize_lexical_path;
use serde::{Deserialize, Serialize};
use std::fs::{self, DirEntry};
use std::path::{Component, Path, PathBuf};

/// The unit of the size limit (`--exclude-larger-than 500M`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SizeUnit {
    K,
    M,
    G,
    T,
}

impl SizeUnit {
    fn from_letter(letter: u8) -> Option<Self> {
        match letter.to_ascii_uppercase() {
            b'K' => Some(Self::K),
            b'M' => Some(Self::M),
            b'G' => Some(Self::G),
            b'T' => Some(Self::T),
            _ => None,
        }
    }

    fn letter(self) -> char {
        match self {
            Self::K => 'K',
            Self::M => 'M',
            Self::G => 'G',
            Self::T => 'T',
        }
    }
}

/// The fields of the exclude rules editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludeForm {
    pub folders: Vec<String>,
    /// The expert rules, one per line.
    pub(crate) lines_text: String,
    pub exclude_caches: bool,
    pub exclude_trash: bool,
    pub(crate) size_limit_enabled: bool,
    /// May be out of range as the page's field holds it; the rules make it at least 1.
    pub(crate) size_limit_num: i64,
    pub(crate) size_limit_unit: SizeUnit,
    pub ignore_case: bool,
    /// The marker files (`--exclude-if-present`), separated by commas.
    pub(crate) markers_text: String,
    pub one_file_system: bool,
}

/// What the editor shows for its current fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExcludeFormState {
    /// The rules the fields stand for.
    pub(crate) rules: ExcludeRules,
    /// The rules differ from the saved ones.
    pub(crate) dirty: bool,
    /// Expert rules (not blank, not a comment), which the simple mode only counts.
    pub(crate) expert_rule_count: usize,
    /// The options set in `rules` that «Test path» does not look at.
    pub(crate) unchecked_by_path_test: Vec<UncheckedOption>,
    /// Whether `lines_text` contains at least one anchored plain folder path eligible for import.
    pub(crate) has_importable_folders: bool,
}

/// An option of the exclude rules that «Test path» does not evaluate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UncheckedOption {
    MarkerFiles,
    ExcludeCaches,
    SizeLimit,
    OtherFileSystems,
}

/// The options set in `rules` that «Test path» does not evaluate: it matches the path against
/// the rules only and looks at neither the folder's content nor the file's size.
fn options_not_checked_by_path_test(rules: &ExcludeRules) -> Vec<UncheckedOption> {
    let mut options = Vec::new();
    if !split_markers(&rules.exclude_if_present.join(",")).is_empty() {
        options.push(UncheckedOption::MarkerFiles);
    }
    if rules.exclude_caches {
        options.push(UncheckedOption::ExcludeCaches);
    }
    if rules
        .exclude_larger_than
        .as_deref()
        .is_some_and(|size| !size.trim().is_empty())
    {
        options.push(UncheckedOption::SizeLimit);
    }
    if rules.one_file_system {
        options.push(UncheckedOption::OtherFileSystems);
    }
    options
}

/// The size limit as the editor shows it (`500M`, `2 gb`); `None` for one it cannot show.
fn size_limit(raw: &str) -> Option<(i64, SizeUnit)> {
    let raw = raw.trim();
    let raw = raw
        .strip_suffix(['B', 'b'])
        .filter(|rest| rest.ends_with(|c: char| c.is_ascii_alphabetic()))
        .unwrap_or(raw);
    let (&letter, number) = raw.as_bytes().split_last()?;
    let unit = SizeUnit::from_letter(letter)?;
    let digits = std::str::from_utf8(number).ok()?.trim_end();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse::<i64>().ok()?.max(1), unit))
}

/// The lines of `text`, split at `\n` and `\r\n`; an empty text has none.
fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let last = lines.len() - 1;
    for line in &mut lines[..last] {
        if line.ends_with('\r') {
            line.pop();
        }
    }
    lines
}

/// The marker files of a comma-separated text, trimmed, without empty ones.
fn split_markers(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .collect()
}

/// `rules` with a blank size limit as none, so it compares equal to no limit.
fn comparable(rules: &ExcludeRules) -> ExcludeRules {
    let mut rules = rules.clone();
    if rules.exclude_larger_than.as_deref() == Some("") {
        rules.exclude_larger_than = None;
    }
    rules
}

impl ExcludeForm {
    /// The fields for `rules`; a size limit the editor cannot show is off and offers 100 MB.
    pub fn from_rules(rules: &ExcludeRules) -> Self {
        let size = rules.exclude_larger_than.as_deref().and_then(size_limit);
        let (size_limit_num, size_limit_unit) = size.unwrap_or((100, SizeUnit::M));
        Self {
            folders: rules.folders.clone(),
            lines_text: rules.lines.join("\n"),
            exclude_caches: rules.exclude_caches,
            exclude_trash: rules.exclude_trash,
            size_limit_enabled: size.is_some(),
            size_limit_num,
            size_limit_unit,
            ignore_case: rules.ignore_case,
            markers_text: rules.exclude_if_present.join(", "),
            one_file_system: rules.one_file_system,
        }
    }

    /// The rules the fields stand for; a size below 1 counts as 1.
    pub fn to_rules(&self) -> ExcludeRules {
        ExcludeRules {
            folders: self.folders.clone(),
            lines: split_lines(&self.lines_text),
            exclude_caches: self.exclude_caches,
            exclude_trash: self.exclude_trash,
            exclude_larger_than: self.size_limit_enabled.then(|| {
                format!(
                    "{}{}",
                    self.size_limit_num.max(1),
                    self.size_limit_unit.letter()
                )
            }),
            ignore_case: self.ignore_case,
            exclude_if_present: split_markers(&self.markers_text),
            one_file_system: self.one_file_system,
        }
    }

    /// The rules and whether they differ from `saved`.
    pub fn state(&self, saved: &ExcludeRules) -> ExcludeFormState {
        let rules = self.to_rules();
        ExcludeFormState {
            dirty: comparable(&rules) != comparable(saved),
            expert_rule_count: rules.expert_rule_count(),
            unchecked_by_path_test: options_not_checked_by_path_test(&rules),
            has_importable_folders: has_importable_exclude_folders(&self.lines_text),
            rules,
        }
    }
}

/// `lines_text` with the first line that is `parent_rule` (ignoring the blanks around it)
/// replaced by `suggested_fix`, as the lint suggests for a shadowed `!` rule.
pub fn apply_lint_fix(lines_text: &str, parent_rule: &str, suggested_fix: &str) -> String {
    let mut replaced = false;
    split_lines(lines_text)
        .into_iter()
        .map(|line| {
            if !replaced && line.trim() == parent_rule {
                replaced = true;
                suggested_fix.to_string()
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn replace_line_at(lines_text: &str, line_number: usize, rule: &str, replacement: &str) -> String {
    let mut lines = split_lines(lines_text);
    if let Some(idx) = line_number.checked_sub(1)
        && let Some(line) = lines.get_mut(idx)
        && line.trim() == rule
    {
        *line = replacement.to_string();
        return lines.join("\n");
    }
    lines_text.to_string()
}

fn remove_line_at(lines_text: &str, line_number: usize, rule: &str) -> String {
    let mut lines = split_lines(lines_text);
    if let Some(idx) = line_number.checked_sub(1)
        && lines.get(idx).is_some_and(|l| l.trim() == rule)
    {
        lines.remove(idx);
        return lines.join("\n");
    }
    lines_text.to_string()
}

/// Applies the quick-fix for `warning` to `lines_text`.
pub fn apply_lint_fix_warning(lines_text: &str, warning: &ExcludeLintWarning) -> String {
    match warning.kind {
        ExcludeLintKind::IneffectiveNegation => {
            let Some(parent_line) = warning.parent_line_number else {
                return lines_text.to_string();
            };
            if warning.suggested_fix.is_empty() {
                return lines_text.to_string();
            }
            let lines = split_lines(lines_text);
            let neg_still_matches = warning
                .line_number
                .checked_sub(1)
                .and_then(|idx| lines.get(idx))
                .is_some_and(|line| line.trim() == warning.rule);
            if !neg_still_matches {
                return lines_text.to_string();
            }
            replace_line_at(
                lines_text,
                parent_line,
                &warning.parent_rule,
                &warning.suggested_fix,
            )
        }
        ExcludeLintKind::MissingEnvPrefix => replace_line_at(
            lines_text,
            warning.line_number,
            &warning.rule,
            &warning.suggested_fix,
        ),
        ExcludeLintKind::DuplicateRule => {
            remove_line_at(lines_text, warning.line_number, &warning.rule)
        }
    }
}

/// Exclusion status of a folder relative to already configured exclude rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeStatus {
    Available,
    AlreadyExcluded,
    ParentExcluded,
}

/// Single direct subdirectory entry returned by the 1-level folder browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderPickerEntry {
    pub name: String,
    pub path: String,
    pub rule: String,
    pub is_hidden: bool,
    pub status: ExcludeStatus,
}

/// Domain error when listing subfolders inside the exclude folder picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderListingError {
    OutsideSource,
    UnsupportedName,
    Io(String),
}

fn expand_normalized_rule(raw: &str, home_dir: Option<&Path>) -> Option<PathBuf> {
    if raw.trim().is_empty() {
        return None;
    }
    let norm = normalize_folder_rule(raw.trim_start(), home_dir);
    Some(expand_folder_rule_path(&norm, home_dir))
}

/// Resolves the scoped root directory for the exclude picker from `source_path`,
/// falling back to the nearest existing non-root ancestor directory or `home_dir`.
pub fn resolve_picker_root(source_path: &str, home_dir: Option<&Path>) -> PathBuf {
    if !source_path.trim().is_empty() {
        let raw = if Path::new(source_path).is_dir() {
            source_path
        } else {
            source_path.trim_start()
        };
        let candidate = if let Some(home) = home_dir
            && (raw == "~" || raw.starts_with("~/"))
        {
            let rest = raw.strip_prefix("~/").unwrap_or("");
            if rest.is_empty() {
                normalize_lexical_path(home)
            } else {
                normalize_lexical_path(&home.join(rest))
            }
        } else {
            expand_folder_rule_path(raw, home_dir)
        };
        if candidate == Path::new("/") {
            return PathBuf::from("/");
        }
        if candidate.is_absolute() {
            for ancestor in candidate.ancestors().take_while(|p| *p != Path::new("/")) {
                if ancestor.is_dir() {
                    return normalize_lexical_path(ancestor);
                }
            }
        }
    }
    if let Some(home) = home_dir
        && home.is_dir()
    {
        return normalize_lexical_path(home);
    }
    PathBuf::from("/")
}

/// Returns `true` when `candidate` is lexically inside `root` (or equal to `root`),
/// rejecting `..` traversal and paths outside `root`.
pub fn is_within_picker_root(root: &Path, candidate: &Path) -> bool {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    let norm_root = normalize_lexical_path(root);
    let norm_candidate = normalize_lexical_path(candidate);
    norm_candidate.starts_with(&norm_root)
}

/// Classifies `rule` against `existing_rules` as available, already excluded, or parent excluded.
pub fn classify_exclude_status(
    rule: &str,
    existing_rules: &[String],
    home_dir: Option<&Path>,
) -> ExcludeStatus {
    if rule.is_empty() {
        return ExcludeStatus::Available;
    }
    let expanded_rule = expand_folder_rule_path(rule, home_dir);
    let mut parent_excluded = false;

    for existing in existing_rules {
        let Some(expanded_existing) = expand_normalized_rule(existing, home_dir) else {
            continue;
        };
        if expanded_rule == expanded_existing {
            return ExcludeStatus::AlreadyExcluded;
        }
        if expanded_rule.starts_with(&expanded_existing) {
            parent_excluded = true;
        }
    }

    if parent_excluded {
        ExcludeStatus::ParentExcluded
    } else {
        ExcludeStatus::Available
    }
}

/// Classifies `rule` against both saved `existing_rules` and in-dialog `pending_rules`.
/// A strict ancestor in `pending_rules` yields [`ExcludeStatus::ParentExcluded`], while an exact
/// match in `pending_rules` stays [`ExcludeStatus::Available`] so the user can uncheck it.
pub fn classify_exclude_status_with_pending(
    rule: &str,
    existing_rules: &[String],
    pending_rules: &[String],
    home_dir: Option<&Path>,
) -> ExcludeStatus {
    let saved_status = classify_exclude_status(rule, existing_rules, home_dir);
    if saved_status != ExcludeStatus::Available || rule.is_empty() {
        return saved_status;
    }
    let expanded_rule = expand_folder_rule_path(rule, home_dir);
    for pending in pending_rules {
        let Some(expanded_pending) = expand_normalized_rule(pending, home_dir) else {
            continue;
        };
        if expanded_rule != expanded_pending && expanded_rule.starts_with(&expanded_pending) {
            return ExcludeStatus::ParentExcluded;
        }
    }
    ExcludeStatus::Available
}

/// Toggles `rule` inside the in-dialog pending selection list. Adding a parent folder prunes any
/// already-pending strict descendants beneath it.
pub fn toggle_pending_exclude_rule(
    pending_rules: &[String],
    rule: &str,
    home_dir: Option<&Path>,
) -> Vec<String> {
    if rule.trim().is_empty() {
        return pending_rules.to_vec();
    }
    let trimmed = rule.trim_start();
    let norm_rule = normalize_folder_rule(trimmed, home_dir);
    let stored_rule = if norm_rule.is_empty() {
        trimmed.to_string()
    } else {
        norm_rule
    };
    let expanded_rule = expand_folder_rule_path(&stored_rule, home_dir);

    let already_selected = pending_rules
        .iter()
        .filter_map(|existing| expand_normalized_rule(existing, home_dir))
        .any(|expanded| expanded == expanded_rule);

    if already_selected {
        return pending_rules
            .iter()
            .filter(|existing| {
                expand_normalized_rule(existing, home_dir)
                    .is_some_and(|expanded| expanded != expanded_rule)
            })
            .cloned()
            .collect();
    }

    let mut out: Vec<String> = pending_rules
        .iter()
        .filter(|existing| {
            expand_normalized_rule(existing, home_dir).is_some_and(|expanded| {
                !(expanded != expanded_rule && expanded.starts_with(&expanded_rule))
            })
        })
        .cloned()
        .collect();
    out.push(stored_rule);
    out
}

/// Returns `true` when `norm_dir` traverses a symlink below `norm_root` or resolves outside it.
pub fn dir_escapes_via_symlink(norm_root: &Path, norm_dir: &Path) -> bool {
    if let Ok(rel) = norm_dir.strip_prefix(norm_root) {
        let mut acc = norm_root.to_path_buf();
        for comp in rel.components() {
            acc.push(comp);
            if fs::symlink_metadata(&acc).is_ok_and(|m| m.file_type().is_symlink()) {
                return true;
            }
        }
    }
    if let (Ok(canon_root), Ok(canon_dir)) =
        (fs::canonicalize(norm_root), fs::canonicalize(norm_dir))
        && !canon_dir.starts_with(&canon_root)
    {
        return true;
    }
    false
}

fn is_real_directory(entry: &DirEntry) -> bool {
    match entry.file_type() {
        Ok(ft) => {
            if ft.is_symlink() || ft.is_file() {
                false
            } else if ft.is_dir() {
                true
            } else {
                // DT_UNKNOWN or special entry: fall back to symlink_metadata (never follows symlinks).
                fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_dir())
            }
        }
        Err(_) => false,
    }
}

/// Lists direct subdirectories of `dir` (1-level `read_dir`, skipping files and symlinks),
/// sorted case-insensitively.
pub fn list_subfolders_one_level(
    root: &Path,
    dir: &Path,
    home_dir: Option<&Path>,
) -> Result<Vec<FolderPickerEntry>, FolderListingError> {
    if !is_within_picker_root(root, dir) {
        return Err(FolderListingError::OutsideSource);
    }
    let norm_root = normalize_lexical_path(root);
    let norm_dir = normalize_lexical_path(dir);
    if norm_dir.to_string_lossy().contains(['\n', '\r', '\0']) {
        return Err(FolderListingError::UnsupportedName);
    }
    if dir_escapes_via_symlink(&norm_root, &norm_dir) {
        return Err(FolderListingError::OutsideSource);
    }
    let read_dir =
        fs::read_dir(&norm_dir).map_err(|err| FolderListingError::Io(err.to_string()))?;

    let mut entries = Vec::new();
    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        if !is_real_directory(&entry) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.contains(['\n', '\r', '\0']) {
            continue;
        }
        let path_buf = entry.path();
        let path_str = path_buf.to_string_lossy().into_owned();
        let rule = normalize_folder_rule(&path_str, home_dir);
        entries.push(FolderPickerEntry {
            is_hidden: name.starts_with('.'),
            name,
            path: path_str,
            rule,
            status: ExcludeStatus::Available,
        });
    }

    entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.name.clone()));
    Ok(entries)
}

/// Elides a long rule parameter for action button labels and escapes `&` for Qt mnemonics.
pub fn elide_action_param(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let char_count = raw.chars().count();
    let shortened = if char_count > 28 {
        let head: String = raw.chars().take(12).collect();
        let tail: String = raw.chars().skip(char_count - 13).collect();
        format!("{head}…{tail}")
    } else {
        raw.to_string()
    };
    shortened.replace('&', "&&")
}

/// Formats 1-based line numbers (`"1\n2\n..."`) for the exclude rules editor gutter.
pub fn line_numbers_text(line_count: i32) -> String {
    let count = line_count.max(1);
    (1..=count)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Removes the folder at `index` from a JSON array of folder strings.
pub fn remove_folder_at(folders_json: &str, index: i32) -> String {
    let Ok(mut folders) = serde_json::from_str::<Vec<String>>(folders_json) else {
        return folders_json.to_string();
    };
    if let Ok(idx) = usize::try_from(index)
        && idx < folders.len()
    {
        folders.remove(idx);
    }
    serde_json::to_string(&folders).unwrap_or_else(|_| folders_json.to_string())
}

#[cfg(test)]
mod tests;
