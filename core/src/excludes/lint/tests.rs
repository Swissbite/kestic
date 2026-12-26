// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::config::{AppConfig, CURRENT_CONFIG_VERSION, load_optional_config, save_config};
use crate::model::{Backup, Destination, DestinationKind, Source};
use tempfile::TempDir;

#[test]
fn ac_m2_03_1_lint_warns_on_negation_under_whole_dir() {
    let rules = ExcludeRules::from_text("dir\n!dir/inner");
    let warnings = lint_exclude_rules(&rules);
    assert_eq!(
        warnings,
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::IneffectiveNegation,
            line_number: 2,
            rule: "!dir/inner".to_string(),
            parent_rule: "dir".to_string(),
            parent_line_number: Some(1),
            suggested_fix: "dir/*".to_string(),
        }]
    );

    // Also works when whole directory comes from simple folder rules.
    let folder_rules = ExcludeRules {
        folders: vec!["/data/cache".to_string()],
        lines: vec!["!/data/cache/keep".to_string()],
        ..ExcludeRules::default()
    };
    let folder_warnings = lint_exclude_rules(&folder_rules);
    assert_eq!(folder_warnings.len(), 1);
    assert_eq!(folder_warnings[0].line_number, 1);
    assert_eq!(folder_warnings[0].rule, "!/data/cache/keep");
    assert_eq!(folder_warnings[0].parent_rule, "/data/cache");
    assert_eq!(folder_warnings[0].suggested_fix, "/data/cache/*");
}

#[test]
fn ac_m2_03_2_negative_wildcard_dir_star_with_negation_has_zero_warnings() {
    let rules = ExcludeRules::from_text("dir/*\n!dir/inner");
    assert!(lint_exclude_rules(&rules).is_empty());

    let double_star = ExcludeRules::from_text("dir/**\n!dir/inner");
    assert!(lint_exclude_rules(&double_star).is_empty());
}

#[test]
fn ac_m2_03_3_lint_warning_does_not_block_validation_or_saving() {
    let dir = TempDir::new().expect("tempdir");
    let config_file = dir.path().join("config.toml");

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup =
        Backup::new("Warn Save", Source::folder("/tmp/src"), dest.id.clone()).expect("backup");
    backup.excludes = ExcludeRules::from_text("dir\n!dir/inner");

    // Precondition: lint warning is present.
    let warnings = lint_exclude_rules(&backup.excludes);
    assert_eq!(warnings.len(), 1);

    // Must still validate and persist cleanly.
    backup.validate().expect("backup validate succeeds");
    let cfg = AppConfig {
        config_version: CURRENT_CONFIG_VERSION,
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    cfg.validate().expect("config validate succeeds");
    save_config(&config_file, &cfg).expect("save_config succeeds with lint warning");
    let loaded = load_optional_config(&config_file)
        .expect("load_optional_config")
        .expect("config exists");
    assert_eq!(loaded, cfg);
}

/// Issue #379: the negation lint reads a folder rule the way restic does: (a) a negation written
/// with the masked name is found under the folder, and (b) the suggested fix is masked as well.
#[test]
fn issue_379_lint_reads_folder_rules_literally() {
    let rules = ExcludeRules {
        folders: vec!["/data/Fotos [2020]".to_string()],
        lines: vec!["!/data/Fotos \\[2020\\]/keep".to_string()],
        ..ExcludeRules::default()
    };
    let warnings = lint_exclude_rules(&rules);
    assert_eq!(warnings.len(), 1, "(a) the negation is found");
    assert_eq!(
        warnings[0].suggested_fix, "/data/Fotos \\[2020\\]/*",
        "(b) masked fix"
    );
}

/// AC-M8-709-1: Missing `$` prefix on `HOME/...` or `!HOME/...` warns with `$HOME/...` fix,
/// while bare `HOME`, `USER/...`, unset `XDG_*`, `${HOME}/...`, `/HOME/...`, and `BUILD/out` do not warn.
#[test]
fn ac_m8_709_1_lint_warns_on_missing_dollar_env_prefix() {
    let rules = ExcludeRules::from_text(
        "HOME/.cache\n!HOME/.var/app\nUSER/docs\nXDG_CACHE_HOME/mesa\n${HOME}/.config\n$HOME/.local\n/HOME/foo\nBUILD/out",
    );
    let warnings = lint_exclude_rules(&rules);
    assert_eq!(
        warnings,
        vec![
            ExcludeLintWarning {
                kind: ExcludeLintKind::MissingEnvPrefix,
                line_number: 1,
                rule: "HOME/.cache".to_string(),
                parent_rule: "HOME".to_string(),
                parent_line_number: None,
                suggested_fix: "$HOME/.cache".to_string(),
            },
            ExcludeLintWarning {
                kind: ExcludeLintKind::MissingEnvPrefix,
                line_number: 2,
                rule: "!HOME/.var/app".to_string(),
                parent_rule: "HOME".to_string(),
                parent_line_number: None,
                suggested_fix: "!$HOME/.var/app".to_string(),
            },
        ]
    );
    assert!(lint_exclude_rules(&ExcludeRules::from_text("HOME")).is_empty());
}

/// AC-M8-709-2: Duplicate and redundant rules across folders, Trash preset, and expert lines warn,
/// while re-exclusions or re-negations after an intervening override do not warn.
#[test]
fn ac_m8_709_2_lint_warns_on_duplicate_and_redundant_rules() {
    let dup_lines = ExcludeRules::from_text("*.tmp\n.git\n*.tmp");
    assert_eq!(
        lint_exclude_rules(&dup_lines),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 3,
            rule: "*.tmp".to_string(),
            parent_rule: "*.tmp".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    let folder_dup = ExcludeRules {
        folders: vec!["$HOME/.cache".to_string()],
        lines: vec![
            "$HOME/.cache".to_string(),
            "$HOME/.cache/thumbnails".to_string(),
        ],
        ..ExcludeRules::default()
    };
    assert_eq!(
        lint_exclude_rules(&folder_dup),
        vec![
            ExcludeLintWarning {
                kind: ExcludeLintKind::DuplicateRule,
                line_number: 1,
                rule: "$HOME/.cache".to_string(),
                parent_rule: "$HOME/.cache".to_string(),
                parent_line_number: None,
                suggested_fix: String::new(),
            },
            ExcludeLintWarning {
                kind: ExcludeLintKind::DuplicateRule,
                line_number: 2,
                rule: "$HOME/.cache/thumbnails".to_string(),
                parent_rule: "$HOME/.cache".to_string(),
                parent_line_number: None,
                suggested_fix: String::new(),
            },
        ]
    );

    let child_under_line = ExcludeRules::from_text("dir\ndir/sub");
    assert_eq!(
        lint_exclude_rules(&child_under_line),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 2,
            rule: "dir/sub".to_string(),
            parent_rule: "dir".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    let trash_dup = ExcludeRules {
        exclude_trash: true,
        lines: vec!["$HOME/.local/share/Trash".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        lint_exclude_rules(&trash_dup),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 1,
            rule: "$HOME/.local/share/Trash".to_string(),
            parent_rule: "$HOME/.local/share/Trash".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    // Intervening negations or re-exclusions make the later rule live, not redundant.
    for live in [
        "dir/*\n!dir/sub\ndir/sub/cache",
        "dir/*\n!dir/sub\ndir/*",
        "*.log\n!important.log\n*.log",
        "dir/a\n!dir/a\ndir/a",
        "a/*\n!a/keep\na/keep\n!a/keep",
        "!a\na\n!a",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(live)).is_empty(),
            "expected no duplicate warning for live override sequence: {live:?}"
        );
    }

    let trash_re_excluded = ExcludeRules {
        exclude_trash: true,
        lines: vec![
            "!$HOME/.local/share/Trash".to_string(),
            "$HOME/.local/share/Trash".to_string(),
        ],
        ..ExcludeRules::default()
    };
    assert!(lint_exclude_rules(&trash_re_excluded).is_empty());

    // Redundant child under Trash preset warns.
    let trash_child = ExcludeRules {
        exclude_trash: true,
        lines: vec!["$HOME/.local/share/Trash/files".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        lint_exclude_rules(&trash_child),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 1,
            rule: "$HOME/.local/share/Trash/files".to_string(),
            parent_rule: "$HOME/.local/share/Trash".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );
}

/// AC-M8-709-2 (cont.): Unrelated overrides still warn as duplicates, while overlapping globs,
/// basename/suffix matches, and `ignore_case` overrides do not warn.
#[test]
fn ac_m8_709_2_lint_duplicate_overrides_globs_and_ignore_case() {
    // Unrelated intervening negations or exclusions must not suppress real duplicates.
    let unrelated_neg = ExcludeRules::from_text("/alpha\n!/beta\n/alpha");
    assert_eq!(
        lint_exclude_rules(&unrelated_neg),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 3,
            rule: "/alpha".to_string(),
            parent_rule: "/alpha".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    let unrelated_excl = ExcludeRules::from_text("!/alpha\n/beta\n!/alpha");
    assert_eq!(
        lint_exclude_rules(&unrelated_excl),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 3,
            rule: "!/alpha".to_string(),
            parent_rule: "!/alpha".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    // Unrelated glob overrides on disjoint anchored paths must still warn on line 3.
    for disjoint in [
        "/alpha\n!/beta/*\n/alpha",
        "!/alpha\n/beta/*\n!/alpha",
        "/alpha/foo.log\n!/beta/*.log\n/alpha/foo.log",
        "/alpha/**\n!/beta/**\n/alpha/**",
    ] {
        let warnings = lint_exclude_rules(&ExcludeRules::from_text(disjoint));
        assert_eq!(
            warnings.len(),
            1,
            "expected DuplicateRule for disjoint glob sequence: {disjoint:?}"
        );
        assert_eq!(warnings[0].kind, ExcludeLintKind::DuplicateRule);
        assert_eq!(warnings[0].line_number, 3);
    }

    // Overlapping globs, basename/suffix matches, and ignore_case overrides must not warn.
    for live_overlap in [
        "*.log\n!important.*\n*.log",
        "file?.txt\n!file[0-9].txt\nfile?.txt",
        "dir/file.txt\n!file.txt\ndir/file.txt",
        "!file.txt\ndir/file.txt\n!file.txt",
        "/home/alice/dir/sub/file.txt\n!sub/file.txt\n/home/alice/dir/sub/file.txt",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(live_overlap)).is_empty(),
            "expected no duplicate warning for overlapping live sequence: {live_overlap:?}"
        );
    }
    for case_insensitive in ["*.TMP\n!keep.tmp\n*.TMP", "/alpha\n!/ALPHA\n/alpha"] {
        let rules = ExcludeRules {
            ignore_case: true,
            ..ExcludeRules::from_text(case_insensitive)
        };
        assert!(
            lint_exclude_rules(&rules).is_empty(),
            "expected no duplicate warning with ignore_case: {case_insensitive:?}"
        );
    }

    // Repeated `*` tokens must not blow up exponentially.
    let many_stars = ExcludeRules::from_text(
        "********************x\n!********************y\n********************x",
    );
    let star_warnings = lint_exclude_rules(&many_stars);
    assert_eq!(star_warnings.len(), 1);
    assert_eq!(star_warnings[0].kind, ExcludeLintKind::DuplicateRule);
    assert_eq!(star_warnings[0].line_number, 3);
}
