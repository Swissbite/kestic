// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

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
    let _guard = RestoreModeGuard(locked_dir.clone(), 0o700);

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
