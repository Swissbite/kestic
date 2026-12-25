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

fn snapshot(paths: &[&str], username: Option<&str>) -> crate::snapshot::ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "time": "2026-11-15T12:00:00Z",
        "paths": paths,
        "username": username,
    }))
    .expect("snapshot json")
}

/// A temporary home folder named `neu`, holding the folders `dirs`.
fn home_neu(dirs: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("neu");
    std::fs::create_dir_all(&home).expect("mkdir home");
    for dir in dirs {
        std::fs::create_dir_all(home.join(dir)).expect("mkdir below home");
    }
    (tmp, home)
}

fn mapped(dir: &str, from: &str, to: &str) -> HomeMapping {
    HomeMapping::Mapped {
        dir: dir.to_string(),
        from: from.to_string(),
        to: to.to_string(),
    }
}

/// AC-M4-06-1 (unit part): for `/home/alt/Dokumente/a.txt` and the user `neu`, the original
/// location (a) is `Dokumente` below the user's home (`/home/neu/Dokumente`, where `a.txt` lands
/// as `/home/neu/Dokumente/a.txt`), and (b) carries the mapping `alt → neu`.
#[test]
fn ac_m4_06_1_other_users_home_is_mapped_to_the_users_home() {
    let HomeMapping::Mapped { dir, from, to } = map_to_home(
        "/home/alt/Dokumente",
        Some("alt"),
        Some(Path::new("/home/neu")),
    ) else {
        panic!("/home/alt/Dokumente is mapped");
    };
    assert_eq!(dir, "/home/neu/Dokumente", "(a) below the user's home");
    assert_eq!(
        Path::new(&dir).join("a.txt"),
        Path::new("/home/neu/Dokumente/a.txt"),
        "(a) where a.txt lands"
    );
    assert_eq!(
        (from.as_str(), to.as_str()),
        ("alt", "neu"),
        "(b) mapping alt → neu"
    );

    let (_tmp, home) = home_neu(&["Dokumente"]);
    let snap = snapshot(&["/home/alt/Dokumente/a.txt"], Some("alt"));
    let original = original_location("/home/alt/Dokumente", &snap, Some(&home));
    assert_eq!(
        original.mapped_dir.as_deref(),
        Some(home.join("Dokumente").to_string_lossy().as_ref()),
        "(a) the suggestion is the folder in the user's home"
    );
    assert!(!original.needs_user_choice, "(a) the folder exists: usable");
    assert_eq!(
        original.original_dir, "/home/alt/Dokumente",
        "(b) the original folder is named"
    );
    assert_eq!(
        original.mapping,
        Some(("alt".to_string(), "neu".to_string())),
        "(b) the suggestion carries alt → neu"
    );
}

/// AC-M4-06-3: a folder outside `/home/<name>/` (`/media/daten/Fotos`) (a) stays as it is.
#[test]
fn ac_m4_06_3_folder_outside_home_stays() {
    let home = Path::new("/home/neu");
    assert_eq!(
        map_to_home("/media/daten/Fotos", Some("alt"), Some(home)),
        HomeMapping::Unchanged,
        "(a) not mapped"
    );
    let snap = snapshot(&["/media/daten/Fotos"], Some("alt"));
    let original = original_location("/media/daten/Fotos", &snap, Some(home));
    assert_eq!(
        original.mapped_dir.as_deref(),
        Some("/media/daten/Fotos"),
        "(a) the original location is the folder itself"
    );
    assert_eq!(original.mapping, None, "(a) no mapping is shown");
}

/// AC-M4-06-4 (unit part): `/home/alt/Projekte` of user `alt`, user `neu` without `Projekte`:
/// (a) the original location needs a chosen folder, (b) checking it never creates
/// `/home/neu/Projekte`, and (d) the check of that target reports `missing_mapped_dir`.
#[test]
fn ac_m4_06_4_missing_mapped_folder_needs_a_chosen_folder() {
    let (_tmp, home) = home_neu(&[]);
    let snap = snapshot(&["/home/alt/Projekte"], Some("alt"));
    let original = original_location("/home/alt/Projekte", &snap, Some(&home));
    let projekte = home.join("Projekte");
    assert!(original.needs_user_choice, "(a) a folder has to be chosen");
    assert_eq!(
        original.mapped_dir.as_deref(),
        Some(projekte.to_string_lossy().as_ref()),
        "(a) the missing folder is named"
    );
    let check = check_target(
        &crate::restore::RestoreTarget::Original {
            dir: projekte.to_string_lossy().into_owned(),
        },
        &[],
    );
    assert_eq!(
        check.code,
        kestic_i18n::codes::RestoreTargetCode::MissingMappedDir,
        "(d) the check reports the missing folder"
    );
    assert!(
        std::fs::symlink_metadata(&projekte).is_err(),
        "(b) Projekte is not created"
    );
}

/// AC-M4-06-5: with the home `/var/home/neu`, `/home/alt/Dokumente` (a) becomes
/// `/var/home/neu/Dokumente`, not `/home/neu/…`.
#[test]
fn ac_m4_06_5_mapping_uses_the_real_home_folder() {
    assert_eq!(
        map_to_home(
            "/home/alt/Dokumente",
            Some("alt"),
            Some(Path::new("/var/home/neu"))
        ),
        mapped("/var/home/neu/Dokumente", "alt", "neu"),
        "(a)"
    );
}

/// AC-M4-06-6: paths below `/home/alt/` in a snapshot whose `username` is not `alt`: the
/// suggestion (a) has `needs_user_choice` and (b) no `mapped_dir`. The old name comes from the
/// selected paths and is checked against `snapshot.username`.
#[test]
fn ac_m4_06_6_other_snapshot_user_needs_a_chosen_folder() {
    let (_tmp, home) = home_neu(&["Dokumente"]);
    for user in [Some("root"), Some("altx"), None] {
        let snap = snapshot(&["/home/alt/Dokumente"], user);
        let original = original_location("/home/alt/Dokumente/sub", &snap, Some(&home));
        assert!(original.needs_user_choice, "(a) username {user:?}");
        assert_eq!(original.mapped_dir, None, "(b) username {user:?}");
        assert_eq!(original.mapping, None, "(b) username {user:?}: no mapping");
    }
}

/// AC-M4-06-7: `/home/alt/../neu/x`, `/home/alt/..`, `/home/altx/a.txt` and `/home/alt` (a) are
/// never mapped outside the user's home, and (b) `/home/altx/a.txt` is not mapped as a path of
/// `alt`.
#[test]
fn ac_m4_06_7_mapping_never_leaves_the_users_home() {
    let home = Path::new("/home/neu");
    let map = |path: &str| map_to_home(path, Some("alt"), Some(home));
    assert_eq!(
        map("/home/alt/../neu/x"),
        HomeMapping::Unmappable,
        "(a) `..` below the old home"
    );
    assert_eq!(
        map("/home/alt/.."),
        HomeMapping::Unmappable,
        "(a) `..` as the last segment"
    );
    assert_eq!(
        map("/home/alt"),
        mapped("/home/neu", "alt", "neu"),
        "(a) the old home itself becomes the user's home"
    );
    assert_eq!(
        map("/home/altx/a.txt"),
        HomeMapping::Unmappable,
        "(b) altx is not alt"
    );
    for path in ["/home/alt/../neu/x", "/home/alt/..", "/home/altx/a.txt"] {
        let snap = snapshot(&[path], Some("alt"));
        let original = original_location(path, &snap, Some(home));
        assert_eq!(original.mapped_dir, None, "(a) {path}: no target");
    }
}

/// M4-S06: a folder in the user's own home stays, also when the snapshot was made by another
/// user (e.g. by root); there is nothing to map.
#[test]
fn m4_s06_own_home_is_not_mapped() {
    let home = Path::new("/home/neu");
    for user in [Some("neu"), Some("root"), None] {
        assert_eq!(
            map_to_home("/home/neu/Dokumente", user, Some(home)),
            HomeMapping::Unchanged,
            "{user:?}"
        );
    }
}
