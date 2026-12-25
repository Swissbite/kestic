// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fields of the exclude rules editor: read from [`ExcludeRules`], written back to them
//! and compared with the saved ones.

use crate::excludes::{
    ExcludeRule, ExcludeRules, TRASH_EXCLUDE_PATTERNS, expand_folder_rule_path, folder_rule_line,
    glob_components_match, has_importable_exclude_folders, is_ancestor_exclusion,
    is_whole_dir_pattern, matched_ancestor_prefix_for_exclusion, normalize_folder_rule,
    normalize_home_brace_prefix, pattern_component_covers, pattern_components,
    pattern_components_cover, restic_pattern_matches, segment_could_overlap, strip_trailing_slash,
};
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

/// Kind of advisory warning emitted by [`lint_exclude_rules`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeLintKind {
    #[default]
    IneffectiveNegation,
    MissingEnvPrefix,
    DuplicateRule,
}

/// Advisory warning emitted when an exclude rule is ineffective, missing `$`, or redundant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludeLintWarning {
    #[serde(default)]
    pub kind: ExcludeLintKind,
    /// 1-based line number inside `ExcludeRules::lines`.
    pub line_number: usize,
    /// The rule on that line that triggered the warning (e.g. `"!dir/inner"`).
    pub rule: String,
    /// The parent rule, conflicting rule, or environment variable name.
    pub parent_rule: String,
    /// 1-based line number of `parent_rule` inside `ExcludeRules::lines`, when it comes from an expert line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_line_number: Option<usize>,
    /// Suggested replacement (empty when the fix is removing the line or no quick-fix exists).
    pub suggested_fix: String,
}

const KNOWN_ENV_PREFIXES: [&str; 1] = ["HOME"];

fn detect_missing_env_prefix(pat: &str, negated: bool) -> Option<(&'static str, String)> {
    let trimmed = pat.trim();
    if trimmed.starts_with('/')
        || trimmed.starts_with('$')
        || trimmed.starts_with('\\')
        || !trimmed.contains('/')
    {
        return None;
    }
    let first = trimmed.split('/').next().unwrap_or("");
    let env_name = KNOWN_ENV_PREFIXES.iter().copied().find(|&k| k == first)?;
    let prefix = if negated { "!" } else { "" };
    Some((env_name, format!("{prefix}${trimmed}")))
}

fn is_anchored_pattern(pat: &str) -> bool {
    let t = normalize_home_brace_prefix(pat.trim());
    t.starts_with('/') || t == "$HOME" || t.starts_with("$HOME/")
}

fn components_overlap(a: &[&str], b: &[&str], ignore_case: bool) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| segment_could_overlap(x, y, ignore_case))
}

fn component_has_env_var(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => i += seg[i + 1..].find(']').map_or(1, |c| c + 2),
            b'$' if bytes
                .get(i + 1)
                .is_some_and(|&n| n.is_ascii_alphabetic() || n == b'_' || n == b'{') =>
            {
                return true;
            }
            _ => i += 1,
        }
    }
    false
}

fn unanchored_overlaps_components(u: &[&str], p: &[&str], ignore_case: bool) -> bool {
    if u.is_empty() || p.is_empty() {
        return false;
    }
    if u.contains(&"**")
        || p.contains(&"**")
        || u.iter().any(|c| component_has_env_var(c))
        || p.iter().any(|c| component_has_env_var(c))
    {
        return true;
    }
    if u.len() <= p.len() {
        p.windows(u.len())
            .any(|w| components_overlap(u, w, ignore_case))
    } else {
        u.windows(p.len())
            .any(|w| components_overlap(w, p, ignore_case))
    }
}

fn pattern_could_overlap(a: &str, b: &str, ignore_case: bool) -> bool {
    let a_clean = normalize_home_brace_prefix(strip_trailing_slash(a.trim()));
    let b_clean = normalize_home_brace_prefix(strip_trailing_slash(b.trim()));
    if a_clean == "**" || b_clean == "**" {
        return true;
    }
    let a_comps = pattern_components(&a_clean);
    let b_comps = pattern_components(&b_clean);
    if a_comps.is_empty() || b_comps.is_empty() {
        return false;
    }
    let a_env_prefix = component_has_env_var(a_comps[0]);
    let b_env_prefix = component_has_env_var(b_comps[0]);
    if a_env_prefix || b_env_prefix {
        // Only `$HOME/...` (always an absolute path) sharing the exact `$HOME` prefix without a
        // leading `/` mismatch can be narrowed component-by-component; any other `$VAR` may expand
        // to a relative or multi-segment path.
        let both_home = a_clean.starts_with("$HOME")
            && b_clean.starts_with("$HOME")
            && a_comps[0] == "$HOME"
            && b_comps[0] == "$HOME";
        if !both_home {
            return true;
        }
    }
    let a_anch = is_anchored_pattern(&a_clean);
    let b_anch = is_anchored_pattern(&b_clean);

    if a_anch && b_anch {
        let prefix_len = |comps: &[&str]| {
            comps
                .iter()
                .enumerate()
                .position(|(i, &c)| c == "**" || (i > 0 && component_has_env_var(c)))
                .unwrap_or(comps.len())
        };
        let common = prefix_len(&a_comps).min(prefix_len(&b_comps));
        return components_overlap(&a_comps[..common], &b_comps[..common], ignore_case);
    }

    if a_anch {
        return unanchored_overlaps_components(&b_comps, &a_comps, ignore_case);
    }
    if b_anch {
        return unanchored_overlaps_components(&a_comps, &b_comps, ignore_case);
    }
    unanchored_overlaps_components(&a_comps, &b_comps, ignore_case)
}

fn patterns_equal(a: &str, b: &str, ignore_case: bool) -> bool {
    let a_clean = normalize_home_brace_prefix(strip_trailing_slash(a.trim()));
    let b_clean = normalize_home_brace_prefix(strip_trailing_slash(b.trim()));
    if ignore_case {
        a_clean.to_lowercase() == b_clean.to_lowercase()
    } else {
        a_clean == b_clean
    }
}

fn unanchored_pattern_covers(parent: &str, target: &str, ignore_case: bool) -> bool {
    if !is_whole_dir_pattern(parent) || is_anchored_pattern(parent) {
        return false;
    }
    let parent_norm = normalize_home_brace_prefix(strip_trailing_slash(parent.trim()));
    let target_norm = normalize_home_brace_prefix(strip_trailing_slash(target.trim()));
    let parent_comps = pattern_components(&parent_norm);
    let target_comps = pattern_components(&target_norm);
    if parent_comps.is_empty() || target_comps.is_empty() {
        return false;
    }
    if parent_comps[0] == "**" {
        return pattern_components_cover(&parent_comps, &target_comps, ignore_case);
    }
    if parent_comps.len() == 1 {
        return target_comps
            .last()
            .is_some_and(|seg| pattern_component_covers(parent_comps[0], seg, ignore_case));
    }
    for start in 0..target_comps.len() {
        if pattern_components_cover(&parent_comps, &target_comps[start..], ignore_case) {
            return true;
        }
    }
    false
}

fn pattern_matches_dir_target(pat: &str, dir_pat: &str, ignore_case: bool) -> bool {
    let dir_norm = normalize_home_brace_prefix(strip_trailing_slash(dir_pat.trim()));
    let pat_norm = normalize_home_brace_prefix(strip_trailing_slash(pat.trim()));
    let dir_comps = pattern_components(&dir_norm);
    if dir_comps.is_empty() {
        return false;
    }
    let dir_is_home = dir_norm == "$HOME" || dir_norm.starts_with("$HOME/");
    let pat_is_home = pat_norm == "$HOME" || pat_norm.starts_with("$HOME/");
    let dir_anchored = dir_norm.starts_with('/') || dir_is_home;
    if (pat_norm.starts_with('/') || pat_is_home) && !dir_anchored {
        return false;
    }
    if dir_is_home && pat_norm.starts_with('/') {
        let pat_comps = pattern_components(&pat_norm);
        if pat_comps.first() == Some(&"**") {
            return glob_components_match(&pat_comps, &dir_comps, ignore_case);
        }
        let tail = &dir_comps[1..];
        if tail.is_empty() || pat_comps.len() < dir_comps.len() {
            return false;
        }
        return glob_components_match(
            &pat_comps[pat_comps.len() - tail.len()..],
            tail,
            ignore_case,
        );
    }
    if dir_norm.starts_with('/') && pat_is_home {
        let pat_comps = pattern_components(&pat_norm);
        let tail = &pat_comps[1..];
        if tail.is_empty() || dir_comps.len() < pat_comps.len() {
            return false;
        }
        return glob_components_match(
            tail,
            &dir_comps[dir_comps.len() - tail.len()..],
            ignore_case,
        );
    }
    restic_pattern_matches(&pat_norm, &dir_comps, false, ignore_case)
}

fn active_parent_exclusion_for_negation<'a>(
    parent: &'a str,
    matched_ancestor: &str,
    suggested_fix: Option<&'a str>,
    p_idx: usize,
    active_exclusions: &'a [(String, Option<String>, usize)],
    active_negations: &[(String, usize)],
    ignore_case: bool,
) -> Option<(&'a str, Option<&'a str>, usize)> {
    let matches_target = |rule: &str| -> bool {
        pattern_matches_dir_target(rule, parent, ignore_case)
            || (matched_ancestor != parent
                && pattern_matches_dir_target(rule, matched_ancestor, ignore_case))
    };
    let latest_neg = active_negations
        .iter()
        .filter(|(neg, n_idx)| *n_idx > p_idx && matches_target(neg))
        .map(|(_, n_idx)| *n_idx)
        .max();
    let Some(n_idx) = latest_neg else {
        return Some((parent, suggested_fix, p_idx));
    };
    active_exclusions
        .iter()
        .rev()
        .find_map(|(re_ex, re_fix, e_idx)| {
            (*e_idx > n_idx && is_whole_dir_pattern(re_ex) && matches_target(re_ex)).then_some((
                re_ex.as_str(),
                re_fix.as_deref(),
                *e_idx,
            ))
        })
}

fn check_duplicate_or_redundant(
    pat: &str,
    line_no: usize,
    active_exclusions: &[(String, Option<String>, usize)],
    active_negations: &[(String, usize)],
    ignore_case: bool,
) -> Option<ExcludeLintWarning> {
    if let Some((parent, _, p_idx)) = active_exclusions
        .iter()
        .rev()
        .find(|(p, _, _)| patterns_equal(p, pat, ignore_case))
    {
        let overridden_since = active_negations
            .iter()
            .any(|(neg, n_idx)| n_idx > p_idx && pattern_could_overlap(neg, pat, ignore_case));
        if !overridden_since {
            return Some(ExcludeLintWarning {
                kind: ExcludeLintKind::DuplicateRule,
                line_number: line_no,
                rule: pat.to_string(),
                parent_rule: parent.clone(),
                parent_line_number: None,
                suggested_fix: String::new(),
            });
        }
    }
    if is_whole_dir_pattern(pat)
        && let Some((parent, _, p_idx)) = active_exclusions.iter().rev().find(|(p, _, _)| {
            is_ancestor_exclusion(p, pat, ignore_case)
                || unanchored_pattern_covers(p, pat, ignore_case)
        })
    {
        let covered_by_negation = active_negations
            .iter()
            .any(|(neg, n_idx)| n_idx > p_idx && pattern_could_overlap(neg, pat, ignore_case));
        if !covered_by_negation {
            return Some(ExcludeLintWarning {
                kind: ExcludeLintKind::DuplicateRule,
                line_number: line_no,
                rule: pat.to_string(),
                parent_rule: parent.clone(),
                parent_line_number: None,
                suggested_fix: String::new(),
            });
        }
    }
    None
}

/// Checks `rules` for ineffective `!` negation rules, missing `$` on `HOME/...` prefixes,
/// and duplicate/redundant rules. Non-blocking: produces warnings only, never prevents saving.
pub fn lint_exclude_rules(rules: &ExcludeRules) -> Vec<ExcludeLintWarning> {
    let mut active_exclusions: Vec<(String, Option<String>, usize)> = Vec::new();
    for folder in &rules.folders {
        let trimmed = folder.trim();
        if !trimmed.is_empty() {
            let line = folder_rule_line(strip_trailing_slash(trimmed));
            let fix = format!("{line}/*");
            active_exclusions.push((line, Some(fix), 0));
        }
    }
    if rules.exclude_trash {
        for pat in TRASH_EXCLUDE_PATTERNS {
            active_exclusions.push((pat.to_string(), None, 0));
        }
    }

    let mut active_negations: Vec<(String, usize)> = Vec::new();
    let mut warnings = Vec::new();
    for (idx, raw_line) in rules.lines.iter().enumerate() {
        let line_no = idx + 1;
        let Some(parsed) = ExcludeRule::parse_line(raw_line) else {
            continue;
        };
        match parsed {
            ExcludeRule::Pattern(pat) => {
                if let Some((env_name, suggested_fix)) = detect_missing_env_prefix(&pat, false) {
                    warnings.push(ExcludeLintWarning {
                        kind: ExcludeLintKind::MissingEnvPrefix,
                        line_number: line_no,
                        rule: pat,
                        parent_rule: env_name.to_string(),
                        parent_line_number: None,
                        suggested_fix,
                    });
                    continue;
                }
                if let Some(dup_warn) = check_duplicate_or_redundant(
                    &pat,
                    line_no,
                    &active_exclusions,
                    &active_negations,
                    rules.ignore_case,
                ) {
                    warnings.push(dup_warn);
                    continue;
                }
                let clean = strip_trailing_slash(pat.trim());
                let fix = if is_whole_dir_pattern(&pat) {
                    Some(format!("{clean}/*"))
                } else {
                    None
                };
                active_exclusions.push((pat, fix, line_no));
            }
            ExcludeRule::Negated(neg_pat) => {
                if let Some((env_name, suggested_fix)) = detect_missing_env_prefix(&neg_pat, true) {
                    warnings.push(ExcludeLintWarning {
                        kind: ExcludeLintKind::MissingEnvPrefix,
                        line_number: line_no,
                        rule: format!("!{neg_pat}"),
                        parent_rule: env_name.to_string(),
                        parent_line_number: None,
                        suggested_fix,
                    });
                    continue;
                }
                // Only consider exclusions active *before* or unconditionally via folders/trash,
                // unless the excluded parent directory itself was negated and not re-excluded.
                if let Some((parent, suggested_fix, blocker_idx)) =
                    active_exclusions.iter().rev().find_map(|(p, fix, p_idx)| {
                        let matched_ancestor =
                            matched_ancestor_prefix_for_exclusion(p, &neg_pat, rules.ignore_case)?;
                        active_parent_exclusion_for_negation(
                            p,
                            &matched_ancestor,
                            fix.as_deref(),
                            *p_idx,
                            &active_exclusions,
                            &active_negations,
                            rules.ignore_case,
                        )
                    })
                {
                    warnings.push(ExcludeLintWarning {
                        kind: ExcludeLintKind::IneffectiveNegation,
                        line_number: line_no,
                        rule: format!("!{neg_pat}"),
                        parent_rule: parent.to_string(),
                        parent_line_number: (blocker_idx > 0).then_some(blocker_idx),
                        suggested_fix: suggested_fix.unwrap_or_default().to_string(),
                    });
                    continue;
                }
                if let Some((prev_neg, n_idx)) = active_negations
                    .iter()
                    .rev()
                    .find(|(n, _)| patterns_equal(n, &neg_pat, rules.ignore_case))
                {
                    let re_excluded_since = active_exclusions.iter().any(|(p, _, p_idx)| {
                        p_idx > n_idx && pattern_could_overlap(p, &neg_pat, rules.ignore_case)
                    });
                    if !re_excluded_since {
                        let prev_clean = strip_trailing_slash(prev_neg.trim());
                        warnings.push(ExcludeLintWarning {
                            kind: ExcludeLintKind::DuplicateRule,
                            line_number: line_no,
                            rule: format!("!{neg_pat}"),
                            parent_rule: format!("!{prev_clean}"),
                            parent_line_number: None,
                            suggested_fix: String::new(),
                        });
                        continue;
                    }
                }
                active_negations.push((neg_pat, line_no));
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests;
