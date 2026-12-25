// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

struct RestoreModeGuard(PathBuf, u32);

impl Drop for RestoreModeGuard {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

/// Issue #772 (1.7): `exclude_cleanup` must treat dangling symlinks (including trailing slash),
/// file symlinks, directory symlinks, dangling ancestor symlinks (exact and `ignore_case`), and
/// unreadable parent directories conservatively as existing (not safely removable), while still
/// reporting genuinely missing paths under valid directory symlinks.
#[test]
fn issue_772_dangling_and_typed_symlinks_in_cleanup() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let source = home.join("Docs");
    std::fs::create_dir_all(&source).expect("create source");

    let real_file = home.join("real_file.txt");
    std::fs::write(&real_file, b"hello").expect("create real_file");
    let real_dir = home.join("real_dir");
    std::fs::create_dir_all(&real_dir).expect("create real_dir");

    let dangling = home.join("dangling");
    symlink(home.join("does_not_exist"), &dangling).expect("create dangling symlink");

    let file_link = home.join("file_link");
    symlink(&real_file, &file_link).expect("create file symlink");

    let dir_link = home.join("dir_link");
    symlink(&real_dir, &dir_link).expect("create dir symlink");

    let dangling_anc = home.join("Dangling_Anc");
    symlink(home.join("missing_target_dir"), &dangling_anc).expect("create dangling ancestor");

    let locked_parent = home.join("locked");
    std::fs::create_dir_all(locked_parent.join("inner")).expect("create locked/inner");
    std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o000))
        .expect("chmod 000 locked");
    let _guard = RestoreModeGuard(locked_parent, 0o700);

    let abs_dangling_slash = format!("{}/", dangling.display());
    let abs_dangling_dot = format!("{}/.", dangling.display());
    let folders = vec![
        "$HOME/dangling".to_string(),
        abs_dangling_slash.clone(),
        abs_dangling_dot.clone(),
        "$HOME/file_link".to_string(),
        "$HOME/dir_link".to_string(),
        "$HOME/Dangling_Anc/child".to_string(),
        "$HOME/locked/inner".to_string(),
        "$HOME/dir_link/genuinely_missing".to_string(),
    ];
    let lines_text = [
        "$HOME/dangling",
        &abs_dangling_slash,
        &abs_dangling_dot,
        "$HOME/file_link",
        "$HOME/dir_link",
        "$HOME/Dangling_Anc/child",
        "$HOME/locked/inner",
        "$HOME/dir_link/genuinely_missing",
    ]
    .join("\n");

    // (a) Case-sensitive scan: only `dir_link/genuinely_missing` is missing.
    let plan = scan_missing_exclude_folders(&source, &folders, &lines_text, Some(&home), false);
    assert!(plan.source_reachable);
    let missing_folder_rules: Vec<&str> = plan
        .missing_folders
        .iter()
        .map(|m| m.rule.as_str())
        .collect();
    assert_eq!(
        missing_folder_rules,
        vec!["$HOME/dir_link/genuinely_missing"],
        "(a) dangling/file/dir/ancestor symlinks and locked dir must not be reported missing"
    );
    let missing_line_rules: Vec<&str> = plan
        .missing_expert_lines
        .iter()
        .map(|m| m.raw_line.as_str())
        .collect();
    assert_eq!(
        missing_line_rules,
        vec!["$HOME/dir_link/genuinely_missing"],
        "(a) expert lines for dangling/file/dir/ancestor symlinks must not be reported missing"
    );

    // (b) Case-insensitive scan: case-mismatched dangling symlink and dangling ancestor symlink
    // must also be treated conservatively as not missing.
    let icase_folders = vec![
        "$HOME/DANGLING".to_string(),
        "$HOME/dangling_anc/child".to_string(),
        "$HOME/DIR_LINK/genuinely_missing".to_string(),
    ];
    let icase_lines = "$HOME/DANGLING\n$HOME/dangling_anc/child\n$HOME/DIR_LINK/genuinely_missing";
    let icase_plan =
        scan_missing_exclude_folders(&source, &icase_folders, icase_lines, Some(&home), true);
    let icase_missing_folders: Vec<&str> = icase_plan
        .missing_folders
        .iter()
        .map(|m| m.rule.as_str())
        .collect();
    assert_eq!(
        icase_missing_folders,
        vec!["$HOME/DIR_LINK/genuinely_missing"],
        "(b) ignore_case scan must keep case-mismatched dangling symlink and dangling ancestor"
    );
    let icase_missing_lines: Vec<&str> = icase_plan
        .missing_expert_lines
        .iter()
        .map(|m| m.raw_line.as_str())
        .collect();
    assert_eq!(
        icase_missing_lines,
        vec!["$HOME/DIR_LINK/genuinely_missing"],
        "(b) ignore_case expert lines must keep case-mismatched dangling symlink and ancestor"
    );
}
