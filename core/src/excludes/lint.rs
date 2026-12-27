// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exclude rule linting for redundant, shadowed, or missing-prefix patterns.

use super::matching::{
    is_ancestor_exclusion, is_whole_dir_pattern, matched_ancestor_prefix_for_exclusion,
    normalize_home_brace_prefix, pattern_component_covers, pattern_components,
    pattern_components_cover, segment_could_overlap, segment_has_env_var, strip_trailing_slash,
};
use super::rules::{ExcludeRule, ExcludeRules, TRASH_EXCLUDE_PATTERNS, folder_rule_line};
use serde::{Deserialize, Serialize};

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

fn unanchored_overlaps_components(u: &[&str], p: &[&str], ignore_case: bool) -> bool {
    if u.is_empty() || p.is_empty() {
        return false;
    }
    if u.contains(&"**")
        || p.contains(&"**")
        || u.iter().any(|c| segment_has_env_var(c))
        || p.iter().any(|c| segment_has_env_var(c))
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
    let a_env_prefix = segment_has_env_var(a_comps[0]);
    let b_env_prefix = segment_has_env_var(b_comps[0]);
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
                .position(|(i, &c)| c == "**" || (i > 0 && segment_has_env_var(c)))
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
    let pat_comps = pattern_components(&pat_norm);
    let dir_comps = pattern_components(&dir_norm);
    if pat_comps.is_empty() || dir_comps.is_empty() {
        return false;
    }
    let dir_is_home = dir_norm == "$HOME" || dir_norm.starts_with("$HOME/");
    let pat_is_home = pat_norm == "$HOME" || pat_norm.starts_with("$HOME/");
    let dir_anchored = dir_norm.starts_with('/') || dir_is_home;
    let pat_anchored = pat_norm.starts_with('/') || pat_is_home;
    if pat_anchored && !dir_anchored {
        return false;
    }
    if dir_is_home && pat_norm.starts_with('/') {
        if pat_comps[0] == "**" {
            return pattern_components_cover(&pat_comps, &dir_comps, ignore_case);
        }
        let tail = &dir_comps[1..];
        if tail.is_empty() || pat_comps.len() < dir_comps.len() {
            return false;
        }
        return pattern_components_cover(
            &pat_comps[pat_comps.len() - tail.len()..],
            tail,
            ignore_case,
        );
    }
    if dir_norm.starts_with('/') && pat_is_home {
        let tail = &pat_comps[1..];
        if tail.is_empty() || dir_comps.len() < pat_comps.len() {
            return false;
        }
        return pattern_components_cover(
            tail,
            &dir_comps[dir_comps.len() - tail.len()..],
            ignore_case,
        );
    }
    if pat_anchored || pat_comps[0] == "**" {
        return pattern_components_cover(&pat_comps, &dir_comps, ignore_case);
    }
    if pat_comps.len() == 1 {
        return dir_comps
            .last()
            .is_some_and(|seg| pattern_component_covers(pat_comps[0], seg, ignore_case));
    }
    for start in 0..dir_comps.len() {
        if pattern_components_cover(&pat_comps, &dir_comps[start..], ignore_case) {
            return true;
        }
    }
    false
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
