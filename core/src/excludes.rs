// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exclude rules, linting, and path evaluation.

use crate::model::{Destination, DestinationId, DestinationKind, ModelError};
use crate::mount::normalize_lexical_path;
use crate::restore::target::resolve_path;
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

fn has_unescaped_glob_meta(s: &str) -> bool {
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

pub(crate) fn strip_trailing_slash(s: &str) -> &str {
    if s == "/" { s } else { s.trim_end_matches('/') }
}

pub(crate) fn is_whole_dir_pattern(pat: &str) -> bool {
    let trimmed = pat.trim();
    if trimmed.is_empty() {
        return false;
    }
    let clean = strip_trailing_slash(trimmed);
    !clean.ends_with("/*") && !clean.ends_with("/**") && !clean.ends_with('\\')
}

pub(crate) fn pattern_components(pat: &str) -> Vec<&str> {
    let clean = strip_trailing_slash(pat.trim());
    clean
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .collect()
}

pub(crate) fn normalize_home_brace_prefix(pat: &str) -> std::borrow::Cow<'_, str> {
    if pat == "${HOME}" {
        std::borrow::Cow::Borrowed("$HOME")
    } else if let Some(rest) = pat.strip_prefix("${HOME}/") {
        std::borrow::Cow::Owned(format!("$HOME/{rest}"))
    } else {
        std::borrow::Cow::Borrowed(pat)
    }
}

fn unescape_glob_literal(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    let mut chars = seg.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            } else {
                out.push('\\');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn collapse_escaped_dollars(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("$$") {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("$$") {
        out.push_str(&rest[..pos]);
        out.push('$');
        rest = &rest[pos + 2..];
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

pub(crate) fn segment_has_env_var(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if bytes.get(i + 1) == Some(&b'$') {
                i += 2;
                continue;
            }
            if bytes.get(i + 1) == Some(&b'{') && seg[i + 2..].contains('}') {
                return true;
            }
            if bytes
                .get(i + 1)
                .is_some_and(|&n| n.is_ascii_alphanumeric() || n == b'_')
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Returns `true` when pattern component `parent_comp` provably covers every path segment matched
/// by `target_comp` (either identical tokens, or `target_comp` is a concrete literal path segment
/// with no unescaped glob metacharacters or env vars whose unescaped text matches `parent_comp`).
pub(crate) fn pattern_component_covers(
    parent_comp: &str,
    target_comp: &str,
    ignore_case: bool,
) -> bool {
    let exact = if ignore_case {
        parent_comp.to_lowercase() == target_comp.to_lowercase()
    } else {
        parent_comp == target_comp
    };
    if exact {
        return true;
    }
    if segment_has_env_var(parent_comp)
        || segment_has_env_var(target_comp)
        || has_unescaped_glob_meta(target_comp)
    {
        return false;
    }
    let parent_norm = collapse_escaped_dollars(parent_comp);
    let target_norm = collapse_escaped_dollars(target_comp);
    let literal = unescape_glob_literal(&target_norm);
    glob_segment_matches(&parent_norm, &literal, ignore_case)
}

/// Returns `true` when `parent_comps` provably covers every path matched by `target_comps`
/// (`**` in `parent_comps` matches 0+ arbitrary components; non-`**` segments use
/// [`pattern_component_covers`]).
pub(crate) fn pattern_components_cover(
    parent_comps: &[&str],
    target_comps: &[&str],
    ignore_case: bool,
) -> bool {
    let stride = target_comps.len() + 1;
    let mut failed = if parent_comps.contains(&"**") {
        vec![false; (parent_comps.len() + 1) * stride]
    } else {
        Vec::new()
    };
    pattern_components_cover_dp(parent_comps, target_comps, ignore_case, stride, &mut failed)
}

fn pattern_components_cover_dp(
    mut parent_comps: &[&str],
    target_comps: &[&str],
    ignore_case: bool,
    stride: usize,
    failed: &mut [bool],
) -> bool {
    while parent_comps.len() >= 2 && parent_comps[0] == "**" && parent_comps[1] == "**" {
        parent_comps = &parent_comps[1..];
    }
    if parent_comps.is_empty() {
        return target_comps.is_empty();
    }
    if !failed.is_empty() {
        let idx = parent_comps.len() * stride + target_comps.len();
        if failed[idx] {
            return false;
        }
        failed[idx] = true;
    }
    if parent_comps[0] == "**" {
        return pattern_components_cover_dp(
            &parent_comps[1..],
            target_comps,
            ignore_case,
            stride,
            failed,
        ) || (!target_comps.is_empty()
            && pattern_components_cover_dp(
                parent_comps,
                &target_comps[1..],
                ignore_case,
                stride,
                failed,
            ));
    }
    if target_comps.is_empty() {
        return false;
    }
    pattern_component_covers(parent_comps[0], target_comps[0], ignore_case)
        && pattern_components_cover_dp(
            &parent_comps[1..],
            &target_comps[1..],
            ignore_case,
            stride,
            failed,
        )
}

pub(crate) fn matched_ancestor_prefix_for_exclusion(
    parent_pat: &str,
    negated_pat: &str,
    ignore_case: bool,
) -> Option<String> {
    if !is_whole_dir_pattern(parent_pat) {
        return None;
    }
    let parent_norm = normalize_home_brace_prefix(strip_trailing_slash(parent_pat.trim()));
    let neg_norm = normalize_home_brace_prefix(strip_trailing_slash(negated_pat.trim()));
    let parent_anchored = parent_norm.starts_with('/');
    let neg_anchored = neg_norm.starts_with('/');
    let parent_is_home = parent_norm == "$HOME" || parent_norm.starts_with("$HOME/");
    let neg_is_home = neg_norm == "$HOME" || neg_norm.starts_with("$HOME/");
    let parent_comps = pattern_components(&parent_norm);
    let neg_comps = pattern_components(&neg_norm);
    // Trailing `**` components match zero path segments in restic (`!dir/**` matches `dir`
    // itself), so only prefixes ending before the last non-`**` segment are strict ancestors.
    let strict_end = neg_comps.iter().rposition(|&c| c != "**")?;
    if parent_comps.is_empty() || strict_end == 0 {
        return None;
    }

    let build_prefix = |len: usize| -> String {
        let joined = neg_comps[..len].join("/");
        if neg_anchored {
            format!("/{joined}")
        } else {
            joined
        }
    };

    if parent_comps[0] == "**" {
        for prefix_len in 1..=strict_end {
            if pattern_components_cover(&parent_comps, &neg_comps[..prefix_len], ignore_case) {
                return Some(build_prefix(prefix_len));
            }
        }
        return None;
    }

    if parent_anchored || parent_is_home {
        if parent_anchored != neg_anchored || parent_is_home != neg_is_home {
            return None;
        }
        for prefix_len in 1..=strict_end {
            if pattern_components_cover(&parent_comps, &neg_comps[..prefix_len], ignore_case) {
                return Some(build_prefix(prefix_len));
            }
        }
        return None;
    }

    // Unanchored multi-component whole-dir pattern (e.g. `a/b`) matches any strict ancestor suffix.
    if parent_comps.len() > 1 {
        for prefix_len in 1..=strict_end {
            for start in 0..prefix_len {
                if pattern_components_cover(
                    &parent_comps,
                    &neg_comps[start..prefix_len],
                    ignore_case,
                ) {
                    return Some(build_prefix(prefix_len));
                }
            }
        }
        return None;
    }

    // Single-component unanchored whole-dir pattern (e.g. `dir`, `d*`) matches any strict ancestor component.
    let target = parent_comps[0];
    for (idx, comp) in neg_comps[..strict_end].iter().enumerate() {
        if pattern_component_covers(target, comp, ignore_case) {
            return Some(build_prefix(idx + 1));
        }
    }
    None
}

pub(crate) fn is_ancestor_exclusion(
    parent_pat: &str,
    negated_pat: &str,
    ignore_case: bool,
) -> bool {
    matched_ancestor_prefix_for_exclusion(parent_pat, negated_pat, ignore_case).is_some()
}

fn next_glob_token(p: &[char]) -> (&[char], &[char]) {
    if p[0] == '\\' && p.len() > 1 {
        (&p[..2], &p[2..])
    } else if p[0] == '['
        && let Some(end) = p[1..].iter().position(|&c| c == ']')
    {
        (&p[..end + 2], &p[end + 2..])
    } else {
        (&p[..1], &p[1..])
    }
}

fn token_literal(tok: &[char], ignore_case: bool) -> Option<char> {
    let ch = match tok {
        ['\\', c] => *c,
        [c] if !matches!(c, '*' | '?' | '[') => *c,
        _ => return None,
    };
    Some(if ignore_case {
        ch.to_ascii_lowercase()
    } else {
        ch
    })
}

fn globs_intersect_dp(
    p1: &[char],
    p2: &[char],
    failed: &mut std::collections::HashSet<(usize, usize)>,
) -> bool {
    let mut p1 = p1;
    let mut p2 = p2;
    while p1.len() >= 2 && p1[0] == '*' && p1[1] == '*' {
        p1 = &p1[1..];
    }
    while p2.len() >= 2 && p2[0] == '*' && p2[1] == '*' {
        p2 = &p2[1..];
    }
    if !failed.insert((p1.len(), p2.len())) {
        return false;
    }
    match (p1.first(), p2.first()) {
        (None, None) => true,
        (Some(&'*'), _) => {
            globs_intersect_dp(&p1[1..], p2, failed)
                || (!p2.is_empty() && {
                    let (_, rest2) = next_glob_token(p2);
                    globs_intersect_dp(p1, rest2, failed)
                })
        }
        (_, Some(&'*')) => {
            globs_intersect_dp(p1, &p2[1..], failed)
                || (!p1.is_empty() && {
                    let (_, rest1) = next_glob_token(p1);
                    globs_intersect_dp(rest1, p2, failed)
                })
        }
        (None, _) | (_, None) => false,
        (Some(_), Some(_)) => {
            let (t1, r1) = next_glob_token(p1);
            let (t2, r2) = next_glob_token(p2);
            let matches = match (token_literal(t1, false), token_literal(t2, false)) {
                (Some(c1), Some(c2)) => c1 == c2,
                (Some(c), None) => t2 == ['?'] || glob_segment_rec(t2, &[c]),
                (None, Some(c)) => t1 == ['?'] || glob_segment_rec(t1, &[c]),
                (None, None) => true,
            };
            matches && globs_intersect_dp(r1, r2, failed)
        }
    }
}

pub(crate) fn segment_could_overlap(s1: &str, s2: &str, ignore_case: bool) -> bool {
    let s1 = collapse_escaped_dollars(s1);
    let s2 = collapse_escaped_dollars(s2);
    let c1: Vec<char> = if ignore_case {
        s1.to_lowercase().chars().collect()
    } else {
        s1.chars().collect()
    };
    let c2: Vec<char> = if ignore_case {
        s2.to_lowercase().chars().collect()
    } else {
        s2.chars().collect()
    };
    let mut failed = std::collections::HashSet::new();
    globs_intersect_dp(&c1, &c2, &mut failed)
}

fn glob_segment_matches(pat: &str, text: &str, ignore_case: bool) -> bool {
    if !pat.contains(['*', '?', '[', '\\']) {
        return if ignore_case {
            pat.to_lowercase() == text.to_lowercase()
        } else {
            pat == text
        };
    }
    let to_chars = |s: &str| -> Vec<char> {
        if ignore_case {
            s.to_lowercase().chars().collect()
        } else {
            s.chars().collect()
        }
    };
    glob_segment_rec(&to_chars(pat), &to_chars(text))
}

fn glob_segment_rec(p: &[char], t: &[char]) -> bool {
    let stride = t.len() + 1;
    let mut failed = if p.contains(&'*') {
        vec![false; (p.len() + 1) * stride]
    } else {
        Vec::new()
    };
    glob_segment_dp(p, t, stride, &mut failed)
}

fn glob_segment_dp(mut p: &[char], t: &[char], stride: usize, failed: &mut [bool]) -> bool {
    while p.len() >= 2 && p[0] == '*' && p[1] == '*' {
        p = &p[1..];
    }
    if p.is_empty() {
        return t.is_empty();
    }
    if !failed.is_empty() {
        let idx = p.len() * stride + t.len();
        if failed[idx] {
            return false;
        }
        failed[idx] = true;
    }
    match p[0] {
        '*' => {
            glob_segment_dp(&p[1..], t, stride, failed)
                || (!t.is_empty() && glob_segment_dp(p, &t[1..], stride, failed))
        }
        '?' => !t.is_empty() && glob_segment_dp(&p[1..], &t[1..], stride, failed),
        // As in restic, `\` takes the next character literally; a lone `\` at the end matches
        // nothing.
        '\\' => {
            p.len() > 1
                && !t.is_empty()
                && t[0] == p[1]
                && glob_segment_dp(&p[2..], &t[1..], stride, failed)
        }
        '[' => {
            if t.is_empty() {
                return false;
            }
            if let Some(close) = p[1..].iter().position(|&c| c == ']') {
                let class = &p[1..1 + close];
                let negate = class.first().is_some_and(|&c| c == '!' || c == '^');
                let inner = if negate { &class[1..] } else { class };
                let ch = t[0];
                let mut matched = false;
                let mut i = 0;
                while i < inner.len() {
                    if i + 2 < inner.len() && inner[i + 1] == '-' {
                        if inner[i] <= ch && ch <= inner[i + 2] {
                            matched = true;
                        }
                        i += 3;
                    } else {
                        if inner[i] == ch {
                            matched = true;
                        }
                        i += 1;
                    }
                }
                if negate {
                    matched = !matched;
                }
                matched && glob_segment_dp(&p[2 + close..], &t[1..], stride, failed)
            } else {
                t[0] == '[' && glob_segment_dp(&p[1..], &t[1..], stride, failed)
            }
        }
        c => !t.is_empty() && t[0] == c && glob_segment_dp(&p[1..], &t[1..], stride, failed),
    }
}

pub(crate) fn glob_components_match(
    pat_comps: &[&str],
    path_comps: &[&str],
    ignore_case: bool,
) -> bool {
    let stride = path_comps.len() + 1;
    let mut failed = if pat_comps.contains(&"**") {
        vec![false; (pat_comps.len() + 1) * stride]
    } else {
        Vec::new()
    };
    glob_components_dp(pat_comps, path_comps, ignore_case, stride, &mut failed)
}

fn glob_components_dp(
    mut pat_comps: &[&str],
    path_comps: &[&str],
    ignore_case: bool,
    stride: usize,
    failed: &mut [bool],
) -> bool {
    while pat_comps.len() >= 2 && pat_comps[0] == "**" && pat_comps[1] == "**" {
        pat_comps = &pat_comps[1..];
    }
    if pat_comps.is_empty() {
        return path_comps.is_empty();
    }
    if !failed.is_empty() {
        let idx = pat_comps.len() * stride + path_comps.len();
        if failed[idx] {
            return false;
        }
        failed[idx] = true;
    }
    if pat_comps[0] == "**" {
        return glob_components_dp(&pat_comps[1..], path_comps, ignore_case, stride, failed)
            || (!path_comps.is_empty()
                && glob_components_dp(pat_comps, &path_comps[1..], ignore_case, stride, failed));
    }
    if path_comps.is_empty() {
        return false;
    }
    glob_segment_matches(pat_comps[0], path_comps[0], ignore_case)
        && glob_components_dp(
            &pat_comps[1..],
            &path_comps[1..],
            ignore_case,
            stride,
            failed,
        )
}

pub(crate) fn restic_pattern_matches(
    pattern: &str,
    path_comps: &[&str],
    match_ancestors: bool,
    ignore_case: bool,
) -> bool {
    let trimmed = strip_trailing_slash(pattern.trim());
    if trimmed.is_empty() {
        return false;
    }
    let pat_comps: Vec<&str> = trimmed
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .collect();
    if pat_comps.is_empty() {
        return false;
    }

    let check_slice = |slice: &[&str]| -> bool {
        if pat_comps.len() == 1 && !trimmed.starts_with('/') && pat_comps[0] != "**" {
            // Unanchored single pattern matches any single basename component (when checking sub-slices)
            slice
                .last()
                .is_some_and(|seg| glob_segment_matches(pat_comps[0], seg, ignore_case))
        } else if trimmed.starts_with('/') || pat_comps[0] == "**" {
            glob_components_match(&pat_comps, slice, ignore_case)
        } else {
            // Unanchored multi-component or wildcard pattern matches suffix OR full relative slice
            for start in 0..slice.len() {
                if glob_components_match(&pat_comps, &slice[start..], ignore_case) {
                    return true;
                }
            }
            false
        }
    };

    if check_slice(path_comps) {
        return true;
    }
    if match_ancestors {
        for prefix_len in 1..path_comps.len() {
            if check_slice(&path_comps[..prefix_len]) {
                return true;
            }
        }
    }
    false
}

/// Which part of the exclude configuration matched a tested path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeMatchSource {
    Empty,
    None,
    Folder,
    Trash,
    Expert,
}

/// Result of testing a path against [`ExcludeRules`] («Test path…»).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludePathTestResult {
    pub included: bool,
    pub matched_rule: Option<String>,
    /// 1-based line number in expert `lines` if matched by an expert rule.
    pub matched_line: Option<usize>,
    pub matched_source: ExcludeMatchSource,
}

fn expand_home_var(pattern: &str, home_dir: Option<&Path>) -> String {
    let resolved_home = home_dir
        .map(Path::to_path_buf)
        .or_else(crate::mount::current_home_dir);
    let home_str = resolved_home
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());

    let bytes = pattern.as_bytes();
    let mut out = String::with_capacity(pattern.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            let ch = pattern[i..].chars().next().expect("non-empty");
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        // `$$` escapes a literal `$`, matching restic's exclude-file env expansion.
        if bytes.get(i + 1) == Some(&b'$') {
            out.push('$');
            i += 2;
            continue;
        }
        // `${NAME}` braced variable token.
        if bytes.get(i + 1) == Some(&b'{')
            && let Some(close_rel) = pattern[i + 2..].find('}')
        {
            let var_name = &pattern[i + 2..i + 2 + close_rel];
            if var_name == "HOME" {
                if let Some(ref home) = home_str {
                    out.push_str(home);
                }
            } else if !var_name.is_empty()
                && let Ok(val) = std::env::var(var_name)
            {
                out.push_str(&val);
            }
            i += 2 + close_rel + 1;
            continue;
        }
        // `$NAME` bare identifier token (`[A-Za-z0-9_]+`), matching Go's `os.ExpandEnv`.
        let start = i + 1;
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if end > start {
            let var_name = &pattern[start..end];
            if var_name == "HOME" {
                if let Some(ref home) = home_str {
                    out.push_str(home);
                }
            } else if let Ok(val) = std::env::var(var_name) {
                out.push_str(&val);
            }
            i = end;
        } else {
            // Lone `$` (such as `[$]`, `$/`, or trailing `$`) stays literal.
            out.push('$');
            i += 1;
        }
    }
    out
}

enum CompiledExcludeRule {
    Folder {
        display: String,
        expanded: String,
    },
    Trash {
        display: &'static str,
        expanded: String,
    },
    ExpertPattern {
        line_no: usize,
        display: String,
        expanded: String,
    },
    ExpertNegated {
        line_no: usize,
        display: String,
        expanded: String,
    },
}

fn compile_exclude_rules(
    rules: &ExcludeRules,
    home_dir: Option<&Path>,
) -> Vec<CompiledExcludeRule> {
    let mut compiled = Vec::with_capacity(
        rules.folders.len()
            + usize::from(rules.exclude_trash) * TRASH_EXCLUDE_PATTERNS.len()
            + rules.lines.len(),
    );
    for folder in &rules.folders {
        let norm_folder = normalize_folder_rule(folder, home_dir);
        if norm_folder.is_empty() {
            continue;
        }
        let expanded = expand_home_var(&folder_rule_line(&norm_folder), home_dir);
        compiled.push(CompiledExcludeRule::Folder {
            display: folder.clone(),
            expanded,
        });
    }
    if rules.exclude_trash {
        for &pat in &TRASH_EXCLUDE_PATTERNS {
            compiled.push(CompiledExcludeRule::Trash {
                display: pat,
                expanded: expand_home_var(pat, home_dir),
            });
        }
    }
    for (idx, raw_line) in rules.lines.iter().enumerate() {
        let line_no = idx + 1;
        let Some(parsed) = ExcludeRule::parse_line(raw_line) else {
            continue;
        };
        match parsed {
            ExcludeRule::Pattern(pat) => {
                let expanded = expand_home_var(&pat, home_dir);
                compiled.push(CompiledExcludeRule::ExpertPattern {
                    line_no,
                    display: pat,
                    expanded,
                });
            }
            ExcludeRule::Negated(neg) => {
                let expanded = expand_home_var(&neg, home_dir);
                compiled.push(CompiledExcludeRule::ExpertNegated {
                    line_no,
                    display: format!("!{neg}"),
                    expanded,
                });
            }
        }
    }
    compiled
}

fn eval_compiled_rules_on_prefix(
    compiled: &[CompiledExcludeRule],
    prefix: &[&str],
    ignore_case: bool,
) -> ExcludePathTestResult {
    let mut excluded = false;
    let mut matched_rule: Option<String> = None;
    let mut matched_line: Option<usize> = None;
    let mut matched_source = ExcludeMatchSource::None;

    for rule in compiled {
        match rule {
            CompiledExcludeRule::Folder { display, expanded } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = true;
                    matched_rule = Some(display.clone());
                    matched_line = None;
                    matched_source = ExcludeMatchSource::Folder;
                }
            }
            CompiledExcludeRule::Trash { display, expanded } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = true;
                    matched_rule = Some((*display).to_string());
                    matched_line = None;
                    matched_source = ExcludeMatchSource::Trash;
                }
            }
            CompiledExcludeRule::ExpertPattern {
                line_no,
                display,
                expanded,
            } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = true;
                    matched_rule = Some(display.clone());
                    matched_line = Some(*line_no);
                    matched_source = ExcludeMatchSource::Expert;
                }
            }
            CompiledExcludeRule::ExpertNegated {
                line_no,
                display,
                expanded,
            } => {
                if restic_pattern_matches(expanded, prefix, true, ignore_case) {
                    excluded = false;
                    matched_rule = Some(display.clone());
                    matched_line = Some(*line_no);
                    matched_source = ExcludeMatchSource::Expert;
                }
            }
        }
    }

    ExcludePathTestResult {
        included: !excluded,
        matched_rule,
        matched_line,
        matched_source,
    }
}

/// Evaluates whether `test_path` would be backed up or excluded under `rules` using restic's
/// top-down directory traversal (stopping at the first effectively excluded ancestor directory).
pub fn evaluate_exclude_path(
    rules: &ExcludeRules,
    source_root: &Path,
    home_dir: Option<&Path>,
    test_path: &str,
) -> ExcludePathTestResult {
    let raw_test = test_path.trim();
    if raw_test.is_empty() {
        return ExcludePathTestResult {
            included: true,
            matched_rule: None,
            matched_line: None,
            matched_source: ExcludeMatchSource::Empty,
        };
    }

    let candidate_path = if Path::new(raw_test).is_absolute() {
        normalize_lexical_path(Path::new(raw_test))
    } else {
        normalize_lexical_path(&source_root.join(raw_test))
    };
    let candidate_str = candidate_path.to_string_lossy().into_owned();
    let abs_comps: Vec<&str> = candidate_str
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .collect();
    if abs_comps.is_empty() {
        return ExcludePathTestResult {
            included: true,
            matched_rule: None,
            matched_line: None,
            matched_source: ExcludeMatchSource::None,
        };
    }

    let norm_src = normalize_lexical_path(source_root);
    let src_str = norm_src.to_string_lossy();
    let src_comps_len = src_str
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .count();
    let start_len = if candidate_path.starts_with(&norm_src) && src_comps_len > 0 {
        src_comps_len.min(abs_comps.len())
    } else {
        1
    };

    let compiled = compile_exclude_rules(rules, home_dir);
    let mut last_verdict = ExcludePathTestResult {
        included: true,
        matched_rule: None,
        matched_line: None,
        matched_source: ExcludeMatchSource::None,
    };
    for prefix_len in start_len..=abs_comps.len() {
        let verdict =
            eval_compiled_rules_on_prefix(&compiled, &abs_comps[..prefix_len], rules.ignore_case);
        if !verdict.included {
            return verdict;
        }
        last_verdict = verdict;
    }
    last_verdict
}

/// A local Kestic destination whose repository lies inside a backup source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRepoMatch {
    pub destination_id: DestinationId,
    pub destination_name: String,
    pub(crate) repo_path: PathBuf,
    /// Normalized folder rule (`$HOME/...` or `/...`) to add to [`ExcludeRules::folders`].
    pub normalized_rule: String,
    /// Escaped restic exclude line for expert syntax (`ExcludeRules::lines`).
    pub(crate) expert_line: String,
}

/// Resolves `source` and `repo_path` with [`resolve_path`] and, if
/// `resolved_repo` lies inside or equals `resolved_source`, returns the path relative to
/// `normalize_lexical_path(source)` plus its normalized folder rule (`$HOME/...` or `/...`).
fn match_local_repo_in_source(
    source: &Path,
    repo_path: &Path,
    home_dir: Option<&Path>,
) -> Option<(PathBuf, String)> {
    let resolved_source = resolve_path(source);
    let resolved_repo = resolve_path(repo_path);
    if resolved_source.as_os_str().is_empty() || resolved_repo.as_os_str().is_empty() {
        return None;
    }
    let rel = resolved_repo.strip_prefix(&resolved_source).ok()?;
    let base_source = if source.is_absolute() {
        normalize_lexical_path(source)
    } else {
        resolved_source.clone()
    };
    let rule_path = if rel.as_os_str().is_empty() {
        base_source
    } else {
        base_source.join(rel)
    };
    let normalized_rule = normalize_folder_rule(&rule_path.to_string_lossy(), home_dir);
    if normalized_rule.is_empty() {
        return None;
    }
    Some((rule_path, normalized_rule))
}

/// Returns the automatic normalized folder exclude rule when `destination` is a local destination
/// whose repository lies inside (or equals) `source` after resolving symbolic links and `..`.
pub fn own_repository_exclude_rule(
    source: &Path,
    destination: &Destination,
    home_dir: Option<&Path>,
) -> Option<String> {
    let DestinationKind::Local { path } = &destination.kind else {
        return None;
    };
    match_local_repo_in_source(source, path, home_dir).map(|(_, norm)| norm)
}

/// Returns all other local Kestic destinations whose repository lies inside (or equals) `source`
/// and is not already excluded by `excludes`.
pub fn find_other_repositories_in_source(
    source: &Path,
    own_destination_id: Option<&DestinationId>,
    destinations: &[Destination],
    excludes: Option<&ExcludeRules>,
    home_dir: Option<&Path>,
) -> Vec<SourceRepoMatch> {
    let mut matches = Vec::new();
    for dest in destinations {
        if own_destination_id == Some(&dest.id) {
            continue;
        }
        let DestinationKind::Local { path } = &dest.kind else {
            continue;
        };
        let Some((rule_path, normalized_rule)) = match_local_repo_in_source(source, path, home_dir)
        else {
            continue;
        };
        if let Some(rules) = excludes {
            let eval = evaluate_exclude_path(rules, source, home_dir, &rule_path.to_string_lossy());
            if !eval.included {
                continue;
            }
        }
        let expert_line = folder_rule_line(&normalized_rule);
        matches.push(SourceRepoMatch {
            destination_id: dest.id.clone(),
            destination_name: dest.name.clone(),
            repo_path: path.clone(),
            normalized_rule,
            expert_line,
        });
    }
    matches
}

/// Resolves the user's download directory from `user-dirs.dirs` (`XDG_DOWNLOAD_DIR`),
/// falling back to `$HOME/Downloads` when `user-dirs.dirs` is absent or has no entry.
pub fn user_downloads_dir(
    home_dir: Option<&Path>,
    xdg_config_home: Option<&Path>,
) -> Option<PathBuf> {
    let cfg_dir = xdg_config_home
        .map(Path::to_path_buf)
        .or_else(|| home_dir.map(|h| h.join(".config")));
    if let Some(cfg) = cfg_dir {
        let user_dirs = cfg.join("user-dirs.dirs");
        if let Ok(contents) = std::fs::read_to_string(&user_dirs) {
            for raw_line in contents.lines() {
                let line = raw_line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some(val) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
                    let unquoted = val.trim().trim_matches('"').trim_matches('\'');
                    if !unquoted.is_empty() {
                        if let Some(rest) = unquoted
                            .strip_prefix("$HOME/")
                            .or_else(|| unquoted.strip_prefix("${HOME}/"))
                        {
                            if let Some(home) = home_dir {
                                return Some(home.join(rest));
                            }
                        } else if unquoted == "$HOME" || unquoted == "${HOME}" {
                            if let Some(home) = home_dir {
                                return Some(home.to_path_buf());
                            }
                        } else {
                            return Some(PathBuf::from(unquoted));
                        }
                    }
                }
            }
        }
    }
    home_dir.map(|h| h.join("Downloads"))
}

/// Returns the default exclude rules for a backup created by the onboarding wizard:
/// `$HOME/.cache`, Trash (`$HOME/.local/share/Trash`), the user's download folder from
/// `user-dirs.dirs`, `--exclude-caches`, and `--one-file-system`.
pub fn onboarding_default_excludes(
    home_dir: Option<&Path>,
    xdg_config_home: Option<&Path>,
) -> ExcludeRules {
    let mut folders = vec!["$HOME/.cache".to_string()];
    if let Some(downloads) = user_downloads_dir(home_dir, xdg_config_home) {
        let norm = normalize_folder_rule(&downloads.to_string_lossy(), home_dir);
        if !norm.is_empty() && norm != "$HOME" && !folders.contains(&norm) {
            folders.push(norm);
        }
    }
    ExcludeRules {
        folders,
        exclude_caches: true,
        exclude_trash: true,
        one_file_system: true,
        ..ExcludeRules::default()
    }
}

pub use crate::exclude_cleanup::{
    MissingExcludeFoldersPlan, MissingExcludedFolder, MissingExpertExcludeLine,
    apply_missing_exclude_cleanup, apply_missing_exclude_cleanup_for_backup,
    is_backup_source_reachable, scan_missing_exclude_folders,
    scan_missing_exclude_folders_for_backup,
};
pub use crate::exclude_form::{ExcludeLintKind, ExcludeLintWarning, lint_exclude_rules};
pub use crate::exclude_import::{
    ExcludeFolderImportPlan, ImportSkipReason, ImportableExcludeFolder, KeptExpertRule,
    apply_exclude_folder_import, has_importable_exclude_folders, plan_exclude_folder_import,
};

#[cfg(test)]
mod tests;
