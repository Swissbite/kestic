// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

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
}
