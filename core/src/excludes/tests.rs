// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn folder_rule_line_escapes_leading_bang_and_hash() {
    assert_eq!(folder_rule_line("!secret"), "\\!secret");
    assert_eq!(folder_rule_line("#notes"), "\\#notes");
    assert_eq!(folder_rule_line("$HOME/!secret"), "$HOME/!secret");
}

#[test]
fn validate_rejects_control_chars_and_leading_bang_or_hash_in_rules() {
    for bad in [
        ExcludeRules {
            folders: vec!["!secret".to_string()],
            ..ExcludeRules::default()
        },
        ExcludeRules {
            folders: vec!["#notes".to_string()],
            ..ExcludeRules::default()
        },
        ExcludeRules {
            folders: vec!["/tmp/a\0b".to_string()],
            ..ExcludeRules::default()
        },
        ExcludeRules {
            lines: vec!["*.tmp\n*.log".to_string()],
            ..ExcludeRules::default()
        },
        ExcludeRules {
            lines: vec!["*.tmp\r*.log".to_string()],
            ..ExcludeRules::default()
        },
        ExcludeRules {
            lines: vec!["*.tmp\0".to_string()],
            ..ExcludeRules::default()
        },
    ] {
        assert!(bad.validate().is_err(), "must reject: {bad:?}");
    }
}

/// Issue #610 (1): `merge_exclude_folders` prunes already-saved strict child rules when a
/// parent folder is confirmed in a later session, including `$HOME` vs `/home/...` equivalence,
/// while keeping sibling prefixes intact.
#[test]
fn issue_610_merge_exclude_folders_prunes_strict_children() {
    let home = PathBuf::from("/home/testuser");
    let existing = vec![
        "$HOME/Projects/Advent-of-code/gradle/wrapper".to_string(),
        "/home/testuser/Projects/Advent-of-code/build".to_string(),
        "$HOME/Projects/Advent-of-code-2/cache".to_string(),
        "/var/log".to_string(),
    ];
    let candidates = vec!["/home/testuser/Projects/Advent-of-code".to_string()];

    let merged = merge_exclude_folders(&existing, &candidates, Some(&home));
    assert_eq!(
        merged,
        vec![
            "$HOME/Projects/Advent-of-code-2/cache",
            "/var/log",
            "$HOME/Projects/Advent-of-code",
        ]
    );
}

/// Issue #610 (1, 2): `$HOME//...` double slashes normalize under `$HOME`, `~/` stays literal,
/// and parent+child candidates are pruned regardless of order.
#[test]
fn issue_610_double_slash_tilde_and_parent_before_child() {
    let home = PathBuf::from("/home/testuser");

    // Double slash after $HOME/ must not drop home_dir.
    assert!(has_excluded_descendant(
        "$HOME/Projects/alpha",
        &["$HOME//Projects/alpha/sub_a".to_string()],
        &[],
        Some(&home),
    ));
    assert_eq!(
        merge_exclude_folders(
            &["$HOME//Projects/alpha/sub_a".to_string()],
            &["$HOME/Projects/alpha".to_string()],
            Some(&home),
        ),
        vec!["$HOME/Projects/alpha"]
    );

    // Literal `~/` is not `$HOME/` in restic exclude rules.
    assert!(!has_excluded_descendant(
        "$HOME/Projects/alpha",
        &["~/Projects/alpha/sub_a".to_string()],
        &[],
        Some(&home),
    ));
    assert_eq!(
        merge_exclude_folders(
            &["~/Projects/alpha/sub_a".to_string()],
            &["$HOME/Projects/alpha".to_string()],
            Some(&home),
        ),
        vec!["~/Projects/alpha/sub_a", "$HOME/Projects/alpha"]
    );

    // Parent before child in candidates or already in existing skips redundant child.
    assert_eq!(
        merge_exclude_folders(
            &["$HOME/Projects/alpha".to_string()],
            &["$HOME/Projects/alpha/sub_a".to_string()],
            Some(&home),
        ),
        vec!["$HOME/Projects/alpha"]
    );
    assert_eq!(
        merge_exclude_folders(
            &[],
            &[
                "$HOME/Projects/alpha".to_string(),
                "$HOME/Projects/alpha/sub_a".to_string(),
            ],
            Some(&home),
        ),
        vec!["$HOME/Projects/alpha"]
    );
}

/// Issue #772 (1.8): `glob_segment_rec` and `glob_components_match` collapse consecutive `*`/`**`
/// and memoize failed states so pathological non-matching patterns finish in `< 50 ms`, while
/// preserving escaped literal `\*` followed by wildcard `*`.
#[test]
fn issue_772_glob_memoization_prevents_backtracking_blowup() {
    use std::time::{Duration, Instant};

    let source = Path::new("/src");
    let non_matching_seg = format!("/src/{}", "a".repeat(40));
    let rules_stars = ExcludeRules::from_text("********************x");
    let start_stars = Instant::now();
    let res_stars = evaluate_exclude_path(&rules_stars, source, None, &non_matching_seg);
    let elapsed_stars = start_stars.elapsed();
    assert!(
        res_stars.included,
        "(a) non-matching 20-star pattern must not exclude path"
    );
    assert!(
        elapsed_stars < Duration::from_millis(50),
        "(a) 20-star pattern must finish in < 50 ms, took {elapsed_stars:?}"
    );

    // 40-char path with alternating segments plus deeper multi-`**` and consecutive `**` patterns.
    let path_40 = format!("/src{}", "/a".repeat(20));
    let rules_dstar_40 = ExcludeRules::from_text("**/a/**/a/**/a/**/b");
    let start_dstar_40 = Instant::now();
    let res_dstar_40 = evaluate_exclude_path(&rules_dstar_40, source, None, &path_40);
    let elapsed_dstar_40 = start_dstar_40.elapsed();
    assert!(
        res_dstar_40.included,
        "(b) **/a/**/a/**/a/**/b must not exclude non-matching 40-char path"
    );
    assert!(
        elapsed_dstar_40 < Duration::from_millis(50),
        "(b) **/a/**/a/**/a/**/b must finish in < 50 ms, took {elapsed_dstar_40:?}"
    );

    let deep_path = format!("/src{}", "/a".repeat(25));
    let rules_deep_dstar = ExcludeRules::from_text("/src/a/**/a/**/a/**/a/**/a/**/a/**/a/**/b");
    let start_deep = Instant::now();
    let res_deep = evaluate_exclude_path(&rules_deep_dstar, source, None, &deep_path);
    let elapsed_deep = start_deep.elapsed();
    assert!(res_deep.included, "(b2) deep multi-** must not match");
    assert!(
        elapsed_deep < Duration::from_millis(50),
        "(b2) deep multi-** must finish in < 50 ms, took {elapsed_deep:?}"
    );

    let rules_consec_dstar = ExcludeRules::from_text("/src/**/**/**/**/**/**/**/b");
    let start_consec = Instant::now();
    let res_consec = evaluate_exclude_path(&rules_consec_dstar, source, None, &deep_path);
    let elapsed_consec = start_consec.elapsed();
    assert!(res_consec.included, "(b3) consecutive ** must not match");
    assert!(
        elapsed_consec < Duration::from_millis(50),
        "(b3) consecutive ** must finish in < 50 ms, took {elapsed_consec:?}"
    );

    // (c) Backslash-escaped literal `*` followed by wildcard `*` must not be pre-collapsed.
    let rules_escaped = ExcludeRules::from_text(r"a\**b");
    assert!(
        !evaluate_exclude_path(&rules_escaped, source, None, "/src/a*xyzb").included,
        "(c) a\\**b must match literal '*' followed by wildcard"
    );
    assert!(
        evaluate_exclude_path(&rules_escaped, source, None, "/src/axyzb").included,
        "(c) a\\**b must reject string without literal '*'"
    );
}
