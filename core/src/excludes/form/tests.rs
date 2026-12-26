// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::super::lint::{ExcludeLintKind, lint_exclude_rules};
use super::*;

fn rules(json: &str) -> ExcludeRules {
    serde_json::from_str(json).expect("rules json")
}

/// AC-M6-34-2 (a) and (c): loading saved rules gives the fields the QML showed
/// (`loadFromExcludesJson`, `parseSizeLimit`).
#[test]
fn ac_m6_34_2_exclude_form_loads_like_former_qml() {
    let form = ExcludeForm::from_rules(&rules(
        r#"{"folders":["$HOME/.cache"],"lines":["*.tmp","!keep"],"exclude_caches":true,
            "exclude_trash":true,"exclude_larger_than":"2G","ignore_case":true,
            "exclude_if_present":[".nobackup","CACHEDIR.TAG"]}"#,
    ));
    assert_eq!(
        form.folders,
        vec!["$HOME/.cache".to_string()],
        "(c) folders"
    );
    assert_eq!(form.lines_text, "*.tmp\n!keep", "(c) lines");
    assert!(form.exclude_caches, "(c) caches");
    assert!(form.exclude_trash, "(c) trash");
    assert!(form.ignore_case, "(c) ignore case");
    assert_eq!(form.markers_text, ".nobackup, CACHEDIR.TAG", "(c) markers");
    assert!(form.size_limit_enabled, "(c) size limit on");
    assert_eq!(
        (form.size_limit_num, form.size_limit_unit),
        (2, SizeUnit::G),
        "(c) size limit"
    );

    let table: [(&str, Option<(i64, SizeUnit)>); 10] = [
        ("500M", Some((500, SizeUnit::M))),
        (" 500 mb ", Some((500, SizeUnit::M))),
        ("1kB", Some((1, SizeUnit::K))),
        ("0t", Some((1, SizeUnit::T))),
        ("3 G", Some((3, SizeUnit::G))),
        ("500", None),
        ("500B", None),
        ("500M B", None),
        ("M", None),
        ("1.5G", None),
    ];
    for (raw, expected) in table {
        let form = ExcludeForm::from_rules(&ExcludeRules {
            exclude_larger_than: Some(raw.to_string()),
            ..ExcludeRules::default()
        });
        let shown = form
            .size_limit_enabled
            .then_some((form.size_limit_num, form.size_limit_unit));
        assert_eq!(shown, expected, "(c) size limit {raw:?}");
        if expected.is_none() {
            assert_eq!(
                (form.size_limit_num, form.size_limit_unit),
                (100, SizeUnit::M),
                "(c) {raw:?} offers 100 MB"
            );
        }
    }
}

/// AC-M6-34-2 (a) and (c): the fields give the rules the QML built (`currentExcludesObj`):
/// lines split at line ends (also `\r\n`), markers split at commas without empty ones, and the
/// size limit only when it is on.
#[test]
fn ac_m6_34_2_exclude_form_writes_like_former_qml() {
    let form = ExcludeForm {
        folders: vec!["/tmp".to_string()],
        lines_text: "*.tmp\r\n\n# note".to_string(),
        exclude_caches: false,
        exclude_trash: true,
        size_limit_enabled: true,
        size_limit_num: 0,
        size_limit_unit: SizeUnit::K,
        ignore_case: false,
        markers_text: " .nobackup ,, x ".to_string(),
        one_file_system: false,
    };
    let written = form.to_rules();
    assert_eq!(
        written.lines,
        vec!["*.tmp".to_string(), String::new(), "# note".to_string()],
        "(c) lines, blank ones kept"
    );
    assert_eq!(
        written.exclude_if_present,
        vec![".nobackup".to_string(), "x".to_string()],
        "(c) markers"
    );
    assert_eq!(
        written.exclude_larger_than.as_deref(),
        Some("1K"),
        "(c) 0 counts as 1"
    );
    assert_eq!(written.folders, vec!["/tmp".to_string()], "(c) folders");
    assert!(written.exclude_trash, "(c) trash");

    let last_cr = ExcludeForm {
        lines_text: "a\r".to_string(),
        ..form
    };
    assert_eq!(
        last_cr.to_rules().lines,
        vec!["a\r".to_string()],
        "(c) a carriage return without a line end stays"
    );

    let empty = ExcludeForm::from_rules(&ExcludeRules::default());
    assert_eq!(empty.to_rules().lines, Vec::<String>::new(), "(c) no lines");
    assert_eq!(
        empty.to_rules().exclude_larger_than,
        None,
        "(c) no size limit"
    );
}

/// AC-M6-34-2 (a) and (c): unchanged rules are not dirty, a blank saved size limit equals none,
/// and the expert rule count skips blank lines and comments.
#[test]
fn ac_m6_34_2_exclude_form_state_detects_changes() {
    let saved = rules(r##"{"lines":["*.tmp","","# c","dir"],"exclude_larger_than":""}"##);
    let form = ExcludeForm::from_rules(&saved);
    let state = form.state(&saved);
    assert!(!state.dirty, "(c) blank size limit = none");
    assert_eq!(state.expert_rule_count, 2, "(c) expert rules");

    let mut changed = form;
    changed.markers_text = ".nobackup".to_string();
    assert!(changed.state(&saved).dirty, "(c) a marker more");
}

/// AC-M6-34-2 (a): the lint's suggestion replaces the first line that is the parent rule.
#[test]
fn ac_m6_34_2_exclude_form_applies_lint_fix() {
    assert_eq!(
        apply_lint_fix("dir\n !dir/inner\n dir ", "dir", "dir/*"),
        "dir/*\n !dir/inner\n dir ",
        "(a) first match only"
    );
    assert_eq!(
        apply_lint_fix("a\r\n dir \r\nb", "dir", "dir/*"),
        "a\ndir/*\nb",
        "(a) trimmed match, lines joined with \\n"
    );
    assert_eq!(apply_lint_fix("a", "dir", "dir/*"), "a", "(a) no match");
}

/// AC-M6-47-3 (a): «Test path» names the options it does not check, when they are set.
#[test]
fn ac_m6_47_3_path_test_names_unchecked_options() {
    assert_eq!(
        options_not_checked_by_path_test(&ExcludeRules::default()),
        Vec::<UncheckedOption>::new(),
        "(a) none set, none named"
    );
    let all = ExcludeRules {
        exclude_if_present: vec![".nobackup".to_string()],
        exclude_caches: true,
        exclude_larger_than: Some("2G".to_string()),
        one_file_system: true,
        ..ExcludeRules::default()
    };
    assert_eq!(
        options_not_checked_by_path_test(&all),
        vec![
            UncheckedOption::MarkerFiles,
            UncheckedOption::ExcludeCaches,
            UncheckedOption::SizeLimit,
            UncheckedOption::OtherFileSystems
        ],
        "(a) marker files, caches, size rule and other file systems"
    );
    let only_caches = ExcludeRules {
        exclude_caches: true,
        ..ExcludeRules::default()
    };
    assert_eq!(
        options_not_checked_by_path_test(&only_caches),
        vec![UncheckedOption::ExcludeCaches],
        "(a) only the set ones"
    );
    let form = ExcludeForm::from_rules(&all);
    assert_eq!(
        form.state(&ExcludeRules::default())
            .unchecked_by_path_test
            .len(),
        4,
        "(a) the editor state carries them"
    );
}

#[test]
fn issue_692_exclude_form_elide_line_numbers_and_remove_folder() {
    use super::{elide_action_param, line_numbers_text, remove_folder_at};

    assert_eq!(elide_action_param(""), "");
    assert_eq!(elide_action_param("a&b"), "a&&b");
    let long = "/home/user/very-long-folder-name/sub/item";
    assert_eq!(elide_action_param(long), "/home/user/v…name/sub/item");
    assert_eq!(
        elide_action_param(&long.replace('/', "&")),
        "&&home&&user&&v…name&&sub&&item"
    );

    assert_eq!(line_numbers_text(0), "1");
    assert_eq!(line_numbers_text(3), "1\n2\n3");

    assert_eq!(remove_folder_at(r#"["/a","/b","/c"]"#, 1), r#"["/a","/c"]"#);
    assert_eq!(remove_folder_at(r#"["/a","/b"]"#, 5), r#"["/a","/b"]"#);
}

/// AC-M8-709-3: Quick-fix handles all warning kinds and leaves stale lines untouched.
#[test]
fn ac_m8_709_3_apply_lint_fix_warning_handles_all_kinds() {
    let neg_warn = ExcludeLintWarning {
        kind: ExcludeLintKind::IneffectiveNegation,
        line_number: 2,
        rule: "!dir/inner".to_string(),
        parent_rule: "dir".to_string(),
        parent_line_number: Some(1),
        suggested_fix: "dir/*".to_string(),
    };
    assert_eq!(
        apply_lint_fix_warning("dir\n!dir/inner", &neg_warn),
        "dir/*\n!dir/inner"
    );

    let env_warn = ExcludeLintWarning {
        kind: ExcludeLintKind::MissingEnvPrefix,
        line_number: 2,
        rule: "HOME/.cache".to_string(),
        parent_rule: "HOME".to_string(),
        parent_line_number: None,
        suggested_fix: "$HOME/.cache".to_string(),
    };
    assert_eq!(
        apply_lint_fix_warning("*.tmp\nHOME/.cache", &env_warn),
        "*.tmp\n$HOME/.cache"
    );

    let dup_warn = ExcludeLintWarning {
        kind: ExcludeLintKind::DuplicateRule,
        line_number: 3,
        rule: "*.tmp".to_string(),
        parent_rule: "*.tmp".to_string(),
        parent_line_number: None,
        suggested_fix: String::new(),
    };
    assert_eq!(
        apply_lint_fix_warning("*.tmp\n.git\n*.tmp", &dup_warn),
        "*.tmp\n.git"
    );

    // Stale line number must not delete an unrelated or original line.
    assert_eq!(apply_lint_fix_warning("*.tmp", &dup_warn), "*.tmp");
    assert_eq!(
        apply_lint_fix_warning("HOME/.cache", &env_warn),
        "HOME/.cache"
    );
    assert_eq!(
        apply_lint_fix_warning("dir", &neg_warn),
        "dir",
        "stale IneffectiveNegation line number must leave parent untouched"
    );
    assert_eq!(
        apply_lint_fix_warning("dir\n!other/inner", &neg_warn),
        "dir\n!other/inner",
        "changed negation line must leave parent untouched"
    );
}

/// Issue #784 (1c): `lint_exclude_rules` emits `IneffectiveNegation` with empty `suggested_fix`
/// and `parent_line_number: None` for negations shadowed by `exclude_trash` (both
/// `$HOME/.local/share/Trash`, `${HOME}/.local/share/Trash`, and per-volume `**/.Trash-*`),
/// while un-excluding the Trash directory itself suppresses the warning.
#[test]
fn issue_784_lint_emits_ineffective_negation_for_trash_without_fix() {
    for (neg_line, expected_parent) in [
        (
            "!$HOME/.local/share/Trash/files/keep.txt",
            "$HOME/.local/share/Trash",
        ),
        (
            "!${HOME}/.local/share/Trash/files/doc.txt",
            "$HOME/.local/share/Trash",
        ),
        ("!/media/usb/.Trash-1000/files/photo.jpg", "**/.Trash-*"),
        ("!vol/.Trash-1000/files/photo.jpg", "**/.Trash-*"),
        ("!**/.Trash-1000/files/photo.jpg", "**/.Trash-*"),
    ] {
        let rules = ExcludeRules {
            exclude_trash: true,
            lines: vec![neg_line.to_string()],
            ..ExcludeRules::default()
        };
        let warnings = lint_exclude_rules(&rules);
        assert_eq!(
            warnings,
            vec![ExcludeLintWarning {
                kind: ExcludeLintKind::IneffectiveNegation,
                line_number: 1,
                rule: neg_line.to_string(),
                parent_rule: expected_parent.to_string(),
                parent_line_number: None,
                suggested_fix: String::new(),
            }],
            "expected Trash-shadowed IneffectiveNegation without fix for {neg_line:?}"
        );
        // Quick-fix must be a no-op when `suggested_fix` is empty / `parent_line_number` is None.
        assert_eq!(apply_lint_fix_warning(neg_line, &warnings[0]), neg_line);
    }

    // Un-excluding the Trash directory itself allows child negations under `/*`.
    let unexcluded = ExcludeRules {
        exclude_trash: true,
        lines: vec![
            "!/media/usb/.Trash-1000".to_string(),
            "/media/usb/.Trash-1000/*".to_string(),
            "!/media/usb/.Trash-1000/keep.jpg".to_string(),
        ],
        ..ExcludeRules::default()
    };
    assert!(
        lint_exclude_rules(&unexcluded).is_empty(),
        "un-excluding specific Trash dir must suppress IneffectiveNegation: {:?}",
        lint_exclude_rules(&unexcluded)
    );
}

/// Issue #784 (2a): `ExcludeLintWarning` carries the active blocking `parent_line_number` so
/// quick-fix rewrites the active blocking line (not line 1) for both literal and wildcard
/// re-exclusions, and ignores stale or non-expert (`None`) parent lines.
#[test]
fn issue_784_apply_lint_fix_rewrites_active_blocking_parent_line() {
    let text_literal = "dir\n!dir\ndir\n!dir/inner";
    let warnings = lint_exclude_rules(&ExcludeRules::from_text(text_literal));
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert_eq!(warnings[0].line_number, 4);
    assert_eq!(warnings[0].parent_rule, "dir");
    assert_eq!(warnings[0].parent_line_number, Some(3));
    assert_eq!(warnings[0].suggested_fix, "dir/*");
    assert_eq!(
        apply_lint_fix_warning(text_literal, &warnings[0]),
        "dir\n!dir\ndir/*\n!dir/inner",
        "must rewrite line 3, not line 1"
    );

    // Wildcard re-exclusion (`d*` on line 3) via `active_parent_exclusion_for_negation`.
    let text_wildcard = "dir\n!dir\nd*\n!dir/inner";
    let w_wild = lint_exclude_rules(&ExcludeRules::from_text(text_wildcard));
    assert_eq!(w_wild.len(), 1);
    assert_eq!(w_wild[0].parent_rule, "d*");
    assert_eq!(w_wild[0].parent_line_number, Some(3));
    assert_eq!(w_wild[0].suggested_fix, "d*/*");
    assert_eq!(
        apply_lint_fix_warning(text_wildcard, &w_wild[0]),
        "dir\n!dir\nd*/*\n!dir/inner",
        "must rewrite wildcard re-exclusion on line 3"
    );

    // Folder rule negated on line 1, re-excluded by wildcard on line 2.
    let folder_reex = ExcludeRules {
        folders: vec!["$HOME/dir".to_string()],
        lines: vec![
            "!$HOME/dir".to_string(),
            "$HOME/d*".to_string(),
            "!$HOME/dir/inner".to_string(),
        ],
        ..ExcludeRules::default()
    };
    let w_folder_reex = lint_exclude_rules(&folder_reex);
    assert_eq!(w_folder_reex.len(), 1);
    assert_eq!(w_folder_reex[0].parent_rule, "$HOME/d*");
    assert_eq!(w_folder_reex[0].parent_line_number, Some(2));
    assert_eq!(
        apply_lint_fix_warning(&folder_reex.lines.join("\n"), &w_folder_reex[0]),
        "!$HOME/dir\n$HOME/d*/*\n!$HOME/dir/inner"
    );

    // Folder/Trash blocker (`parent_line_number: None`) must not touch a later line in `lines_text`.
    let folder_blocker_text = "!$HOME/dir/keep\n!$HOME/dir\n$HOME/dir";
    let folder_blocker = ExcludeRules {
        folders: vec!["$HOME/dir".to_string()],
        lines: folder_blocker_text.lines().map(str::to_string).collect(),
        ..ExcludeRules::default()
    };
    let w_fb = lint_exclude_rules(&folder_blocker);
    assert_eq!(w_fb.len(), 1);
    assert_eq!(w_fb[0].parent_line_number, None);
    assert_eq!(
        apply_lint_fix_warning(folder_blocker_text, &w_fb[0]),
        folder_blocker_text,
        "parent_line_number: None must leave lines_text untouched"
    );
}

/// Issue #784 (2b): `lint_exclude_rules` respects `ignore_case` for both `IneffectiveNegation`
/// and `DuplicateRule` checks.
#[test]
fn issue_784_lint_respects_ignore_case_for_negation_and_duplicates() {
    let mut neg_case = ExcludeRules::from_text("dir\n!DIR/inner");
    assert!(
        lint_exclude_rules(&neg_case).is_empty(),
        "case-sensitive: dir does not block !DIR/inner"
    );
    neg_case.ignore_case = true;
    let w_neg = lint_exclude_rules(&neg_case);
    assert_eq!(w_neg.len(), 1);
    assert_eq!(w_neg[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert_eq!(w_neg[0].parent_line_number, Some(1));

    let mut dup_case = ExcludeRules::from_text("*.tmp\n*.TMP");
    assert!(
        lint_exclude_rules(&dup_case).is_empty(),
        "case-sensitive: *.tmp and *.TMP are distinct"
    );
    dup_case.ignore_case = true;
    let w_dup = lint_exclude_rules(&dup_case);
    assert_eq!(w_dup.len(), 1);
    assert_eq!(w_dup[0].kind, ExcludeLintKind::DuplicateRule);

    let mut trash_case = ExcludeRules {
        exclude_trash: true,
        lines: vec!["!$HOME/.local/share/trash/files/x".to_string()],
        ignore_case: false,
        ..ExcludeRules::default()
    };
    assert!(lint_exclude_rules(&trash_case).is_empty());
    trash_case.ignore_case = true;
    let w_trash = lint_exclude_rules(&trash_case);
    assert_eq!(w_trash.len(), 1);
    assert_eq!(w_trash[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert!(w_trash[0].suggested_fix.is_empty());

    // `${HOME}` duplicates of `$HOME` Trash/folder rules and disjoint `!${HOME}/...` overrides.
    let brace_trash_dup = ExcludeRules {
        exclude_trash: true,
        lines: vec!["${HOME}/.local/share/Trash".to_string()],
        ..ExcludeRules::default()
    };
    let w_btd = lint_exclude_rules(&brace_trash_dup);
    assert_eq!(w_btd.len(), 1);
    assert_eq!(w_btd[0].kind, ExcludeLintKind::DuplicateRule);

    let brace_disjoint =
        ExcludeRules::from_text("$HOME/alpha/*\n!${HOME}/beta/keep\n$HOME/alpha/*");
    let w_bd = lint_exclude_rules(&brace_disjoint);
    assert_eq!(w_bd.len(), 1);
    assert_eq!(w_bd[0].kind, ExcludeLintKind::DuplicateRule);
    assert_eq!(w_bd[0].line_number, 3);

    // Single-component wildcard whole-dir ancestor (`d*\n!dir/inner`) and unanchored
    // multi-component whole-dir ancestor/duplicate (`a/b\nproj/a/b`, `a/b\n!proj/a/b/keep.txt`).
    let wild_neg = lint_exclude_rules(&ExcludeRules::from_text("d*\n!dir/inner"));
    assert_eq!(wild_neg.len(), 1);
    assert_eq!(wild_neg[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert_eq!(wild_neg[0].parent_rule, "d*");
    assert_eq!(wild_neg[0].parent_line_number, Some(1));
    assert_eq!(wild_neg[0].suggested_fix, "d*/*");

    let multi_dup = lint_exclude_rules(&ExcludeRules::from_text("a/b\nproj/a/b"));
    assert_eq!(multi_dup.len(), 1);
    assert_eq!(multi_dup[0].kind, ExcludeLintKind::DuplicateRule);
    assert_eq!(multi_dup[0].line_number, 2);

    let multi_neg = lint_exclude_rules(&ExcludeRules::from_text("a/b\n!proj/a/b/keep.txt"));
    assert_eq!(multi_neg.len(), 1);
    assert_eq!(multi_neg[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert_eq!(multi_neg[0].parent_rule, "a/b");
    assert_eq!(multi_neg[0].parent_line_number, Some(1));
    assert_eq!(multi_neg[0].suggested_fix, "a/b/*");

    // Non-redundant broader glob/env pairs must NOT emit false DuplicateRule warnings.
    for pair in [
        "?.tmp\n*.tmp",
        "log_?\nlog_*",
        "dir\\*\ndir*",
        "a/*/c\na/**/c",
        "*HOME*/cache\n$HOME/cache",
        "[!a-z]*\n$HOME",
        "???\na\\*",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(pair)).is_empty(),
            "must not emit false DuplicateRule for {pair:?}: {:?}",
            lint_exclude_rules(&ExcludeRules::from_text(pair))
        );
    }

    // Effective negations / non-covered rules using wildcards or `$HOME` must NOT emit false warnings.
    for rules in [
        "*.txt\nd?\n!d*/keep.txt",
        "*.txt\n??\n!**/keep.txt",
        "??\n**/cache",
        "*.txt\ndir\\*\n!dir*/keep.txt",
        "*.bak\n$HOME/[!.]*\n!$HOME/*/keep.bak",
        "*.txt\n[!a-z]*\n!$HOME/keep.txt",
        "a/*/b\n!a/**/b/keep.txt",
        "/a/*/b\n!/a/**/b/keep.txt",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(rules)).is_empty(),
            "must not warn on effective negation or non-covered rule {rules:?}: {:?}",
            lint_exclude_rules(&ExcludeRules::from_text(rules))
        );
    }
}

#[test]
fn issue_784_lint_handles_trailing_globstar_env_escaping_and_wildcard_targets() {
    // Trailing `**` matches 0 components in restic (`!dir/**` un-excludes `dir` itself), so a
    // following child exclusion stays live and neither line should warn.
    for rules in [
        "dir\n!dir/**\ndir/secret",
        "$HOME/dir\n!$HOME/dir/**\n$HOME/dir/secret",
        "/src/dir\n!/src/dir/**\n/src/dir/secret",
        "dir\n!**/dir/**",
        "dir\n!dir/**\n!dir/inner",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(rules)).is_empty(),
            "trailing `**` negation must not emit false warnings for {rules:?}: {:?}",
            lint_exclude_rules(&ExcludeRules::from_text(rules))
        );
    }

    // `!dir/inner/**` still requires descending through excluded `dir`, so it IS ineffective.
    let nested_globstar = lint_exclude_rules(&ExcludeRules::from_text("dir\n!dir/inner/**"));
    assert_eq!(nested_globstar.len(), 1);
    assert_eq!(
        nested_globstar[0].kind,
        ExcludeLintKind::IneffectiveNegation
    );
    assert_eq!(nested_globstar[0].parent_line_number, Some(1));

    // Restic runs `os.ExpandEnv` + `$$` before glob parsing: `\` and `[...]` do not suppress
    // `$VAR` expansion, while `$$` collapses to a single literal `$`.
    for live_rules in [
        "*FOO\na\\$FOO",
        "/src/alpha/beta\n!/src/\\$MULTI\n/src/alpha/beta",
        "/x/beta\n!/[$FOO]/beta\n/x/beta",
        "*.txt\n????\n!a$$b/keep.txt",
        "????\na$$b",
        "a$$b\n!a[$]b\na$$b",
        "$$$HOME\n$$$$HOME",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(live_rules)).is_empty(),
            "env/`$$` rule must not emit false warnings for {live_rules:?}: {:?}",
            lint_exclude_rules(&ExcludeRules::from_text(live_rules))
        );
    }

    let dollar_3 = lint_exclude_rules(&ExcludeRules::from_text("*.txt\n???\n!a$$b/keep.txt"));
    assert_eq!(dollar_3.len(), 1);
    assert_eq!(dollar_3[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert_eq!(dollar_3[0].parent_rule, "???");

    let dollar_folder = lint_exclude_rules(&ExcludeRules {
        folders: vec!["/data/Kosten $X".to_string()],
        lines: vec!["!/data/Kosten $$X/keep.txt".to_string()],
        ..ExcludeRules::default()
    });
    assert_eq!(dollar_folder.len(), 1);
    assert_eq!(dollar_folder[0].kind, ExcludeLintKind::IneffectiveNegation);

    // Wildcard/escaped targets in `pattern_matches_dir_target`: `?` must not match literal `*`
    // or raw backslash escapes.
    assert!(
        lint_exclude_rules(&ExcludeRules::from_text(
            "*.txt\nd*\n!d*\nd?\n!dir/keep.txt"
        ))
        .is_empty()
    );

    let narrow_neg = lint_exclude_rules(&ExcludeRules::from_text("d*\n!d?\n!dir/inner"));
    assert_eq!(narrow_neg.len(), 1);
    assert_eq!(narrow_neg[0].kind, ExcludeLintKind::IneffectiveNegation);
    assert_eq!(narrow_neg[0].parent_rule, "d*");

    let narrow_trash_neg = lint_exclude_rules(&ExcludeRules {
        exclude_trash: true,
        lines: vec![
            "!**/.Trash-?".to_string(),
            "!/media/usb/.Trash-1000/files/photo.jpg".to_string(),
        ],
        ..ExcludeRules::default()
    });
    assert_eq!(narrow_trash_neg.len(), 1);
    assert_eq!(
        narrow_trash_neg[0].kind,
        ExcludeLintKind::IneffectiveNegation
    );
    assert_eq!(narrow_trash_neg[0].parent_rule, "**/.Trash-*");

    let escaped_folder_unexcluded = lint_exclude_rules(&ExcludeRules {
        folders: vec!["/data/Fotos [2020]".to_string()],
        lines: vec![
            "!/data/Fotos ?2020?".to_string(),
            "/data/Fotos \\[2020\\]/*".to_string(),
            "!/data/Fotos \\[2020\\]/keep.jpg".to_string(),
        ],
        ..ExcludeRules::default()
    });
    assert!(
        escaped_folder_unexcluded.is_empty(),
        "wildcard negation matching unescaped folder name must clear blocker: {escaped_folder_unexcluded:?}"
    );
}
