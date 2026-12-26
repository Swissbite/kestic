// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::model::ModelError;
use crate::model::{Destination, DestinationKind};
use std::path::{Path, PathBuf};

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
        assert!(
            matches!(bad.validate(), Err(ModelError::InvalidBackup(_))),
            "must reject: {bad:?}"
        );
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

/// Issue #784 (1a): `evaluate_exclude_path` walks top-down prefix-by-prefix and matches real
/// `restic` for `dir/*` at depth >= 2 (also preventing false warnings in
/// `find_other_repositories_in_source`), `dir\n!dir\ndir/*\n!dir/inner`, anchored negated
/// directory rules (`!/src/dir/inner`), Trash blocking child negations unless Trash itself is
/// negated, file-level excludes followed by directory negations (`*.txt\n!dir/inner`,
/// `*.txt\n!dir/inner/*`), leaf-only negation under excluded parent (`dir/*\n!dir/inner/file.txt`),
/// and unanchored patterns spanning `source_root`'s basename.
#[test]
fn issue_784_evaluate_exclude_path_top_down_and_other_repo_parity() {
    let source = Path::new("/home/alice/Documents");
    let home = Path::new("/home/alice");

    // (a) `dir/*` at depth >= 2 excludes `dir/sub/file.txt` and excludes nested repo in source.
    let dir_star = ExcludeRules::from_text("dir/*");
    let deep = evaluate_exclude_path(&dir_star, source, Some(home), "dir/sub/file.txt");
    assert!(!deep.included, "(a) dir/* must exclude dir/sub/file.txt");
    assert_eq!(deep.matched_rule.as_deref(), Some("dir/*"));
    assert_eq!(deep.matched_line, Some(1));

    let other_dest = Destination::new(
        "NestedRepo",
        DestinationKind::Local {
            path: source.join("dir/sub/repo"),
        },
    )
    .expect("dest");
    let found =
        find_other_repositories_in_source(source, None, &[other_dest], Some(&dir_star), Some(home));
    assert!(
        found.is_empty(),
        "(a) find_other_repositories_in_source must not warn for repo under dir/*: {found:?}"
    );

    // (b) `dir\n!dir\ndir/*\n!dir/inner` un-excludes `dir` properly.
    let reex = ExcludeRules::from_text("dir\n!dir\ndir/*\n!dir/inner");
    assert!(
        evaluate_exclude_path(&reex, source, Some(home), "dir/inner/file.txt").included,
        "(b) dir\\n!dir\\ndir/*\\n!dir/inner must include dir/inner/file.txt"
    );
    assert!(
        !evaluate_exclude_path(&reex, source, Some(home), "dir/other.txt").included,
        "(b) dir\\n!dir\\ndir/*\\n!dir/inner must exclude dir/other.txt"
    );

    // (c) Anchored negated directory rule (`!/home/alice/Documents/dir/inner`).
    let anch = ExcludeRules::from_text("dir/*\n!/home/alice/Documents/dir/inner");
    assert!(
        evaluate_exclude_path(&anch, source, Some(home), "dir/inner/file.txt").included,
        "(c) anchored !/home/alice/Documents/dir/inner must include child file"
    );
    assert!(
        !evaluate_exclude_path(&anch, source, Some(home), "dir/other/file.txt").included,
        "(c) anchored negation must not include sibling dir/other/file.txt"
    );

    // (d) `exclude_trash` blocks negated children beneath Trash unless Trash itself is negated.
    let trash_blocked = ExcludeRules {
        exclude_trash: true,
        lines: vec![
            "!$HOME/.local/share/Trash/files/old.doc".to_string(),
            "!vol/.Trash-1000/trashed.txt".to_string(),
        ],
        ..ExcludeRules::default()
    };
    let trash_home = evaluate_exclude_path(
        &trash_blocked,
        home,
        Some(home),
        "/home/alice/.local/share/Trash/files/old.doc",
    );
    assert!(
        !trash_home.included,
        "(d) Trash rule must block child negation under $HOME/.local/share/Trash"
    );
    assert_eq!(trash_home.matched_source, ExcludeMatchSource::Trash);

    let trash_vol = evaluate_exclude_path(
        &trash_blocked,
        home,
        Some(home),
        "vol/.Trash-1000/trashed.txt",
    );
    assert!(
        !trash_vol.included,
        "(d) Trash rule must block child negation under **/.Trash-*"
    );
    assert_eq!(trash_vol.matched_source, ExcludeMatchSource::Trash);

    let trash_unexcluded = ExcludeRules {
        exclude_trash: true,
        lines: vec![
            "!$HOME/.local/share/Trash".to_string(),
            "$HOME/.local/share/Trash/*".to_string(),
            "!$HOME/.local/share/Trash/files".to_string(),
        ],
        ..ExcludeRules::default()
    };
    assert!(
        evaluate_exclude_path(
            &trash_unexcluded,
            home,
            Some(home),
            "/home/alice/.local/share/Trash/files/keep.doc",
        )
        .included,
        "(d) un-excluding Trash itself allows descending into negated subdir"
    );

    // (e) File-level exclude followed by negated directory/prefix rule (`*.txt\n!dir/inner`, `*.txt\n!dir/inner/*`).
    let file_then_dir_neg = ExcludeRules::from_text("*.txt\n!dir/inner");
    assert!(
        evaluate_exclude_path(&file_then_dir_neg, source, Some(home), "dir/inner/file.txt")
            .included,
        "(e) *.txt\\n!dir/inner must include dir/inner/file.txt"
    );
    assert!(
        evaluate_exclude_path(
            &file_then_dir_neg,
            source,
            Some(home),
            "dir/inner/sub/deep.txt"
        )
        .included,
        "(e) *.txt\\n!dir/inner must include dir/inner/sub/deep.txt"
    );
    let file_then_dir_star_neg = ExcludeRules::from_text("*.txt\n!dir/inner/*");
    assert!(
        evaluate_exclude_path(
            &file_then_dir_star_neg,
            source,
            Some(home),
            "dir/inner/sub/deep.txt"
        )
        .included,
        "(e) *.txt\\n!dir/inner/* must include dir/inner/sub/deep.txt"
    );

    // (f) Leaf-only negation under excluded parent (`dir/*\n!dir/inner/file.txt`).
    let leaf_under_excluded = ExcludeRules::from_text("dir/*\n!dir/inner/file.txt");
    assert!(
        !evaluate_exclude_path(
            &leaf_under_excluded,
            source,
            Some(home),
            "dir/inner/file.txt"
        )
        .included,
        "(f) dir/* excludes dir/inner so !dir/inner/file.txt cannot re-include it"
    );

    // (g) Unanchored rule spanning `source_root`'s basename (`Documents/*.tmp`).
    let span_source = ExcludeRules::from_text("Documents/*.tmp");
    assert!(
        !evaluate_exclude_path(&span_source, source, Some(home), "a.tmp").included,
        "(g) Documents/*.tmp must exclude /home/alice/Documents/a.tmp"
    );
}

/// Issue #784 (1b): `expand_home_var` matches restic's `os.ExpandEnv` + `$$` literal escaping.
#[test]
fn issue_784_expand_home_var_token_aware_and_double_dollar() {
    let home = Path::new("/home/alice");
    assert_eq!(
        expand_home_var("$HOME/.cache", Some(home)),
        "/home/alice/.cache"
    );
    assert_eq!(
        expand_home_var("${HOME}/.cache", Some(home)),
        "/home/alice/.cache"
    );
    assert_eq!(
        expand_home_var("$HOME_BACKUP/lit.txt", Some(home)),
        "/lit.txt",
        "unset $HOME_BACKUP expands to empty like os.ExpandEnv, never /home/alice_BACKUP"
    );
    assert_eq!(
        expand_home_var("sub${HOME_BACKUP}/file.txt", Some(home)),
        "sub/file.txt",
        "unset braced ${{HOME_BACKUP}} expands to empty"
    );
    assert_eq!(
        expand_home_var("$$HOME/lit.txt", Some(home)),
        "$HOME/lit.txt",
        "$$ escapes literal $ before HOME"
    );
    assert_eq!(
        expand_home_var("$${HOME}/lit.txt", Some(home)),
        "${HOME}/lit.txt",
        "$$ escapes literal $ before {{HOME}}"
    );
    assert_eq!(
        expand_home_var("$$$HOME/lit.txt", Some(home)),
        "$/home/alice/lit.txt",
        "odd $$$ produces literal $ followed by expanded $HOME"
    );
    assert_eq!(
        expand_home_var("$HOME/Kosten [$]X", Some(home)),
        "/home/alice/Kosten [$]X",
        "[$] literal dollar class stays intact"
    );
    if let Ok(path_val) = std::env::var("PATH")
        && !path_val.is_empty()
    {
        assert_eq!(
            expand_home_var("$PATH/**", Some(home)),
            format!("{path_val}/**"),
            "set non-HOME env var expands via environment, never collapsing to /**"
        );
        assert_eq!(
            expand_home_var("${PATH}/**", Some(home)),
            format!("{path_val}/**"),
            "set braced non-HOME env var expands via environment"
        );
    }
}
