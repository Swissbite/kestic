// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Architecture and DDD invariants for #470 Part 1:
//! - `core/src/keys/flow.rs` split with headroom below 1500 lines
//! - `core/src/backup/retention.rs` extracted and `core/src/<area>.rs` roots kept thin
//! - `DestinationKind::same_location` decoupled from filesystem I/O

use kestic_core::config::AppConfig;
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::model::{Destination, DestinationKind};
use kestic_test_support::workspace::workspace_root;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;

fn line_count(rel: &str) -> usize {
    fs::read_to_string(workspace_root().join(rel))
        .unwrap_or_else(|e| panic!("read {rel}: {e}"))
        .lines()
        .count()
}

/// AC-M7-470-1 (a): `core/src/keys/flow.rs` is split into focused submodules (`flow`, `flow_ops`,
/// `flow_types`, `write_refusal`) and sits well below the 1500-line ceiling (`<= 1000` lines).
#[test]
fn ac_m7_470_1_keys_flow_split_and_headroom() {
    let root = workspace_root();
    for rel in [
        "core/src/keys/flow.rs",
        "core/src/keys/flow_ops.rs",
        "core/src/keys/flow_types.rs",
        "core/src/keys/write_refusal.rs",
    ] {
        assert!(root.join(rel).is_file(), "expected split module {rel}");
        let lines = line_count(rel);
        assert!(
            lines <= 1000,
            "{rel} has {lines} lines (expected <= 1000 for headroom)"
        );
    }
}

/// AC-M7-470-3 (a), (b): `core/src/backup/retention.rs` is extracted and every `core/src/<area>.rs`
/// area root is a thin module index (`<= 100` lines).
#[test]
fn ac_m7_470_3_core_area_roots_thin_and_backup_retention_extracted() {
    let root = workspace_root();
    assert!(
        root.join("core/src/backup/retention.rs").is_file(),
        "(a) core/src/backup/retention.rs must exist"
    );
    let area_roots = [
        "core/src/backup.rs",
        "core/src/destination.rs",
        "core/src/excludes.rs",
        "core/src/keys.rs",
        "core/src/model.rs",
        "core/src/process.rs",
        "core/src/restic.rs",
        "core/src/restore.rs",
        "core/src/retention.rs",
        "core/src/run.rs",
        "core/src/schedule.rs",
        "core/src/snapshot.rs",
    ];
    for rel in area_roots {
        let lines = line_count(rel);
        assert!(
            lines <= 100,
            "(b) area root {rel} has {lines} lines (expected <= 100)"
        );
    }
}

/// Issue #804 (1), (2): split submodules under `core/src/excludes/`, `core/src/model/`, and
/// `i18n/src/messages/` each stay `<= 1,000` lines for headroom below the 1,500-line ceiling.
#[test]
fn issue_804_split_submodules_stay_below_1000_lines() {
    let root = workspace_root();
    for (dir, min_files) in [
        ("core/src/excludes", 7usize),
        ("core/src/model", 4usize),
        ("i18n/src/messages", 6usize),
    ] {
        let mut files: Vec<_> = fs::read_dir(root.join(dir))
            .unwrap_or_else(|e| panic!("read {dir}: {e}"))
            .map(|e| e.expect("entry").path())
            .filter(|p| {
                p.extension().is_some_and(|ext| ext == "rs")
                    && p.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
            })
            .collect();
        files.sort();
        assert!(
            files.len() >= min_files,
            "expected >= {min_files} submodules in {dir}, found {}",
            files.len()
        );
        for file in files {
            let lines = fs::read_to_string(&file)
                .expect("read submodule")
                .lines()
                .count();
            assert!(
                lines <= 1000,
                "{} has {lines} lines (expected <= 1000 for headroom)",
                file.display()
            );
        }
    }
}

/// AC-M7-470-4 (a): `core/src/model.rs` and `core/src/model/` perform no `std::fs` canonicalization.
#[test]
fn ac_m7_470_4_model_has_no_fs_canonicalize() {
    let root = workspace_root();
    let mut files = vec![root.join("core/src/model.rs")];
    for entry in fs::read_dir(root.join("core/src/model")).expect("read core/src/model") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            files.push(path);
        }
    }
    assert!(
        files.len() >= 5,
        "expected model.rs plus >= 4 submodules, got {}",
        files.len()
    );
    for file in files {
        let src = fs::read_to_string(&file).expect("read model source");
        assert!(
            !src.contains("std::fs::canonicalize"),
            "{} must not call std::fs::canonicalize",
            file.display()
        );
        assert!(
            !src.contains("std::fs"),
            "{} must not perform direct std::fs calls or imports",
            file.display()
        );
    }
}

/// AC-M7-470-4 (a), (b): `DestinationKind::same_location` is pure lexical (ignores symlinks on disk
/// while normalizing `.`/`..`/trailing slashes), and `same_location_with(..., canonicalize_local_path)`
/// resolves symlinks at the caller boundary.
#[test]
fn ac_m7_470_4_same_location_is_pure_and_ignores_disk_symlinks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_repo = dir.path().join("real-repo");
    fs::create_dir_all(&real_repo).expect("mkdir");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink");

    let real_kind = DestinationKind::Local {
        path: real_repo.clone(),
    };
    let link_kind = DestinationKind::Local { path: link_repo };
    let lexical_dotdot = DestinationKind::Local {
        path: real_repo.join("sub/../"),
    };

    assert!(
        !real_kind.same_location(&link_kind),
        "(a) pure same_location must not touch disk symlinks"
    );
    assert!(
        real_kind.same_location(&lexical_dotdot),
        "(a) pure same_location still normalizes `.`/`..` and trailing slashes lexically"
    );
    assert!(
        real_kind.same_location_with(&link_kind, canonicalize_local_path),
        "(b) same_location_with(canonicalize_local_path) equates symlinked local paths"
    );
}

/// AC-M7-470-4 (b): `canonicalize_local_path` resolves existing symlinks as well as non-existent
/// leaf components under a symlinked parent directory.
#[test]
fn ac_m7_470_4_canonicalize_local_path_resolves_symlinks_and_missing_leaf() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_parent = dir.path().join("real-parent");
    fs::create_dir_all(&real_parent).expect("mkdir");
    let link_parent = dir.path().join("link-parent");
    symlink(&real_parent, &link_parent).expect("symlink");

    let canon_parent = fs::canonicalize(&real_parent).expect("canonical real_parent");
    assert_eq!(canonicalize_local_path(&link_parent), canon_parent);

    let missing_via_link = link_parent.join("new-repo/sub/../");
    assert_eq!(
        canonicalize_local_path(&missing_via_link),
        canon_parent.join("new-repo")
    );

    // Symlink following a missing `missing/..` segment still resolves.
    let link_via_missing_parent = dir.path().join("missing/../link-parent");
    assert_eq!(
        canonicalize_local_path(&link_via_missing_parent),
        canon_parent
    );
}

/// AC-M7-470-4 (b): `canonicalize_local_path` follows dangling symlinks to unmounted/missing
/// targets and keeps distinct non-UTF-8 symlink targets separate in `same_location_with`.
#[test]
fn ac_m7_470_4_dangling_symlink_and_distinct_non_utf8_targets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_parent = dir.path().join("mountpoint");
    fs::create_dir_all(&real_parent).expect("mkdir mountpoint");
    let unmounted_repo = real_parent.join("repo");
    let dangling_link = dir.path().join("unmounted-link");
    symlink(&unmounted_repo, &dangling_link).expect("dangling symlink");

    assert!(
        DestinationKind::Local {
            path: dangling_link,
        }
        .same_location_with(
            &DestinationKind::Local {
                path: unmounted_repo,
            },
            canonicalize_local_path,
        ),
        "dangling symlink and its missing target must compare equal"
    );

    let non_utf8_a = dir.path().join(OsStr::from_bytes(b"repo-\xff"));
    let non_utf8_b = dir.path().join(OsStr::from_bytes(b"repo-\xfe"));
    fs::create_dir_all(&non_utf8_a).expect("mkdir a");
    fs::create_dir_all(&non_utf8_b).expect("mkdir b");
    let link_a = dir.path().join("link-a");
    let link_b = dir.path().join("link-b");
    symlink(&non_utf8_a, &link_a).expect("symlink a");
    symlink(&non_utf8_b, &link_b).expect("symlink b");

    assert!(
        !DestinationKind::Local { path: link_a }.same_location_with(
            &DestinationKind::Local { path: link_b },
            canonicalize_local_path,
        ),
        "distinct non-UTF-8 canonical targets must not collapse under location comparison"
    );
}

/// AC-M7-470-4 (b): `AppConfig::find_duplicate_destination_with` detects symlinked duplicates when
/// given `canonicalize_local_path`, while `find_duplicate_destination` stays pure lexical.
#[test]
fn ac_m7_470_4_find_duplicate_destination_with_resolves_symlinks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_repo = dir.path().join("real-repo");
    fs::create_dir_all(&real_repo).expect("mkdir");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink");

    let dest =
        Destination::new("Primary", DestinationKind::Local { path: real_repo }).expect("dest");
    let cfg = AppConfig {
        destinations: vec![dest.clone()],
        ..Default::default()
    };
    let link_kind = DestinationKind::Local { path: link_repo };

    assert!(
        cfg.find_duplicate_destination(&link_kind, None).is_none(),
        "pure find_duplicate_destination ignores disk symlinks"
    );
    assert_eq!(
        cfg.find_duplicate_destination_with(&link_kind, None, canonicalize_local_path)
            .map(|d| &d.id),
        Some(&dest.id)
    );
    assert_eq!(
        cfg.find_duplicate_destination_with(&link_kind, Some(&dest.id), canonicalize_local_path)
            .map(|d| &d.id),
        None
    );
}
