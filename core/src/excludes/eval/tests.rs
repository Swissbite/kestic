// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::path::Path;

#[test]
fn evaluate_exclude_path_covers_folders_trash_negations_and_ignore_case() {
    let home = Path::new("/home/alice");
    let source = Path::new("/home/alice");

    // Working negation vs shadowed negation.
    let working = ExcludeRules::from_text("dir/*\n!dir/inner");
    let res_inner = evaluate_exclude_path(&working, source, Some(home), "dir/inner");
    assert!(res_inner.included);
    assert_eq!(res_inner.matched_rule.as_deref(), Some("!dir/inner"));
    assert_eq!(res_inner.matched_line, Some(2));
    assert_eq!(res_inner.matched_source, ExcludeMatchSource::Expert);

    let res_other = evaluate_exclude_path(&working, source, Some(home), "dir/other.txt");
    assert!(!res_other.included);
    assert_eq!(res_other.matched_rule.as_deref(), Some("dir/*"));
    assert_eq!(res_other.matched_line, Some(1));

    let shadowed = ExcludeRules::from_text("dir\n!dir/inner");
    let res_shadowed = evaluate_exclude_path(&shadowed, source, Some(home), "dir/inner/file.txt");
    assert!(!res_shadowed.included);
    assert_eq!(res_shadowed.matched_rule.as_deref(), Some("dir"));
    assert_eq!(res_shadowed.matched_line, Some(1));

    // Simple folder + trash + ignore_case.
    let mut complex = ExcludeRules {
        folders: vec!["/home/alice/Downloads".to_string()],
        lines: vec!["*.TMP".to_string()],
        exclude_trash: true,
        ignore_case: true,
        ..ExcludeRules::default()
    };

    let folder_hit = evaluate_exclude_path(
        &complex,
        source,
        Some(home),
        "/home/alice/Downloads/archive.zip",
    );
    assert!(!folder_hit.included);
    assert_eq!(folder_hit.matched_source, ExcludeMatchSource::Folder);

    let trash_hit = evaluate_exclude_path(
        &complex,
        source,
        Some(home),
        "/home/alice/.local/share/Trash/files/old.doc",
    );
    assert!(!trash_hit.included);
    assert_eq!(trash_hit.matched_source, ExcludeMatchSource::Trash);

    let vol_trash_hit =
        evaluate_exclude_path(&complex, source, Some(home), "sub/.Trash-1000/deleted.txt");
    assert!(!vol_trash_hit.included);
    assert_eq!(vol_trash_hit.matched_source, ExcludeMatchSource::Trash);

    let case_hit = evaluate_exclude_path(&complex, source, Some(home), "notes/draft.tmp");
    assert!(!case_hit.included);
    assert_eq!(case_hit.matched_rule.as_deref(), Some("*.TMP"));

    complex.ignore_case = false;
    let case_miss = evaluate_exclude_path(&complex, source, Some(home), "notes/draft.tmp");
    assert!(case_miss.included);
    assert_eq!(case_miss.matched_source, ExcludeMatchSource::None);

    let empty = evaluate_exclude_path(&complex, source, Some(home), "   ");
    assert!(empty.included);
    assert_eq!(empty.matched_source, ExcludeMatchSource::Empty);
}

/// Issue #379: the path test treats a folder rule literally, as restic does with the written
/// line: (a) the folder `Fotos [2020]` is excluded, (b) `Fotos 2`, which the unmasked brackets
/// would match, is backed up, (c) a folder with `$` in its name is excluded, and (d) an expert
/// line with `\` matches its character literally.
#[test]
fn issue_379_path_test_takes_folder_names_literally() {
    let root = Path::new("/src");
    let rules = ExcludeRules {
        folders: vec![
            "/src/Fotos [2020]".to_string(),
            "/src/Kosten $X".to_string(),
        ],
        lines: vec!["/src/a\\*b".to_string()],
        ..ExcludeRules::default()
    };
    let included = |p: &str| evaluate_exclude_path(&rules, root, None, p).included;
    assert!(!included("/src/Fotos [2020]/a.jpg"), "(a) Fotos [2020]");
    assert!(included("/src/Fotos 2/a.jpg"), "(b) Fotos 2");
    assert!(!included("/src/Kosten $X/b.pdf"), "(c) Kosten $X");
    assert!(!included("/src/a*b"), "(d) a*b excluded");
    assert!(included("/src/aXb"), "(d) aXb backed up");
}
