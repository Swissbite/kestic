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
enum ExcludeRule {
    Pattern(String),
    Negated(String),
}

impl ExcludeRule {
    /// Parses a non-empty, non-comment line into an [`ExcludeRule`].
    fn parse_line(line: &str) -> Option<Self> {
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
    /// Suggested replacement (empty when the fix is removing the line).
    pub suggested_fix: String,
}

fn strip_trailing_slash(s: &str) -> &str {
    if s == "/" { s } else { s.trim_end_matches('/') }
}

fn is_whole_dir_pattern(pat: &str) -> bool {
    let trimmed = pat.trim();
    if trimmed.is_empty() {
        return false;
    }
    let clean = strip_trailing_slash(trimmed);
    !clean.ends_with("/*") && !clean.ends_with("/**") && !clean.ends_with('\\')
}

fn pattern_components(pat: &str) -> Vec<&str> {
    let clean = strip_trailing_slash(pat.trim());
    clean
        .trim_start_matches('/')
        .split('/')
        .filter(|c| !c.is_empty())
        .collect()
}

fn is_ancestor_exclusion(parent_pat: &str, negated_pat: &str) -> bool {
    if !is_whole_dir_pattern(parent_pat) {
        return false;
    }
    let parent_anchored = parent_pat.trim().starts_with('/');
    let neg_anchored = negated_pat.trim().starts_with('/');
    let parent_comps = pattern_components(parent_pat);
    let neg_comps = pattern_components(negated_pat);
    if parent_comps.is_empty() || neg_comps.len() <= parent_comps.len() {
        return false;
    }

    if parent_anchored || parent_pat.contains('/') {
        if parent_anchored != neg_anchored {
            return false;
        }
        return neg_comps.starts_with(&parent_comps);
    }

    // Single-component unanchored parent pattern (e.g. `dir` excludes any `dir` subtree)
    let target = parent_comps[0];
    let has_wildcards = target.contains('*') || target.contains('?') || target.contains('[');
    if !has_wildcards {
        return neg_comps[..neg_comps.len() - 1].contains(&target);
    }
    false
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

fn segment_could_overlap(s1: &str, s2: &str, ignore_case: bool) -> bool {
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

fn is_anchored_pattern(pat: &str) -> bool {
    let t = pat.trim();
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
    let a_clean = strip_trailing_slash(a.trim());
    let b_clean = strip_trailing_slash(b.trim());
    if a_clean == "**" || b_clean == "**" {
        return true;
    }
    let a_comps = pattern_components(a_clean);
    let b_comps = pattern_components(b_clean);
    if a_comps.is_empty() || b_comps.is_empty() {
        return false;
    }
    let a_env_prefix = component_has_env_var(a_comps[0]);
    let b_env_prefix = component_has_env_var(b_comps[0]);
    if (a_env_prefix || b_env_prefix) && !(a_env_prefix && b_env_prefix && a_comps[0] == b_comps[0])
    {
        return true;
    }
    let a_anch = is_anchored_pattern(a_clean) || a_env_prefix;
    let b_anch = is_anchored_pattern(b_clean) || b_env_prefix;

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

fn is_parent_negated_after(
    parent_pat: &str,
    p_idx: usize,
    active_negations: &[(String, usize)],
    ignore_case: bool,
) -> bool {
    let parent_clean = strip_trailing_slash(parent_pat.trim());
    let parent_anchored = parent_clean.starts_with('/');
    let parent_comps = pattern_components(parent_clean);
    if parent_comps.is_empty() {
        return false;
    }
    active_negations.iter().any(|(neg, n_idx)| {
        if *n_idx <= p_idx {
            return false;
        }
        let neg_clean = strip_trailing_slash(neg.trim());
        if neg_clean.starts_with('/') && !parent_anchored {
            return false;
        }
        restic_pattern_matches(neg_clean, &parent_comps, false, ignore_case)
    })
}

fn check_duplicate_or_redundant(
    pat: &str,
    line_no: usize,
    active_exclusions: &[(String, Option<String>, usize)],
    active_negations: &[(String, usize)],
    ignore_case: bool,
) -> Option<ExcludeLintWarning> {
    let clean = strip_trailing_slash(pat.trim());
    if let Some((parent, _, p_idx)) = active_exclusions
        .iter()
        .rev()
        .find(|(p, _, _)| strip_trailing_slash(p.trim()) == clean)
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
                suggested_fix: String::new(),
            });
        }
    }
    if is_whole_dir_pattern(pat)
        && let Some((parent, _, p_idx)) = active_exclusions
            .iter()
            .rev()
            .find(|(p, _, _)| is_ancestor_exclusion(p, pat))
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
                        suggested_fix,
                    });
                    continue;
                }
                // Only consider exclusions active *before* or unconditionally via folders,
                // unless the excluded parent directory itself was negated in between.
                if let Some((parent, Some(suggested_fix), _)) =
                    active_exclusions.iter().rev().find(|(p, _, p_idx)| {
                        is_ancestor_exclusion(p, &neg_pat)
                            && !is_parent_negated_after(
                                p,
                                *p_idx,
                                &active_negations,
                                rules.ignore_case,
                            )
                    })
                {
                    warnings.push(ExcludeLintWarning {
                        kind: ExcludeLintKind::IneffectiveNegation,
                        line_number: line_no,
                        rule: format!("!{neg_pat}"),
                        parent_rule: parent.clone(),
                        suggested_fix: suggested_fix.clone(),
                    });
                    continue;
                }
                let clean_neg = strip_trailing_slash(neg_pat.trim());
                if let Some((_, n_idx)) = active_negations
                    .iter()
                    .rev()
                    .find(|(n, _)| strip_trailing_slash(n.trim()) == clean_neg)
                {
                    let re_excluded_since = active_exclusions.iter().any(|(p, _, p_idx)| {
                        p_idx > n_idx && pattern_could_overlap(p, &neg_pat, rules.ignore_case)
                    });
                    if !re_excluded_since {
                        warnings.push(ExcludeLintWarning {
                            kind: ExcludeLintKind::DuplicateRule,
                            line_number: line_no,
                            rule: format!("!{neg_pat}"),
                            parent_rule: format!("!{clean_neg}"),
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
    if let Some(home) = home_dir {
        let home_str = home.to_string_lossy();
        pattern.replace("$HOME", &home_str)
    } else if let Some(home) = crate::mount::current_home_dir() {
        pattern.replace("$HOME", &home.to_string_lossy())
    } else {
        pattern.to_string()
    }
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

fn glob_components_match(pat_comps: &[&str], path_comps: &[&str], ignore_case: bool) -> bool {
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

fn restic_pattern_matches(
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

struct ExcludeEvalState<'a> {
    abs_comps: Vec<&'a str>,
    rel_comps: Vec<&'a str>,
    home_dir: Option<&'a Path>,
    ignore_case: bool,
    excluded: bool,
    matched_rule: Option<String>,
    matched_line: Option<usize>,
    matched_source: ExcludeMatchSource,
    ancestor_blocked_by_whole_dir: Option<(String, Option<usize>, ExcludeMatchSource)>,
}

impl<'a> ExcludeEvalState<'a> {
    fn select_comps(&self, expanded: &str) -> &[&'a str] {
        if expanded.starts_with('/') {
            &self.abs_comps
        } else {
            &self.rel_comps
        }
    }

    fn apply_folder_rules(&mut self, folders: &[String]) {
        for folder in folders {
            let norm_folder = normalize_folder_rule(folder, self.home_dir);
            if norm_folder.is_empty() {
                continue;
            }
            let expanded = expand_home_var(&folder_rule_line(&norm_folder), self.home_dir);
            let comps = self.select_comps(&expanded);
            if restic_pattern_matches(&expanded, comps, true, self.ignore_case) {
                self.excluded = true;
                self.matched_rule = Some(folder.clone());
                self.matched_line = None;
                self.matched_source = ExcludeMatchSource::Folder;
                self.ancestor_blocked_by_whole_dir =
                    Some((folder.clone(), None, ExcludeMatchSource::Folder));
            }
        }
    }

    fn apply_trash_rules(&mut self) {
        for pat in TRASH_EXCLUDE_PATTERNS {
            let expanded = expand_home_var(pat, self.home_dir);
            let comps = self.select_comps(&expanded);
            if restic_pattern_matches(&expanded, comps, true, self.ignore_case) {
                self.excluded = true;
                self.matched_rule = Some(pat.to_string());
                self.matched_line = None;
                self.matched_source = ExcludeMatchSource::Trash;
            }
        }
    }

    fn apply_expert_line(&mut self, line_no: usize, raw_line: &str) {
        let Some(parsed) = ExcludeRule::parse_line(raw_line) else {
            return;
        };
        match parsed {
            ExcludeRule::Pattern(pat) => {
                let expanded = expand_home_var(&pat, self.home_dir);
                let comps = self.select_comps(&expanded);
                let whole_dir = is_whole_dir_pattern(&expanded);
                let hits_strict_ancestor = self.abs_comps.len() > 1
                    && whole_dir
                    && comps.len() > 1
                    && restic_pattern_matches(
                        &expanded,
                        &comps[..comps.len() - 1],
                        true,
                        self.ignore_case,
                    );

                if restic_pattern_matches(&expanded, comps, whole_dir, self.ignore_case) {
                    self.excluded = true;
                    self.matched_rule = Some(pat.clone());
                    self.matched_line = Some(line_no);
                    self.matched_source = ExcludeMatchSource::Expert;
                    if hits_strict_ancestor {
                        self.ancestor_blocked_by_whole_dir =
                            Some((pat, Some(line_no), ExcludeMatchSource::Expert));
                    }
                }
            }
            ExcludeRule::Negated(neg) => {
                let expanded = expand_home_var(&neg, self.home_dir);
                let comps = self.select_comps(&expanded);
                if restic_pattern_matches(&expanded, comps, false, self.ignore_case) {
                    if let Some((ref blocker_rule, blocker_line, blocker_src)) =
                        self.ancestor_blocked_by_whole_dir
                    {
                        self.excluded = true;
                        self.matched_rule = Some(blocker_rule.clone());
                        self.matched_line = blocker_line;
                        self.matched_source = blocker_src;
                    } else {
                        self.excluded = false;
                        self.matched_rule = Some(format!("!{neg}"));
                        self.matched_line = Some(line_no);
                        self.matched_source = ExcludeMatchSource::Expert;
                    }
                }
            }
        }
    }
}

/// Evaluates whether `test_path` would be backed up or excluded under `rules`.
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

    let norm_src = normalize_lexical_path(source_root);
    let rel_str_owned = candidate_path.strip_prefix(&norm_src).ok().map_or_else(
        || candidate_str.clone(),
        |p| p.to_string_lossy().into_owned(),
    );
    let rel_comps: Vec<&str> = rel_str_owned.split('/').filter(|c| !c.is_empty()).collect();

    let mut state = ExcludeEvalState {
        abs_comps,
        rel_comps,
        home_dir,
        ignore_case: rules.ignore_case,
        excluded: false,
        matched_rule: None,
        matched_line: None,
        matched_source: ExcludeMatchSource::None,
        ancestor_blocked_by_whole_dir: None,
    };

    state.apply_folder_rules(&rules.folders);
    if rules.exclude_trash {
        state.apply_trash_rules();
    }
    for (idx, raw_line) in rules.lines.iter().enumerate() {
        state.apply_expert_line(idx + 1, raw_line);
    }

    ExcludePathTestResult {
        included: !state.excluded,
        matched_rule: state.matched_rule,
        matched_line: state.matched_line,
        matched_source: state.matched_source,
    }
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
pub use crate::exclude_import::{
    ExcludeFolderImportPlan, ImportSkipReason, ImportableExcludeFolder, KeptExpertRule,
    apply_exclude_folder_import, has_importable_exclude_folders, plan_exclude_folder_import,
};

#[cfg(test)]
mod tests;
