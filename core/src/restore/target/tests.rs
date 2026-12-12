// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn folder_names_drop_slashes_control_characters_and_leading_dots() {
    assert_eq!(sanitize_folder_name("..a/b\nc "), "abc");
    assert_eq!(sanitize_folder_name(" .x"), "x");
}

#[test]
fn long_folder_names_keep_the_time_and_fit_the_file_system() {
    let name = new_folder_name(
        &"ö".repeat(200),
        time::macros::datetime!(2026-11-15 12:00 UTC),
    );
    assert!(name.len() <= MAX_NAME_BYTES, "{} bytes", name.len());
    assert!(name.ends_with(" 2026-11-15 12-00"), "{name}");
}

#[test]
fn repositories_below_the_target_are_named_relative_to_it() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("home/vault")).expect("mkdir");
    let target = std::fs::canonicalize(dir.join("home")).expect("canonical");
    let below = repositories_below(
        &target,
        &[
            dir.join("home/vault"),
            dir.join("home"),
            dir.join("elsewhere"),
        ],
    );
    assert_eq!(below, vec!["/vault".to_string()]);
}

#[test]
fn clean_absolute_paths() {
    assert!(is_clean_absolute("/a/b"));
    assert!(!is_clean_absolute("a/b"));
    assert!(!is_clean_absolute("/a/../b"));
    assert!(!is_clean_absolute(""));
    assert!(!is_clean_absolute("/a\0"));
}

#[test]
fn resolve_path_anchors_relative_paths() {
    let cwd = std::env::current_dir()
        .expect("cwd")
        .canonicalize()
        .expect("canon cwd");
    let parent = cwd.parent().expect("cwd parent");
    assert_eq!(resolve_path(Path::new(".")), cwd);
    assert_eq!(resolve_path(Path::new("missing/..")), cwd);
    assert_eq!(resolve_path(Path::new("..")), parent);
    assert_eq!(resolve_path(Path::new("../repo")), parent.join("repo"));
}

fn sample_fp(target: &str) -> PreviewFingerprint {
    PreviewFingerprint {
        destination_id: "dest-1".to_string(),
        snapshot_id: "a".repeat(64),
        selection: vec!["/docs".to_string()],
        original: false,
        target: PathBuf::from(target),
        overwrite: RestoreOverwrite::Never,
    }
}

/// AC-M7-511-6 (a): preview freshness/match, dry-run/blocked evaluation, and target overlap.
#[test]
fn ac_511_6_preview_validity_and_target_overlap() {
    let now = time::macros::datetime!(2026-12-01 12:00 UTC);
    let fp = sample_fp("/tmp/out");
    let other = sample_fp("/tmp/other");

    assert!(preview_matches(&PreviewMatchInput {
        is_done: true,
        finished_at: Some(now - Duration::minutes(9)),
        now,
        used: false,
        preview_fingerprint: &fp,
        wanted_fingerprint: &fp,
    }));
    assert!(!preview_matches(&PreviewMatchInput {
        is_done: false,
        finished_at: Some(now),
        now,
        used: false,
        preview_fingerprint: &fp,
        wanted_fingerprint: &fp,
    }));
    assert!(!preview_matches(&PreviewMatchInput {
        is_done: true,
        finished_at: Some(now - PREVIEW_MAX_AGE - Duration::seconds(1)),
        now,
        used: false,
        preview_fingerprint: &fp,
        wanted_fingerprint: &fp,
    }));
    assert!(!preview_matches(&PreviewMatchInput {
        is_done: true,
        finished_at: Some(now),
        now,
        used: true,
        preview_fingerprint: &fp,
        wanted_fingerprint: &fp,
    }));
    assert!(!preview_matches(&PreviewMatchInput {
        is_done: true,
        finished_at: Some(now),
        now,
        used: false,
        preview_fingerprint: &fp,
        wanted_fingerprint: &other,
    }));

    assert_eq!(
        evaluate_preview_for_restore(true, Some(RestoreTargetCode::InsideRepository), Some(true)),
        PreviewAcceptance::BlockedTarget(RestoreTargetCode::InsideRepository)
    );
    assert_eq!(
        evaluate_preview_for_restore(false, Some(RestoreTargetCode::KesticData), Some(false)),
        PreviewAcceptance::BlockedTarget(RestoreTargetCode::KesticData)
    );
    assert_eq!(
        evaluate_preview_for_restore(true, Some(RestoreTargetCode::ExistsNotEmpty), Some(false)),
        PreviewAcceptance::PreviewRequired
    );
    assert_eq!(
        evaluate_preview_for_restore(true, None, None),
        PreviewAcceptance::PreviewRequired
    );
    assert_eq!(
        evaluate_preview_for_restore(true, Some(RestoreTargetCode::ExistsNotEmpty), Some(true)),
        PreviewAcceptance::Accepted
    );
    assert_eq!(
        evaluate_preview_for_restore(false, None, None),
        PreviewAcceptance::Accepted
    );

    assert!(targets_overlap(Path::new("/tmp/a"), Path::new("/tmp/a")));
    assert!(targets_overlap(Path::new("/tmp/a"), Path::new("/tmp/a/b")));
    assert!(targets_overlap(Path::new("/tmp/a/b"), Path::new("/tmp/a")));
    assert!(!targets_overlap(
        Path::new("/tmp/foo"),
        Path::new("/tmp/foobar")
    ));
    assert!(any_target_overlaps(
        [Path::new("/tmp/foo"), Path::new("/tmp/bar")],
        Path::new("/tmp/bar/sub"),
    ));
    assert!(!any_target_overlaps(
        [Path::new("/tmp/foo")],
        Path::new("/tmp/foobar"),
    ));
}

/// M4-S05: a newly created restore folder has no group or other permissions (`0o700`).
#[test]
fn new_restore_folder_is_private() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let target = tmp.path().join("private");
    let created = create_restore_folder(&target).expect("create restore folder");
    assert_eq!(created, vec![target.clone()]);
    let mode = std::fs::metadata(&target)
        .expect("stat")
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o077,
        0,
        "new restore folder {} must be private, got mode {mode:o}",
        target.display()
    );
}

/// M4-S05: a target inside the repository of any local destination (not only the snapshot's own)
/// is refused with `InsideRepository`.
#[test]
fn target_inside_another_local_repository_is_refused() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let primary = tmp.path().join("repo-primary");
    let other = tmp.path().join("repo-other");
    std::fs::create_dir_all(&primary).expect("mkdir primary");
    std::fs::create_dir_all(&other).expect("mkdir other");
    let target = RestoreTarget::NewFolder {
        dir: other.join("restored-here").to_string_lossy().into_owned(),
    };
    let check = check_target(&target, &[primary, other]);
    assert_eq!(check.code, RestoreTargetCode::InsideRepository);
}

/// M4-S05: a target whose canonical path (behind a symlink) is not valid UTF-8 is detected by
/// `TargetCheck::resolved_is_utf8` so the daemon refuses it before restic runs.
#[test]
fn target_with_non_utf8_real_path_is_detected() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let real = tmp.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    std::fs::create_dir(&real).expect("mkdir caf\\xe9");
    let link = tmp.path().join("link");
    symlink(&real, &link).expect("symlink");
    let target = RestoreTarget::NewFolder {
        dir: link.to_string_lossy().into_owned(),
    };
    let check = check_target(&target, &[]);
    assert!(
        !check.resolved_is_utf8(),
        "resolved path {:?} must be flagged as non-UTF-8",
        check.resolved
    );
}

/// M4-S05: `lies_inside` refuses targets equal to or inside Kestic's config, state or data
/// directories while allowing sibling paths outside them.
#[test]
fn kestic_own_folders_detected_by_lies_inside() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let cfg = tmp.path().join("cfg/kestic");
    let state = tmp.path().join("state/kestic");
    let data = tmp.path().join("data/kestic");
    let sibling = tmp.path().join("cfg/other");
    for dir in [&cfg, &state, &data, &sibling] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let protected = [cfg.clone(), state.clone(), data.clone()];
    assert!(lies_inside(&cfg, &protected), "config dir itself");
    assert!(
        lies_inside(&state.join("restored"), &protected),
        "new folder in state dir"
    );
    assert!(
        lies_inside(&data.join("restored"), &protected),
        "new folder in data dir"
    );
    assert!(
        !lies_inside(&sibling, &protected),
        "sibling outside kestic dirs is allowed"
    );
}
