// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::snapshot::SnapshotId;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;

fn snap_id() -> SnapshotId {
    SnapshotId::parse("abc12345").expect("snapshot id")
}

fn tree(paths: &[&str]) -> SnapshotTree {
    let mut tree = SnapshotTree::default();
    for p in paths {
        tree.nodes
            .entry((*p).to_string())
            .or_default()
            .push(TreeNode {
                is_dir: false,
                size: 0,
                inode: None,
                above: false,
            });
    }
    tree
}

#[test]
fn walk_reads_only_the_selected_entries() {
    let plan = |folder: &str, includes: &[&str]| RestorePlan {
        snapshot_id: snap_id(),
        folder: folder.to_string(),
        includes: includes.iter().map(|i| (*i).to_string()).collect(),
    };
    let sel = ["/h/u/a.txt".to_string(), "/h/u/docs".to_string()];
    assert_eq!(
        walk_paths(
            &plan("/h/u", &["--include=/a.txt", "--include=/docs"]),
            &sel
        ),
        sel.to_vec(),
        "the selected entries, not their common folder"
    );
    assert_eq!(
        walk_paths(&plan("/h/u/docs", &[]), &["/h/u/docs".to_string()]),
        vec!["/h/u/docs".to_string()],
        "a selected folder restored as a whole"
    );
    assert_eq!(
        walk_paths(&plan("/h/u", &[]), &[]),
        vec!["/h/u".to_string()],
        "nothing selected: the whole folder"
    );
}

#[test]
fn folders_above_selected_entries_are_folders() {
    let mut t = tree(&["/a.txt", "/docs/deep/y.txt"]);
    t.add_folders_above(Some(&[
        "/a.txt".to_string(),
        "/docs/deep/y.txt".to_string(),
    ]));
    let is_dir = |p: &str| t.nodes.get(p).map(|n| n[0].is_dir);
    assert_eq!(is_dir("/docs"), Some(true), "the folder in between");
    assert_eq!(
        is_dir("/docs/deep"),
        Some(true),
        "the folder holding the file"
    );
    assert_eq!(
        is_dir("/docs/deep/y.txt"),
        Some(false),
        "the file stays a file"
    );
    assert_eq!(is_dir("/a.txt"), Some(false), "a file at the top");
    assert_eq!(t.nodes.len(), 4, "nothing else is added");
}

/// restic creates no folder for a selected entry the snapshot lacks (checked with 0.18.0
/// and 0.20.0: `--include` of a missing path leaves a link at its parent alone), so the
/// preview does not check folders above it.
#[test]
fn folders_above_a_missing_entry_are_not_checked() {
    let selected = ["/docs/deep/y.txt".to_string(), "/docs/ghost/q".to_string()];
    let mut t = tree(&["/docs/deep/y.txt"]);
    t.add_folders_above(Some(&selected));
    assert!(t.nodes.contains_key("/docs/deep"), "above a found entry");
    assert!(
        !t.nodes.contains_key("/docs/ghost"),
        "nothing above the missing entry"
    );
    assert!(
        !t.writes_below(Some(&selected), "/docs/ghost"),
        "no write below a repository there"
    );
}

/// Right before the run: a protected folder below the target counts when a selected entry
/// holds it or lies in it; one beside the selection and a restore of the whole folder do not.
#[test]
fn selection_reaching_a_folder_below_the_target() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let t = std::fs::canonicalize(tmp.path()).expect("canonical");
    std::fs::create_dir_all(t.join("a/repo")).expect("mkdir");
    let folders = [t.join("a/repo")];
    let plan = |includes: &[&str]| RestorePlan {
        snapshot_id: snap_id(),
        folder: "/s".to_string(),
        includes: includes.iter().map(|i| format!("--include={i}")).collect(),
    };
    let reaches = |sel: &[&str]| {
        let selection: Vec<String> = sel.iter().map(|e| format!("/s{e}")).collect();
        selection_reaches_folder(&plan(sel), &selection, &t, &folders)
    };
    let repo = t.join("a/repo").to_string_lossy().into_owned();
    assert_eq!(
        reaches(&["/a"]),
        Some(repo.clone()),
        "a selected folder holds it"
    );
    assert_eq!(
        reaches(&["/a/repo/x"]),
        Some(repo),
        "a selected entry lies in it"
    );
    assert_eq!(reaches(&["/b"]), None, "beside the selection");
    assert_eq!(
        selection_reaches_folder(&plan(&[]), &[], &t, &folders),
        None,
        "the whole folder is left to the preview"
    );
}

/// AC-M4-05-25: folders above selected entries must be real directories (refusing files,
/// symlinks, nested symlinks, symlink loops, and dangling symlinks while leaving targets
/// behind links untouched).
#[test]
fn folders_above_the_selection_must_be_real_folders() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let t = tmp.path();
    std::fs::create_dir_all(t.join("real/sub")).expect("real folders");
    std::fs::write(t.join("file"), "x").expect("file");
    std::fs::create_dir_all(t.join("other/deep")).expect("other");
    std::fs::write(t.join("other/deep/y.txt"), "behind").expect("behind");
    symlink(t.join("other"), t.join("link")).expect("link");
    std::fs::create_dir(t.join("nested")).expect("nested");
    symlink(t.join("other/deep"), t.join("nested/deep")).expect("nested link");
    symlink("loop", t.join("loop")).expect("symlink loop");
    symlink(t.join("nowhere"), t.join("dangling")).expect("dangling");
    let plan = RestorePlan {
        snapshot_id: snap_id(),
        folder: "/s".to_string(),
        includes: vec!["--include=/x".to_string(), "--include=/y".to_string()],
    };
    let blocked = |entries: &[&str]| {
        let selection: Vec<String> = entries.iter().map(|e| format!("/s{e}")).collect();
        blocked_above_selection(&plan, &selection, t)
    };
    let at = |p: &str| vec![t.join(p).to_string_lossy().into_owned()];
    assert!(blocked(&["/a", "/real/sub/f"]).is_empty(), "real folders");
    assert!(
        blocked(&["/a", "/missing/f"]).is_empty(),
        "a folder restic creates"
    );
    assert_eq!(blocked(&["/a", "/file/f"]), at("file"), "a file");
    assert_eq!(
        blocked(&["/a", "/link/f"]),
        at("link"),
        "a link to a folder"
    );
    assert_eq!(
        blocked(&["/a", "/nested/deep/y.txt"]),
        at("nested/deep"),
        "a nested link"
    );
    assert_eq!(blocked(&["/a", "/loop/f"]), at("loop"), "a symlink loop");
    assert_eq!(
        blocked(&["/a", "/dangling/f"]),
        at("dangling"),
        "a dangling link"
    );
    assert_eq!(
        std::fs::read_to_string(t.join("other/deep/y.txt")).expect("behind unchanged"),
        "behind"
    );
    assert_eq!(
        std::fs::read_to_string(t.join("file")).expect("file unchanged"),
        "x"
    );
}

/// AC-M4-05-25: `execute_preview` refuses files, symlinks, nested symlinks, symlink loops, and
/// dangling symlinks above selected entries *before* launching any restic dry run.
#[test]
fn ac_m4_05_25_execute_preview_refuses_blocked_folders_above_before_dry_run() {
    use crate::backup::{BackupRunError, SnapshotListAccess};
    use crate::clock::FakeClock;
    use crate::model::{Destination, DestinationKind};
    use crate::provider::ResolvedRestic;
    use crate::secrets::InMemorySecretStore;
    use kestic_i18n::codes::RestoreOverwrite;
    use semver::Version;
    use time::macros::datetime;

    let tmp = tempfile::TempDir::new().expect("tempdir");
    let target = tmp.path().join("target");
    let out = tmp.path().join("linked-docs");
    std::fs::create_dir_all(&target).expect("mkdir target");
    std::fs::create_dir_all(out.join("deep")).expect("mkdir out/deep");
    std::fs::write(out.join("deep/y.txt"), "behind").expect("write behind");

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: tmp.path().join("repo"),
        },
    )
    .expect("dest");
    let resolved = ResolvedRestic {
        binary: tmp.path().join("no-restic"),
        version: Version::new(0, 18, 0),
    };
    let store = InMemorySecretStore::default();
    let clock = FakeClock::new(datetime!(2026-11-15 12:00 UTC));
    let kestic_bin = tmp.path().join("kestic");
    let access = SnapshotListAccess {
        destination: &dest,
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &store,
        clock: &clock,
        extra_env: &[],
        runtime_dir: None,
        ssh_config: None,
    };

    let plan = RestorePlan {
        snapshot_id: snap_id(),
        folder: "/s".to_string(),
        includes: vec![
            "--include=/a.txt".to_string(),
            "--include=/docs/deep/y.txt".to_string(),
        ],
    };
    let mut t = tree(&["/a.txt", "/docs/deep/y.txt"]);
    t.add_folders_above(Some(&[
        "/a.txt".to_string(),
        "/docs/deep/y.txt".to_string(),
    ]));

    let assert_refused = |expected_rel: &str, case: &str| {
        let run = PreviewRun {
            plan: &plan,
            tree: &t,
            target: &target,
            overwrite: RestoreOverwrite::Never,
            foreign_owner: false,
            limit_bytes: 1 << 20,
        };
        let err = execute_preview(&access, &run, None)
            .err()
            .unwrap_or_else(|| panic!("{case}: expected InvalidTarget"));
        match err {
            BackupRunError::InvalidTarget { path, .. } => {
                assert_eq!(
                    path,
                    target.join(expected_rel).to_string_lossy(),
                    "AC-M4-05-25 {case}: refused path"
                );
            }
            other => panic!("AC-M4-05-25 {case}: expected InvalidTarget, got {other:?}"),
        }
    };

    // (1) symlink at docs
    symlink(&out, target.join("docs")).expect("docs -> out");
    assert_refused("docs", "symlink at docs");
    std::fs::remove_file(target.join("docs")).expect("rm link");

    // (2) nested symlink at docs/deep
    std::fs::create_dir(target.join("docs")).expect("mkdir docs");
    symlink(out.join("deep"), target.join("docs/deep")).expect("docs/deep -> out/deep");
    assert_refused("docs/deep", "nested symlink at docs/deep");
    std::fs::remove_dir_all(target.join("docs")).expect("rm docs");

    // (3) symlink loop at docs
    symlink("docs", target.join("docs")).expect("docs -> docs");
    assert_refused("docs", "symlink loop at docs");
    std::fs::remove_file(target.join("docs")).expect("rm loop");

    // (4) dangling symlink at docs
    symlink(tmp.path().join("nowhere"), target.join("docs")).expect("docs -> nowhere");
    assert_refused("docs", "dangling symlink at docs");
    std::fs::remove_file(target.join("docs")).expect("rm dangling");

    // (5) regular file at docs
    std::fs::write(target.join("docs"), "a file").expect("write file at docs");
    assert_refused("docs", "file at docs");

    assert_eq!(
        std::fs::read_to_string(out.join("deep/y.txt")).expect("behind unchanged"),
        "behind"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("docs")).expect("file unchanged"),
        "a file"
    );
}

/// AC-M4-05-25: a FIFO or Unix socket at a target file path is refused before any dry run.
#[test]
fn ac_m4_05_25_fifo_and_socket_at_target_are_refused() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let target = tmp.path();
    let fifo = target.join("a.txt");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo");
    assert!(made.success(), "mkfifo");
    let socket = target.join("b.bin");
    let _listener = UnixListener::bind(&socket).expect("unix socket");

    let fifo_tree = tree(&["/a.txt"]);
    assert_eq!(
        special_file_at_target(&fifo_tree, target),
        Some(fifo.to_string_lossy().into_owned()),
        "(a) FIFO at target file is refused"
    );
    let socket_tree = tree(&["/b.bin"]);
    assert_eq!(
        special_file_at_target(&socket_tree, target),
        Some(socket.to_string_lossy().into_owned()),
        "(a) Unix socket at target file is refused"
    );

    let plan = RestorePlan {
        snapshot_id: snap_id(),
        folder: "/src".to_string(),
        includes: vec!["--include=/a.txt".to_string()],
    };
    assert_eq!(
        special_file_in_selection(&plan, &["/src/a.txt".to_string()], target),
        Some(fifo.to_string_lossy().into_owned()),
        "(b) pre-run selection check catches FIFO"
    );
    assert_eq!(
        special_file_in_selection(
            &RestorePlan {
                snapshot_id: snap_id(),
                folder: "/src".to_string(),
                includes: vec!["--include=/b.bin".to_string()],
            },
            &["/src/b.bin".to_string()],
            target
        ),
        Some(socket.to_string_lossy().into_owned()),
        "(b) pre-run selection check catches Unix socket"
    );
}

/// M4-S05: `writes_into_folders` detects when a preview selection reaches Kestic's own config
/// directory and allows selections beside it.
#[test]
fn writes_into_kestic_folder_detected_and_sibling_allowed() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let cfg_parent = std::fs::canonicalize(tmp.path()).expect("canonical");
    let kestic_cfg = cfg_parent.join("kestic");
    std::fs::create_dir_all(&kestic_cfg).expect("mkdir kestic");
    let t = tree(&["/other.txt", "/kestic", "/kestic/config.toml"]);

    let whole_plan = RestorePlan {
        snapshot_id: snap_id(),
        folder: cfg_parent.to_string_lossy().into_owned(),
        includes: vec![],
    };
    assert!(
        writes_into_folders(
            &t,
            &whole_plan,
            &[],
            &cfg_parent,
            std::slice::from_ref(&kestic_cfg)
        ),
        "whole-folder restore reaching kestic config dir is refused"
    );

    let beside_plan = RestorePlan {
        snapshot_id: snap_id(),
        folder: cfg_parent.to_string_lossy().into_owned(),
        includes: vec!["--include=/other.txt".to_string()],
    };
    let beside_sel = [format!("{}/other.txt", cfg_parent.display())];
    assert!(
        !writes_into_folders(
            &t,
            &beside_plan,
            &beside_sel,
            &cfg_parent,
            std::slice::from_ref(&kestic_cfg)
        ),
        "selection beside kestic config dir is allowed"
    );
}

#[test]
fn only_selected_entries_below_a_folder_count() {
    let t = tree(&["/a.txt", "/vault", "/vault/config", "/vaulty/x"]);
    assert!(t.writes_below(None, "/vault"), "everything selected");
    let outside = ["/a.txt".to_string(), "/vaulty".to_string()];
    assert!(
        !t.writes_below(Some(&outside), "/vault"),
        "selection outside"
    );
    let inside = ["/vault/config".to_string()];
    assert!(t.writes_below(Some(&inside), "/vault"), "entry inside");
    assert!(
        !tree(&["/a.txt"]).writes_below(None, "/vault"),
        "no entries there"
    );
}

/// AC-M6-59-1: restoring to the original location with a mount below a restored path
/// (fixed mountinfo) (a) lists that mount and (b) does not list mounts outside the restored
/// paths.
#[test]
fn ac_m6_59_1_preview_lists_mounts_written_into_only() {
    let t = tree(&[
        "/Documents",
        "/Documents/a.txt",
        "/NAS",
        "/NAS/photo.jpg",
        "/Photos",
        "/Photos/vacation.jpg",
    ]);
    let plan = RestorePlan {
        snapshot_id: snap_id(),
        folder: "/home/user".to_string(),
        includes: vec![
            "--include=/Documents".to_string(),
            "--include=/NAS".to_string(),
        ],
    };
    let selection = vec![
        "/home/user/Documents".to_string(),
        "/home/user/NAS".to_string(),
    ];
    let mountinfo = "\
25 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
26 25 259:3 / /home/user rw,relatime shared:2 - ext4 /dev/nvme0n1p3 rw
101 26 0:45 / /home/user/NAS rw,relatime - nfs4 nas:/share rw
102 26 0:46 / /home/user/Photos/External rw,relatime - ext4 /dev/sdb1 rw
103 26 0:47 / /home/user/EmptyMount rw,relatime - ext4 /dev/sdc1 rw
104 25 8:17 / /media/usb rw,relatime - ext4 /dev/sdd1 rw
";
    let mounts = mounts_written_into(&t, &plan, &selection, Path::new("/home/user"), mountinfo);
    assert!(
        mounts.contains(&"/home/user/NAS".to_string()),
        "(a) lists the mount below the restored path: {mounts:?}"
    );
    assert!(
        !mounts.contains(&"/home/user/Photos/External".to_string())
            && !mounts.contains(&"/home/user/EmptyMount".to_string())
            && !mounts.contains(&"/media/usb".to_string())
            && !mounts.contains(&"/home/user".to_string())
            && !mounts.contains(&"/".to_string()),
        "(b) does not list mounts outside the restored paths: {mounts:?}"
    );
    assert_eq!(mounts.len(), 1, "(b) no extra mounts listed: {mounts:?}");
}
