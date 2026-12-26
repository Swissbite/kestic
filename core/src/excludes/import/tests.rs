// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::excludes::ExcludeRules;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use tempfile::TempDir;

struct RestoreModeGuard(PathBuf, u32);

impl Drop for RestoreModeGuard {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

/// Issue #772 (1.7): `plan_exclude_folder_import` classifies dangling symlinks, file symlinks,
/// and direct symlink loops as `KeptExpertRule { reason: NotADirectory }`, imports directory
/// symlinks as `exists_on_disk = true`, does not treat `PermissionDenied` as missing, and does
/// not falsely mark `ENOTDIR` or ancestor-loop children as `exists_on_disk = true`.
#[test]
fn issue_772_symlinks_and_permission_denied_in_import() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).expect("create home");

    let real_file = home.join("real_file.txt");
    std::fs::write(&real_file, b"content").expect("create real_file");
    let real_dir = home.join("real_dir");
    std::fs::create_dir_all(&real_dir).expect("create real_dir");

    symlink(home.join("no_such_target"), home.join("dangling")).expect("create dangling");
    symlink(&real_file, home.join("file_link")).expect("create file_link");
    symlink(&real_dir, home.join("dir_link")).expect("create dir_link");

    let loop_a = home.join("loop_a");
    let loop_b = home.join("loop_b");
    symlink(&loop_b, &loop_a).expect("create loop_a");
    symlink(&loop_a, &loop_b).expect("create loop_b");

    let locked_dir = home.join("locked");
    std::fs::create_dir_all(locked_dir.join("sub")).expect("create locked/sub");
    std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000))
        .expect("chmod 000 locked");
    let _guard = RestoreModeGuard(locked_dir, 0o700);

    let lines_text = [
        "$HOME/dangling",
        "$HOME/file_link",
        "$HOME/dir_link",
        "$HOME/locked/sub",
        "$HOME/real_file.txt/sub",
        "$HOME/loop_a",
        "$HOME/loop_a/sub",
        "$HOME/truly_missing",
    ]
    .join("\n");

    let plan = plan_exclude_folder_import(&[], &lines_text, Some(&home));

    // (a) Dangling symlink, file symlink, and direct symlink loop are kept as NotADirectory.
    assert_eq!(
        plan.kept,
        vec![
            KeptExpertRule {
                line_number: 1,
                raw_line: "$HOME/dangling".to_string(),
                reason: ImportSkipReason::NotADirectory,
            },
            KeptExpertRule {
                line_number: 2,
                raw_line: "$HOME/file_link".to_string(),
                reason: ImportSkipReason::NotADirectory,
            },
            KeptExpertRule {
                line_number: 6,
                raw_line: "$HOME/loop_a".to_string(),
                reason: ImportSkipReason::NotADirectory,
            },
        ],
        "(a) dangling symlink, file symlink, and direct symlink loop must be kept as NotADirectory"
    );

    // (b) Dir symlink and PermissionDenied are importable with exists_on_disk = true;
    // ENOTDIR child, ancestor-loop child, and genuinely missing path have exists_on_disk = false.
    let by_path: Vec<(&str, bool)> = plan
        .importable
        .iter()
        .map(|i| (i.normalized_path.as_str(), i.exists_on_disk))
        .collect();
    assert_eq!(
        by_path,
        vec![
            ("$HOME/dir_link", true),
            ("$HOME/locked/sub", true),
            ("$HOME/real_file.txt/sub", false),
            ("$HOME/loop_a/sub", false),
            ("$HOME/truly_missing", false),
        ],
        "(b) dir symlink and PermissionDenied must not be treated as missing; ENOTDIR/ancestor-loop must not be treated as existing"
    );
}

/// AC-M8-550-1: `plan_exclude_folder_import` classifies anchored plain paths, globs, negations,
/// relative paths, regular files, non-existent paths, existing folders, and paths after `!`.
#[test]
fn ac_m8_550_1_plan_exclude_folder_import_classifies_rules() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let existing_dir = home.join("Downloads");
    let existing_file = home.join("notes.txt");
    let special_dir = home.join("a[1]*b");
    let other_dir = dir.path().join("var_cache");
    fs::create_dir_all(&existing_dir).expect("mkdir Downloads");
    fs::create_dir_all(&special_dir).expect("mkdir special_dir");
    fs::create_dir_all(&other_dir).expect("mkdir other_dir");
    fs::write(&existing_file, b"hi").expect("write notes.txt");

    let existing_folders = vec!["$HOME/Downloads".to_string()];
    let lines_text = [
        "# comment stays ignored",
        "",
        "$HOME/Downloads",
        &format!("{}/MissingDir", home.display()),
        &format!(r"{}/a\[1\]\*b", home.display()),
        &other_dir.to_string_lossy(),
        &existing_file.to_string_lossy(),
        "*.tmp",
        "node_modules",
        "$HOME/../etc",
        "$OTHER/cache",
        "~/Videos",
        "/tmp/[$]dollar",
        "!$HOME/Downloads/keep",
        "$HOME/AfterNegation",
    ]
    .join("\n");

    assert!(has_importable_exclude_folders(&lines_text));
    assert!(!has_importable_exclude_folders(
        "*.tmp\nnode_modules\n!/foo\n$HOME/After"
    ));

    let plan: ExcludeFolderImportPlan =
        plan_exclude_folder_import(&existing_folders, &lines_text, Some(&home));

    // (a) & (c): only anchored plain paths before `!` (not regular files, not `..`, not other `$VAR`)
    let importable_lines: Vec<usize> = plan.importable.iter().map(|i| i.line_number).collect();
    assert_eq!(importable_lines, vec![3, 4, 5, 6]);

    assert_eq!(plan.importable[0].normalized_path, "$HOME/Downloads");
    assert!(plan.importable[0].exists_on_disk);
    assert!(plan.importable[0].already_in_folders);

    assert_eq!(plan.importable[1].normalized_path, "$HOME/MissingDir");
    assert!(!plan.importable[1].exists_on_disk);
    assert!(!plan.importable[1].already_in_folders);

    assert_eq!(plan.importable[2].normalized_path, "$HOME/a[1]*b");
    assert!(plan.importable[2].exists_on_disk);
    assert!(!plan.importable[2].already_in_folders);

    assert_eq!(
        plan.importable[3].normalized_path,
        other_dir.to_string_lossy().as_ref()
    );
    assert!(plan.importable[3].exists_on_disk);
    assert!(!plan.importable[3].already_in_folders);

    // (b): kept rules with their exact reasons
    let kept_reasons: Vec<(usize, ImportSkipReason)> = plan
        .kept
        .iter()
        .map(|k| (k.line_number, k.reason))
        .collect();
    assert_eq!(
        kept_reasons,
        vec![
            (7, ImportSkipReason::NotADirectory),
            (8, ImportSkipReason::GlobPattern),
            (9, ImportSkipReason::RelativePath),
            (10, ImportSkipReason::ParentTraversal),
            (11, ImportSkipReason::UnsupportedVar),
            (12, ImportSkipReason::UnsupportedVar),
            (13, ImportSkipReason::GlobPattern),
            (14, ImportSkipReason::Negation),
            (15, ImportSkipReason::AfterNegation),
        ]
    );
}

/// AC-M8-550-2: `apply_exclude_folder_import` unescapes, normalizes, deduplicates into `folders`,
/// removes only selected lines, and preserves generated `--exclude-file` semantics.
#[test]
fn ac_m8_550_2_apply_exclude_folder_import_unescapes_and_preserves_semantics() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let special = home.join("a[1]*b");
    let escaped_misc = home.join(r"q?s\t#u");
    let bang_dir = dir.path().join("!bang");
    fs::create_dir_all(&special).expect("mkdir special");
    fs::create_dir_all(&escaped_misc).expect("mkdir escaped_misc");
    fs::create_dir_all(&bang_dir).expect("mkdir bang_dir");

    let existing_folders = vec!["$HOME/.cache".to_string()];
    let lines_text = [
        "# header comment",
        "",
        "$HOME/.cache",
        &format!(r"{}/a\[1\]\*b", home.display()),
        &format!(r"{}/q\?s\\t\#u", home.display()),
        &format!(r"{}/\!bang", dir.path().display()),
        "$HOME/Unselected",
        "*.tmp",
        "!$HOME/.cache/keep",
        "$HOME/AfterNeg",
    ]
    .join("\n");

    let before_rules = ExcludeRules {
        folders: existing_folders.clone(),
        lines: lines_text.lines().map(str::to_string).collect(),
        ..ExcludeRules::default()
    };
    let before_file = before_rules.to_exclude_file_contents_with_home(Some(&home));

    // Select lines 3, 4, 5, 6 (leave line 7 unselected, and ignore invalid/non-importable line 10).
    let (new_folders, new_lines_text) = apply_exclude_folder_import(
        &existing_folders,
        &lines_text,
        &[3, 4, 5, 6, 10],
        Some(&home),
    );

    // (a): normalized, unescaped, and deduplicated
    assert_eq!(
        new_folders,
        vec![
            "$HOME/.cache".to_string(),
            "$HOME/a[1]*b".to_string(),
            r"$HOME/q?s\t#u".to_string(),
            bang_dir.to_string_lossy().into_owned(),
        ]
    );

    // (b): comments, blank lines, unselected lines, and complex/after-negation lines preserved
    assert_eq!(
        new_lines_text,
        [
            "# header comment",
            "",
            "$HOME/Unselected",
            "*.tmp",
            "!$HOME/.cache/keep",
            "$HOME/AfterNeg",
        ]
        .join("\n")
    );

    // (c): generated exclude file preserves exact escaped patterns and ordering before `!`
    let after_rules = ExcludeRules {
        folders: new_folders,
        lines: new_lines_text.lines().map(str::to_string).collect(),
        ..ExcludeRules::default()
    };
    let after_file = after_rules.to_exclude_file_contents_with_home(Some(&home));
    assert!(after_file.contains(r"$HOME/a\[1\]\*b"));
    assert!(after_file.contains(r"$HOME/q\?s\\t#u"));
    assert!(after_file.contains(&format!("{}/!bang", dir.path().display())));
    assert!(after_file.contains("$HOME/AfterNeg"));
    // Every active pattern from `before_file` (excluding the header comment and duplicate `$HOME/.cache`)
    // is present in `after_file`, and `!$HOME/.cache/keep` remains before `$HOME/AfterNeg`.
    assert!(before_file.contains(r"a\[1\]\*b"));
    let neg_pos = after_file.find("!$HOME/.cache/keep").expect("negation");
    let after_pos = after_file.find("$HOME/AfterNeg").expect("after neg");
    assert!(neg_pos < after_pos);

    // Invalid restic escapes and control characters must stay in Expert Rules untouched.
    let invalid_lines =
        "/tmp/foo\\\n/tmp/trailing\\ \n/tmp/foo\\/bar\n/tmp/bad\rpath\n/tmp/bad\0path";
    let invalid_plan = plan_exclude_folder_import(&[], invalid_lines, Some(&home));
    assert!(invalid_plan.importable.is_empty());
    assert_eq!(
        invalid_plan
            .kept
            .iter()
            .map(|k| (k.line_number, k.reason))
            .collect::<Vec<_>>(),
        vec![
            (1, ImportSkipReason::InvalidSyntax),
            (2, ImportSkipReason::InvalidSyntax),
            (3, ImportSkipReason::InvalidSyntax),
            (4, ImportSkipReason::InvalidSyntax),
            (5, ImportSkipReason::InvalidSyntax),
        ]
    );
    let (inv_folders, inv_lines) =
        apply_exclude_folder_import(&[], invalid_lines, &[1, 2, 3, 4, 5], Some(&home));
    assert!(inv_folders.is_empty());
    assert_eq!(inv_lines, invalid_lines);

    // When `home_dir` is `None`, `$HOME/...` must not probe `$PWD/$HOME/...`.
    let no_home_plan = plan_exclude_folder_import(&[], "$HOME/Downloads", None);
    assert_eq!(no_home_plan.importable.len(), 1);
    assert!(!no_home_plan.importable[0].exists_on_disk);
}
