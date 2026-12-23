// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Memoized glob matching and segment-overlap helpers for restic exclude patterns.

use super::strip_trailing_slash;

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

pub(super) fn segment_could_overlap(s1: &str, s2: &str, ignore_case: bool) -> bool {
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

pub(super) fn glob_segment_matches(pat: &str, text: &str, ignore_case: bool) -> bool {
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

pub(super) fn glob_segment_rec(p: &[char], t: &[char]) -> bool {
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

pub(super) fn glob_components_match(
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

pub(super) fn restic_pattern_matches(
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
