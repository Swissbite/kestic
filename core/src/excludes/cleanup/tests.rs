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

/// AC-M8-551-1: `scan_missing_exclude_folders` detects non-existent `folders` and anchored
/// literal `lines`, while respecting the unmounted-source guardrail (including `Source::Drive`),
/// ignoring non-`NotFound` errors (`PermissionDenied`), and leaving globs, negations, comments,
/// `$VAR`, `..`, and unanchored relative patterns untouched.
#[test]
fn ac_m8_551_1_scan_missing_exclude_folders_and_guardrails() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let source = home.join("Documents");
    let existing_folder = home.join("Existing");
    let nested_rel = source.join("proj/sub/missing_rel");
    let locked_parent = source.join("locked");
    let locked_child = locked_parent.join("secret_sub");
    std::fs::create_dir_all(&existing_folder).expect("create existing");
    std::fs::create_dir_all(&nested_rel).expect("create nested_rel");
    std::fs::create_dir_all(&locked_child).expect("create locked_child");

    let missing_home = home.join("DeletedFolder");
    let missing_abs = tmp.path().join("deleted_abs");

    let folders = vec![
        "$HOME/Existing".to_string(),
        "$HOME/DeletedFolder".to_string(),
        missing_abs.to_string_lossy().into_owned(),
        locked_child.to_string_lossy().into_owned(),
    ];
    let lines_text = [
        "# comment",
        "",
        "$HOME/Existing",
        "$HOME/DeletedFolder",
        &format!("{}\\*star", tmp.path().join("escaped").display()),
        "sub/missing_rel",
        "./alpha",
        "*.tmp",
        "dir/foo?.txt",
        "dir/[a-z]/sub",
        "node_modules",
        "old_basename/",
        "!$HOME/DeletedFolder/keep",
        "$XDG_CACHE_HOME/missing",
        "$HOME/../outside",
        "~/missing_tilde",
        &locked_child.to_string_lossy(),
    ]
    .join("\n");

    // (a) Unreachable/missing source_path -> source_reachable = false and no entries marked missing.
    let unmounted_source = tmp.path().join("unmounted_drive");
    let unmounted_plan =
        scan_missing_exclude_folders(&unmounted_source, &folders, &lines_text, Some(&home), false);
    assert!(!unmounted_plan.source_reachable);
    assert!(unmounted_plan.missing_folders.is_empty());
    assert!(unmounted_plan.missing_expert_lines.is_empty());

    // (b) Reachable source_path -> detects missing folders and anchored literal expert lines,
    // while PermissionDenied (chmod 000) is NOT treated as missing.
    std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o000))
        .expect("chmod 000");
    let plan = scan_missing_exclude_folders(&source, &folders, &lines_text, Some(&home), false);
    std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o700))
        .expect("restore 700");

    assert!(plan.source_reachable);
    assert_eq!(plan.missing_folders.len(), 2);
    assert_eq!(plan.missing_folders[0].index, 1);
    assert_eq!(plan.missing_folders[0].rule, "$HOME/DeletedFolder");
    assert_eq!(
        plan.missing_folders[0].resolved_path,
        missing_home.to_string_lossy()
    );
    assert_eq!(plan.missing_folders[1].index, 2);
    assert_eq!(
        plan.missing_folders[1].resolved_path,
        missing_abs.to_string_lossy()
    );

    // (c) Globs (*, ?, [), negations, comments, $VAR, .., and unanchored relative patterns untouched.
    assert_eq!(
        plan.missing_expert_lines
            .iter()
            .map(|m| (m.line_number, m.raw_line.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (4, "$HOME/DeletedFolder"),
            (
                5,
                &format!("{}\\*star", tmp.path().join("escaped").display()) as &str
            ),
        ]
    );
    assert_eq!(
        plan.missing_expert_lines[1].resolved_path,
        tmp.path().join("escaped*star").to_string_lossy()
    );

    // (b2) ignore_case = true (--iexclude-file) matches differently-cased existing folders,
    // including backtracking across empty case-collision siblings, U+0130 ('İ'), and literal '\' in folders.
    let icase_cache_upper = home.join("Cache");
    let icase_cache_lower_sub = home.join("cache/sub");
    let icase_idir = home.join("idir");
    let backslash_dir = home.join(r"dir\name");
    std::fs::create_dir_all(&icase_cache_upper).expect("create Cache");
    std::fs::create_dir_all(&icase_cache_lower_sub).expect("create cache/sub");
    std::fs::create_dir_all(&icase_idir).expect("create idir");
    std::fs::create_dir_all(&backslash_dir).expect("create dir\\name");

    let icase_folders = vec![
        "$HOME/existing".to_string(),
        "$HOME/missing".to_string(),
        r"$HOME/dir\name".to_string(),
    ];
    let icase_lines = "$HOME/existing\n$HOME/Cache/sub\n$HOME/\u{0130}dir\n$HOME/missing";
    let icase_plan =
        scan_missing_exclude_folders(&source, &icase_folders, icase_lines, Some(&home), true);
    assert_eq!(icase_plan.missing_folders.len(), 1);
    assert_eq!(icase_plan.missing_folders[0].rule, "$HOME/missing");
    assert_eq!(icase_plan.missing_expert_lines.len(), 1);
    assert_eq!(icase_plan.missing_expert_lines[0].raw_line, "$HOME/missing");
}

/// AC-M8-551-1(a): `Source::Drive` with empty mountpoint, unmounted mountpoint, or mismatched
/// drive identity reports `source_reachable == false` and marks zero entries missing.
#[test]
fn ac_m8_551_1_drive_mount_and_mismatch_guardrails() {
    use crate::model::{Backup, DestinationId, Source, SourceIdentity};
    use crate::mount::{FakeMountInspector, FakeMountState};

    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let folders = vec!["$HOME/DeletedFolder".to_string()];
    let lines_text = "$HOME/DeletedFolder";

    // Empty mountpoint dir on disk -> source_reachable = false.
    let empty_drive_mp = tmp.path().join("empty_drive_mp");
    std::fs::create_dir_all(&empty_drive_mp).expect("create empty_drive_mp");
    let drive_backup = Backup::new(
        "Drive",
        Source::drive(&empty_drive_mp),
        DestinationId::generate().expect("dest"),
    )
    .expect("drive backup");
    let drive_plan = scan_missing_exclude_folders_for_backup(
        &drive_backup,
        &folders,
        lines_text,
        Some(&home),
        &FakeMountInspector::new(FakeMountState {
            mountinfo: String::new(),
            empty_dirs: [(empty_drive_mp, true)].into_iter().collect(),
            ..FakeMountState::default()
        }),
        false,
    );
    assert!(!drive_plan.source_reachable);
    assert!(drive_plan.missing_folders.is_empty());
    assert!(drive_plan.missing_expert_lines.is_empty());

    // Unmounted (non-empty mountinfo resolving to `/`, even with non-empty dir) -> false.
    let non_empty_mp = tmp.path().join("media/usb");
    std::fs::create_dir_all(non_empty_mp.join("placeholder")).expect("create placeholder");
    let unmounted_drive = Backup::new(
        "DriveUnmounted",
        Source::drive(&non_empty_mp),
        DestinationId::generate().expect("dest"),
    )
    .expect("drive unmounted");
    let unmounted_drive_plan = scan_missing_exclude_folders_for_backup(
        &unmounted_drive,
        &folders,
        lines_text,
        Some(&home),
        &FakeMountInspector::new(FakeMountState {
            mountinfo: "10 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n".to_string(),
            ..FakeMountState::default()
        }),
        false,
    );
    assert!(!unmounted_drive_plan.source_reachable);
    assert!(unmounted_drive_plan.missing_folders.is_empty());

    // DriveMismatch (different FS UUID) -> false.
    let mountinfo_mismatch = format!(
        "10 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n20 10 8:17 / {} rw,relatime - ext4 /dev/sdb1 rw\n",
        non_empty_mp.display()
    );
    let mut mismatch_drive = Backup::new(
        "DriveMismatch",
        Source::drive(&non_empty_mp),
        DestinationId::generate().expect("dest"),
    )
    .expect("drive mismatch");
    mismatch_drive.source.identity = Some(SourceIdentity::FsUuid {
        fs_uuid: "expected-uuid".to_string(),
    });
    let mismatch_plan = scan_missing_exclude_folders_for_backup(
        &mismatch_drive,
        &folders,
        lines_text,
        Some(&home),
        &FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo_mismatch,
            device_uuids: [(
                "/dev/sdb1".to_string(),
                ("other-uuid".to_string(), Some("OTHER".to_string())),
            )]
            .into_iter()
            .collect(),
            ..FakeMountState::default()
        }),
        false,
    );
    assert!(!mismatch_plan.source_reachable);
    assert!(mismatch_plan.missing_folders.is_empty());
}

/// AC-M8-551-2: `apply_missing_exclude_cleanup` removes only selected `folders` indices and
/// `lines` line numbers, preserving unselected entries, comments, blank lines, and rule order.
#[test]
fn ac_m8_551_2_apply_missing_exclude_cleanup_removes_only_selected() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let source = home.join("Documents");
    std::fs::create_dir_all(home.join("Existing")).expect("create existing");
    std::fs::create_dir_all(&source).expect("create source");

    let folders = vec![
        "$HOME/Existing".to_string(),
        "$HOME/MissingA".to_string(),
        "$HOME/MissingB".to_string(),
    ];
    let lines_text = [
        "# header",
        "",
        "$HOME/MissingLine1",
        "*.tmp",
        "$HOME/MissingLine2",
        "!$HOME/keep",
    ]
    .join("\n");

    // (a) Remove only folder index 1 and line 3; keep folder 2 and line 5 (unselected),
    // and ignore forged non-missing index 0 or line 4.
    let (new_folders, new_lines) = apply_missing_exclude_cleanup(
        &source,
        &folders,
        &lines_text,
        &[0, 1],
        &[3, 4],
        Some(&home),
        false,
    );
    assert_eq!(
        new_folders,
        vec!["$HOME/Existing".to_string(), "$HOME/MissingB".to_string()]
    );
    // (b) Comments, blank lines, complex rules, and unselected missing line remain in order.
    assert_eq!(
        new_lines,
        "# header\n\n*.tmp\n$HOME/MissingLine2\n!$HOME/keep"
    );
}
