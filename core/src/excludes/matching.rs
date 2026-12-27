// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Glob and restic exclude pattern matching.

use super::rules::has_unescaped_glob_meta;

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
