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
