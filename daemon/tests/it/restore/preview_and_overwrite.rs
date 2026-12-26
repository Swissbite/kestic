// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S05 restore preview, overwrite modes, type conflicts, metadata/links, restic 0.18.0
//! compatibility, large previews, memory limits, and folders-only restores against real restic
//! with temp repositories.

use crate::common::fixtures::{RawSnapshot, backup_dir, big_page, small_tree};
use crate::common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
    run_isolated_test,
};
use crate::common::restore_fixture::{
    RestoreFixture, assert_cancelled_confirmation_leaves_target_unchanged, dry_runs,
    for_each_variant, new_folder, outcomes, real_restores, restore_runs, set_mode, set_mtime,
    tree_contents,
};
use kestic_core::model::RunStatus;
use kestic_core::snapshot::query_list::QueryLimits;
use kestic_daemon::dbus_api::{
    KesticDbusError, PageFilter, RestoreOutcome, RestoreOverwrite, RestoreTarget,
    RestoreTargetCode, SnapshotQueryPage,
};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

/// Consolidated M4-S05 new-folder restores, preview walk, cross-folder selection, empty-folder
/// cleanup, cancelled confirmation, and single-use preview on a shared `small_tree` fixture.
#[test]
fn m4_s05_shared_new_folder_and_preview() {
    run_isolated_test(
        "m4_s05_shared_new_folder_and_preview",
        "KESTIC_M4_S05_SHARED_PREVIEW_INNER",
        |root| {
            for_each_variant(root, "M4R1", small_tree, |fx, v| {
                check_ac_m4_05_2_restore_into_new_folder_writes_identical_file(fx, v);
                check_ac_m4_05_8_only_the_selected_folder_is_restored(fx, v);
                check_ac_m4_05_13_restored_folder_is_created_only_by_start_restore(fx, v);
                check_ac_m4_05_19_selection_matching_nothing_ends_with_warning(fx, v);
                check_ac_m4_05_12_restore_run_carries_its_backup_from_the_start(fx, v);
                check_m4_s05_preview_walks_only_the_selected_entries(fx);
                check_m4_s05_selection_across_folders_previews_its_folders_as_folders(fx, v);
                check_m4_s05_new_folder_is_left_only_with_restored_files(fx);
                four_outcomes(fx);
                assert_cancelled_confirmation_leaves_target_unchanged(fx, v.label);
                // Restores `a.txt` with `RestoreOverwrite::Always`.
                check_m4_s05_preview_counts_for_one_restore(fx);
            });
        },
    );
}

/// AC-M4-05-2: a restore into a new, empty folder (a) writes `a.txt` with identical content
/// there and (b) ends with `ok`.
fn check_ac_m4_05_2_restore_into_new_folder_writes_identical_file(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let target = fx.new_dir("new");
    let run_id = fx
        .start_restore(
            &["a.txt"],
            RestoreTarget::NewFolder {
                dir: target.to_string_lossy().into_owned(),
            },
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    let detail = fx.wait_run(&run_id);
    assert_eq!(
        fs::read_to_string(target.join("a.txt")).expect("a.txt restored"),
        "hello",
        "(a) {}: identical content",
        v.label
    );
    assert_eq!(
        detail.run.status(),
        RunStatus::Ok,
        "(b) {}: {detail:?}",
        v.label
    );
}

/// AC-M4-05-3: a restore to the original location with a differing `a.txt` and the mode left
/// alone (a) uses `never`, (b) leaves `a.txt` unchanged and (c) the preview calls it «not
/// overwritten» (`kept`).
#[test]
fn ac_m4_05_3_original_location_keeps_differing_file_by_default() {
    run_isolated_test(
        "ac_m4_05_3_original_location_keeps_differing_file_by_default",
        "KESTIC_AC_M4_05_3_INNER",
        |root| {
            for_each_variant(root, "M4R3", small_tree, |fx, v| {
                fs::write(fx.src.join("a.txt"), "changed locally").expect("change a.txt");
                let (preview_id, preview) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::default());
                assert_eq!(
                    outcomes(&preview).get("a.txt"),
                    Some(&RestoreOutcome::Kept),
                    "(c) {}: {preview:?}",
                    v.label
                );
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        fx.original(),
                        RestoreOverwrite::default(),
                        Some(&preview_id),
                    )
                    .expect("StartRestore");
                let detail = fx.wait_run(&run_id);
                let args = &detail.run.commands().last().expect("restore command").args;
                let mode = args
                    .iter()
                    .position(|a| a == "--overwrite")
                    .and_then(|i| args.get(i + 1));
                assert_eq!(
                    mode.map(String::as_str),
                    Some("never"),
                    "(a) {}: {args:?}",
                    v.label
                );
                // AC-M4-05-17 (c): at the original location `--target` is the common folder.
                let target = args
                    .iter()
                    .position(|a| a == "--target")
                    .and_then(|i| args.get(i + 1));
                let src = fs::canonicalize(&fx.src).expect("canonical src");
                assert_eq!(
                    target.map(String::as_str),
                    Some(src.to_string_lossy().as_ref()),
                    "AC-M4-05-17 (c) {}: {args:?}",
                    v.label
                );
                assert_eq!(
                    fs::read_to_string(fx.src.join("a.txt")).expect("read a.txt"),
                    "changed locally",
                    "(b) {}: a.txt unchanged",
                    v.label
                );
            });
        },
    );
}

/// AC-M4-05-8: with only `docs/` selected, (a) only files below `docs/` are written.
fn check_ac_m4_05_8_only_the_selected_folder_is_restored(fx: &RestoreFixture, v: &ResticVariant) {
    let target = fx.new_dir("docs-only");
    let run_id = fx
        .start_restore(
            &["docs"],
            RestoreTarget::NewFolder {
                dir: target.to_string_lossy().into_owned(),
            },
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&target)
            .expect("target metadata")
            .permissions()
            .mode();
        assert_eq!(
            mode & 0o077,
            0,
            "{}: new restore folder must be private (0o700), got {mode:o}",
            v.label
        );
    }
    let written: Vec<String> = tree_contents(&target).into_keys().collect();
    assert_eq!(
        written,
        vec!["docs/deep/y.txt".to_string(), "docs/x.txt".to_string()],
        "(a) {}: only the files of docs/, preserving docs/",
        v.label
    );
}

/// The local tree for AC-M4-05-4: in the snapshot `a.txt`, `b.bin`, `docs/x.txt` and
/// `docs/deep/y.txt`; afterwards locally `a.txt` older and different (overwritten with
/// `if-newer`), `docs/deep/y.txt` newer and different (kept), `b.bin` as backed up (unchanged)
/// and `docs/x.txt` gone (new).
fn four_outcomes(fx: &RestoreFixture) {
    fs::write(fx.src.join("a.txt"), "older local").expect("write a.txt");
    set_mtime(&fx.src.join("a.txt"), 1_000_000);
    fs::write(fx.src.join("docs/deep/y.txt"), "newer local").expect("write y.txt");
    set_mtime(&fx.src.join("docs/deep/y.txt"), 4_000_000_000);
    fs::remove_file(fx.src.join("docs/x.txt")).expect("remove x.txt");
}

/// AC-M4-05-4: at the original location (a) `restore --dry-run` runs first, (b) the preview
/// counts and lists every file in one of the four outcomes, (c) nothing is written before
/// `StartRestore`, and (d) a second dry run with `--overwrite always` separates «not
/// overwritten» from «unchanged» only when the mode is not `always`.
#[test]
fn ac_m4_05_4_preview_dry_runs_first_and_lists_four_outcomes() {
    run_isolated_test(
        "ac_m4_05_4_preview_dry_runs_first_and_lists_four_outcomes",
        "KESTIC_AC_M4_05_4_INNER",
        |root| {
            for_each_variant(root, "M4R4", small_tree, |fx, v| {
                four_outcomes(fx);
                let before = tree_contents(&fx.src);
                let (id, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::IfNewer);
                assert!(
                    !dry_runs(fx).is_empty() && fx.restore_calls().len() == dry_runs(fx).len(),
                    "(a) {}: only dry runs before the start: {:?}",
                    v.label,
                    fx.restore_calls()
                );
                let o = outcomes(&p);
                assert_eq!(
                    o.get("x.txt"),
                    Some(&RestoreOutcome::New),
                    "(b) {}",
                    v.label
                );
                assert_eq!(
                    o.get("a.txt"),
                    Some(&RestoreOutcome::Overwritten),
                    "(b) {}",
                    v.label
                );
                assert_eq!(
                    o.get("y.txt"),
                    Some(&RestoreOutcome::Kept),
                    "(b) {}",
                    v.label
                );
                assert_eq!(
                    o.get("b.bin"),
                    Some(&RestoreOutcome::Identical),
                    "(b) {}",
                    v.label
                );
                assert_eq!(
                    (
                        p.new_files,
                        p.overwritten_files,
                        p.kept_files,
                        p.identical_files
                    ),
                    (1, 1, 1, 1),
                    "(b) {}: counts",
                    v.label
                );
                assert_eq!(tree_contents(&fx.src), before, "(c) {}: unchanged", v.label);
                let run_id = fx
                    .start_restore(&[], fx.original(), RestoreOverwrite::IfNewer, Some(&id))
                    .expect("StartRestore");
                assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
                assert_eq!(
                    fs::read_to_string(fx.src.join("a.txt")).expect("a.txt"),
                    "hello",
                    "(c) {}: written after the start",
                    v.label
                );
                let calls = dry_runs(fx);
                assert_eq!(calls.len(), 2, "(d) {}: two dry runs: {calls:?}", v.label);
                assert!(
                    calls.iter().any(|c| c.contains("--overwrite always")),
                    "(d) {}: second dry run with always: {calls:?}",
                    v.label
                );
                let seen = dry_runs(fx).len();
                fx.preview(&[], Some(fx.original()), RestoreOverwrite::Always);
                assert_eq!(
                    dry_runs(fx).len() - seen,
                    1,
                    "(d) {}: one dry run with always",
                    v.label
                );
            });
        },
    );
}

/// Restores `a.txt` with `restic restore --overwrite <mode>` directly into `target`.
fn restic_restore(fx: &RestoreFixture, target: &Path, mode: &str) {
    let out = std::process::Command::new(&fx.rig.variant.bin)
        .arg("-r")
        .arg(&fx.repo)
        .args(["restore", "--no-cache"])
        .arg(format!("{}:{}", fx.snapshot_id, fx.path("")))
        .arg("--target")
        .arg(target)
        .args(["--overwrite", mode, "--include=/a.txt"])
        .env("RESTIC_PASSWORD", &fx.password)
        .output()
        .expect("run restic restore");
    assert!(out.status.success(), "restic restore --overwrite {mode}");
}

/// AC-M4-05-5: at the original location with an older, a newer and a changed `a.txt`,
/// restoring with `if-newer`, `if-changed` and `always` (a) gives the result of
/// `restic restore --overwrite <mode>`.
#[test]
fn ac_m4_05_5_modes_match_restic_overwrite() {
    run_isolated_test(
        "ac_m4_05_5_modes_match_restic_overwrite",
        "KESTIC_AC_M4_05_5_INNER",
        |root| {
            for_each_variant(root, "M4R5", small_tree, |fx, v| {
                for (mode, arg, mtime) in [
                    (RestoreOverwrite::IfNewer, "if-newer", 1_000_000),
                    (RestoreOverwrite::IfNewer, "if-newer", 4_000_000_000),
                    (RestoreOverwrite::IfChanged, "if-changed", 4_000_000_000),
                    (RestoreOverwrite::Always, "always", 4_000_000_000),
                ] {
                    let reference = fx.new_dir(&format!("ref-{arg}-{mtime}"));
                    fs::create_dir_all(&reference).expect("mkdir reference");
                    for dir in [&fx.src, &reference] {
                        fs::write(dir.join("a.txt"), "local").expect("write a.txt");
                        set_mtime(&dir.join("a.txt"), mtime);
                    }
                    restic_restore(fx, &reference, arg);
                    let (id, _) = fx.preview(&["a.txt"], Some(fx.original()), mode);
                    let run_id = fx
                        .start_restore(&["a.txt"], fx.original(), mode, Some(&id))
                        .expect("StartRestore");
                    assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
                    assert_eq!(
                        fs::read_to_string(fx.src.join("a.txt")).expect("a.txt"),
                        fs::read_to_string(reference.join("a.txt")).expect("reference"),
                        "(a) {}: {arg} with local mtime {mtime}",
                        v.label
                    );
                }
            });
        },
    );
}

/// AC-M4-05-14: at the original location, `StartRestore` without `preview_id`, with the preview
/// of other parameters, with an unfinished preview or with one older than 10 minutes by the
/// clock (a) fails with `PreviewRequired`, (b) starts no restic process and (c) creates no run;
/// with a matching, finished, fresh preview (d) the run starts.
#[test]
fn ac_m4_05_14_restore_without_fitting_fresh_preview_is_refused() {
    run_isolated_test(
        "ac_m4_05_14_restore_without_fitting_fresh_preview_is_refused",
        "KESTIC_AC_M4_05_14_INNER",
        |root| {
            for_each_variant(root, "M4R14", small_tree, |fx, v| {
                fs::write(fx.src.join("a.txt"), "local").expect("write a.txt");
                let (never_id, _) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
                fx.rig.wrapper.hold("restore");
                let running_id =
                    fx.start_preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
                fx.rig
                    .wrapper
                    .wait_for('S', "restore", 3, std::time::Duration::from_secs(30));
                let refused = |preview: Option<&str>, case: &str| {
                    let started = fx.rig.wrapper.started_repo_count();
                    let runs = restore_runs(fx);
                    let err = fx
                        .start_restore(&["a.txt"], fx.original(), RestoreOverwrite::Always, preview)
                        .expect_err("StartRestore must be refused");
                    assert_eq!(
                        err.code(),
                        kestic_i18n::codes::ServiceErrorCode::PreviewRequired,
                        "(a) {}: {case}",
                        v.label
                    );
                    assert_eq!(
                        fx.rig.wrapper.started_repo_count(),
                        started,
                        "(b) {}: {case}: no restic process",
                        v.label
                    );
                    assert_eq!(restore_runs(fx), runs, "(c) {}: {case}: no run", v.label);
                };
                refused(None, "without preview");
                refused(Some(&never_id), "other mode");
                refused(Some(&running_id), "unfinished");
                fx.rig.wrapper.release("restore");
                let (whole_id, _) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Always);
                refused(Some(&whole_id), "other selection");
                let second = backup_dir(
                    &v.bin,
                    &fx.repo,
                    &fx.password,
                    &fx.src,
                    &RawSnapshot {
                        tag: &format!("kestic:{}", fx.backup.id),
                        time: "2026-11-15 13:00:00",
                        host: "laptop",
                    },
                );
                let other_snapshot = fx
                    .rig
                    .daemon
                    .client
                    .start_snapshot_query(
                        &kestic_daemon::dbus_api::SnapshotQueryRequest::restore_preview(
                            fx.dest.id.as_str(),
                            &second,
                            &[fx.path("a.txt")],
                            Some(fx.original()),
                            RestoreOverwrite::Always,
                        ),
                    )
                    .expect("preview of the second snapshot");
                fx.preview_page(&other_snapshot, &big_page());
                refused(Some(&other_snapshot), "other snapshot");
                let (fresh_id, _) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
                fx.rig.clock.advance(std::time::Duration::from_mins(11));
                refused(Some(&fresh_id), "older than 10 minutes");
                // A preview of a folder that was empty ran no dry run; it does not count once
                // the folder has content.
                let folder = fx.new_dir("filled-later");
                fs::create_dir_all(&folder).expect("mkdir folder");
                let (empty_id, _) = fx.preview(
                    &["a.txt"],
                    Some(new_folder(&folder)),
                    RestoreOverwrite::Always,
                );
                fs::write(folder.join("a.txt"), "local").expect("fill folder");
                let started = fx.rig.wrapper.started_repo_count();
                let runs = restore_runs(fx);
                let err = fx
                    .start_restore(
                        &["a.txt"],
                        new_folder(&folder),
                        RestoreOverwrite::Always,
                        Some(&empty_id),
                    )
                    .expect_err("a preview without dry run must not count");
                assert_eq!(
                    err.code(),
                    kestic_i18n::codes::ServiceErrorCode::PreviewRequired,
                    "(a) {}: preview without dry run",
                    v.label
                );
                assert_eq!(
                    fx.rig.wrapper.started_repo_count(),
                    started,
                    "(b) {}",
                    v.label
                );
                assert_eq!(restore_runs(fx), runs, "(c) {}", v.label);
                let (other_target, _) = fx.preview(
                    &["a.txt"],
                    Some(new_folder(&folder)),
                    RestoreOverwrite::Always,
                );
                refused(Some(&other_target), "other target");
                let (ok_id, _) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        fx.original(),
                        RestoreOverwrite::Always,
                        Some(&ok_id),
                    )
                    .expect("(d) StartRestore with a fitting preview");
                assert_eq!(
                    fx.wait_run(&run_id).run.status(),
                    RunStatus::Ok,
                    "(d) {}",
                    v.label
                );
            });
        },
    );
}

/// A folder with a file and a second hard link to it, and a symbolic link to `a.txt`.
fn linked_tree(work: &Path) -> std::path::PathBuf {
    let src = small_tree(work);
    fs::hard_link(src.join("a.txt"), src.join("hard.txt")).expect("hard link");
    symlink("a.txt", src.join("link")).expect("symlink");
    src
}

/// AC-M4-05-16: a preview with dry run of a snapshot of another uid (a) has the note
/// `ownership_not_restored`, one of the user's own uid (b) has not; a file with further hard
/// links that the preview counts as overwritten (c) gives `hard_links_affected`, without
/// overwriting (d) not; (e) a symbolic link in the snapshot is restored as a link.
#[test]
fn ac_m4_05_16_notes_for_owner_hard_links_and_symlinks() {
    run_isolated_test(
        "ac_m4_05_16_notes_for_owner_hard_links_and_symlinks",
        "KESTIC_AC_M4_05_16_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let mut fx = RestoreFixture::start(root, &variant, "M4R16", linked_tree, |_| {});
                let v = &variant;
                fs::write(fx.src.join("a.txt"), "changed").expect("change a.txt");
                let (_, own) = fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
                assert!(
                    !own.notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::OwnershipNotRestored),
                    "(b) {}: {:?}",
                    v.label,
                    own.notes
                );
                assert!(
                    !own.notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::HardLinksAffected),
                    "(d) {}: nothing overwritten: {:?}",
                    v.label,
                    own.notes
                );
                let (_, always) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
                assert!(
                    always
                        .notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::HardLinksAffected),
                    "(c) {}: {:?}",
                    v.label,
                    always.notes
                );
                // Linked in the snapshot only: the second name is gone at the target and
                // restored with the first.
                fs::remove_file(fx.src.join("hard.txt")).expect("unlink hard.txt");
                let (_, in_snapshot) = fx.preview(
                    &["a.txt", "hard.txt"],
                    Some(fx.original()),
                    RestoreOverwrite::Always,
                );
                assert!(
                    in_snapshot
                        .notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::HardLinksAffected),
                    "(c) {}: linked in the snapshot: {:?}",
                    v.label,
                    in_snapshot.notes
                );
                // Linked at the target only: b.bin has one name in the snapshot.
                let outside = fx.new_dir("outside-link");
                fs::create_dir_all(outside.parent().expect("parent")).expect("mkdir");
                fs::hard_link(fx.src.join("b.bin"), &outside).expect("link b.bin");
                fs::write(fx.src.join("b.bin"), "changed").expect("change b.bin");
                let (_, at_target) =
                    fx.preview(&["b.bin"], Some(fx.original()), RestoreOverwrite::Always);
                assert!(
                    at_target
                        .notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::HardLinksAffected),
                    "(c) {}: linked at the target: {:?}",
                    v.label,
                    at_target.notes
                );
                fx.snapshot_id = kestic_test_support::repo_template::set_snapshot_owner(
                    &v.bin,
                    &fx.repo,
                    &fx.password,
                    &fx.snapshot_id,
                    (4242, "someone"),
                );
                let (_, foreign) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
                assert!(
                    foreign
                        .notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::OwnershipNotRestored),
                    "(a) {}: {:?}",
                    v.label,
                    foreign.notes
                );
                // A snapshot made by root: restic leaves `uid` out.
                fx.snapshot_id = kestic_test_support::repo_template::set_snapshot_owner(
                    &v.bin,
                    &fx.repo,
                    &fx.password,
                    &fx.snapshot_id,
                    (0, "root"),
                );
                let (_, by_root) =
                    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
                assert!(
                    by_root
                        .notes
                        .contains(&kestic_daemon::dbus_api::RestoreNoteCode::OwnershipNotRestored),
                    "(a) {}: snapshot of root: {:?}",
                    v.label,
                    by_root.notes
                );
                let target = fx.new_dir("links");
                let run_id = fx
                    .start_restore(
                        &["link"],
                        new_folder(&target),
                        RestoreOverwrite::Never,
                        None,
                    )
                    .expect("StartRestore");
                assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
                let meta = fs::symlink_metadata(target.join("link")).expect("link restored");
                assert!(
                    meta.file_type().is_symlink(),
                    "(e) {}: still a link",
                    v.label
                );
                assert_eq!(
                    fs::read_link(target.join("link")).expect("read link"),
                    Path::new("a.txt"),
                    "(e) {}: same target",
                    v.label
                );
                fx.rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-19: a restore whose selection matches nothing (restic: exit 0 without numbers)
/// (a) ends with `Warnung` («Nothing restored») and (b) never with `ok`.
fn check_ac_m4_05_19_selection_matching_nothing_ends_with_warning(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let run_id = fx
        .start_restore(
            &["gone-1.txt", "gone-2.txt"],
            new_folder(&fx.new_dir("nothing")),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    let detail = fx.wait_run(&run_id);
    assert_eq!(
        detail.run.status(),
        RunStatus::Warning,
        "(a) {}: {detail:?}",
        v.label
    );
    assert_eq!(
        detail.run.summary_message(),
        Some("Nothing restored"),
        "(a) {}",
        v.label
    );
    assert_ne!(detail.run.status(), RunStatus::Ok, "(b) {}", v.label);
}

/// AC-M4-05-22 (integration part): with restic 0.18.0 (a) a restore runs without block,
/// warning or download request.
#[test]
fn ac_m4_05_22_restore_runs_with_restic_0_18_0() {
    run_isolated_test(
        "ac_m4_05_22_restore_runs_with_restic_0_18_0",
        "KESTIC_AC_M4_05_22_INNER",
        |root| {
            let variant = restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M4-05-22"))
                .into_iter()
                .find(|v| v.label.contains("0.18.0"))
                .expect("restic 0.18.0 variant");
            let fx = RestoreFixture::start(root, &variant, "M4R22", small_tree, |_| {});
            let state = fx.rig.daemon.client.get_state().expect("GetState");
            assert!(
                state.blocking.is_none(),
                "(a) no block: {:?}",
                state.blocking
            );
            assert!(state.restic_status.valid, "(a) restic usable");
            assert_eq!(
                state.restic_status.version.as_deref(),
                Some("0.18.0"),
                "(a) the 0.18.0 binary is used"
            );
            let target = fx.new_dir("old-restic");
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&target),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Ok, "(a) {detail:?}");
            assert!(target.join("a.txt").is_file(), "(a) restored");
            fx.rig.daemon.stop();
        },
    );
}

/// 600 files that are new at the original location, 300 that differ (overwritten with
/// `always`) and 100 identical ones.
fn thousand_tree(work: &Path) -> std::path::PathBuf {
    let src = work.join("thousand");
    fs::create_dir_all(&src).expect("mkdir thousand");
    for i in 0..1000 {
        fs::write(src.join(format!("f{i:04}.txt")), format!("file {i}")).expect("write");
    }
    src
}

/// AC-M4-05-23: a preview at the original location with 600 new, 300 overwritten and 100
/// unchanged files, filtered by «overwritten», (a) reaches all 300 page by page, (b) has
/// `matched` 300 and (c) keeps the four counts exact.
#[test]
fn ac_m4_05_23_large_preview_filters_page_by_page_with_exact_counts() {
    run_isolated_test(
        "ac_m4_05_23_large_preview_filters_page_by_page_with_exact_counts",
        "KESTIC_AC_M4_05_23_INNER",
        |root| {
            for_each_variant(root, "M4R23", thousand_tree, |fx, v| {
                for i in 0..600 {
                    fs::remove_file(fx.src.join(format!("f{i:04}.txt"))).expect("remove");
                }
                for i in 600..900 {
                    fs::write(fx.src.join(format!("f{i:04}.txt")), "changed").expect("change");
                }
                let id = fx.start_preview(&[], Some(fx.original()), RestoreOverwrite::Always);
                let mut seen = std::collections::BTreeSet::new();
                let mut offset = 0;
                let p = loop {
                    let page = SnapshotQueryPage {
                        offset,
                        limit: 100,
                        filter: PageFilter {
                            text: String::new(),
                            kinds: vec!["overwritten".to_string()],
                        },
                    };
                    let p = fx.preview_page(&id, &page);
                    if p.entries.items.is_empty() {
                        break p;
                    }
                    for e in &p.entries.items {
                        assert_eq!(e.outcome, RestoreOutcome::Overwritten, "{}", v.label);
                        seen.insert(e.path.clone());
                    }
                    offset += p.entries.items.len() as u64;
                };
                assert_eq!(seen.len(), 300, "(a) {}: all 300 reachable", v.label);
                assert_eq!(p.entries.matched, 300, "(b) {}", v.label);
                assert_eq!(
                    (
                        p.new_files,
                        p.overwritten_files,
                        p.kept_files,
                        p.identical_files
                    ),
                    (600, 300, 0, 100),
                    "(c) {}: exact counts",
                    v.label
                );
                assert_eq!(p.entries.total, 1000, "(c) {}: total", v.label);
            });
        },
    );
}

/// AC-M4-05-13 (integration part, temp home): the preview suggests
/// `~/Restored/<backup> <snapshot time>` and (e) the daemon creates `~/Restored` only with
/// «Restore Now» (`StartRestore`).
fn check_ac_m4_05_13_restored_folder_is_created_only_by_start_restore(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let parent = home.join("Restored");
    let (_, p) = fx.preview(&["a.txt"], None, RestoreOverwrite::Never);
    assert_eq!(
        Path::new(&p.suggestion.new_folder),
        parent.join("Home 2026-11-15 13-00"),
        "(a) {}: name from backup and local snapshot time",
        v.label
    );
    assert!(
        !parent.exists(),
        "(e) {}: not created by the preview",
        v.label
    );
    let run_id = fx
        .start_restore(
            &["a.txt"],
            p.target.target.clone(),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
    assert!(
        Path::new(&p.suggestion.new_folder).join("a.txt").is_file(),
        "(e) {}: created by StartRestore",
        v.label
    );
    fs::remove_dir_all(&parent).expect("clean up for the next check");
}

/// AC-M4-05-12 (on the daemon): a restore from a snapshot with `kestic:b1`, started with the
/// dialog's preview, (c) carries `b1` from its creation on and (d) shows in the runs of `b1`
/// and of the destination.
fn check_ac_m4_05_12_restore_run_carries_its_backup_from_the_start(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    fx.rig.wrapper.hold("restore");
    let (id, p) = fx.preview(&["a.txt"], None, RestoreOverwrite::Never);
    let run_id = fx
        .start_restore(
            &["a.txt"],
            p.target.target,
            RestoreOverwrite::Never,
            Some(&id),
        )
        .expect("StartRestore");
    let first = fx
        .rig
        .daemon
        .client
        .get_run_detail(&run_id)
        .expect("detail");
    assert_eq!(
        first.run.backup_id(),
        Some(&fx.backup.id),
        "(c) {}: backup from the start",
        v.label
    );
    fx.rig.wrapper.release("restore");
    assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
    let state = fx.rig.daemon.client.get_state().expect("GetState");
    let of_backup = state
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(&fx.backup.id))
        .any(|r| r.id().as_str() == run_id);
    let of_dest = state
        .recent_runs
        .iter()
        .filter(|r| r.destination_id() == &fx.dest.id)
        .any(|r| r.id().as_str() == run_id);
    assert!(of_backup, "(d) {}: in the runs of the backup", v.label);
    assert!(of_dest, "(d) {}: in the runs of the destination", v.label);
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let restored = home.join("Restored");
    if restored.exists() {
        fs::remove_dir_all(&restored).expect("clean up ~/Restored");
    }
}

/// Consolidated M4-S05 type-conflict previews (`empty`, `docs`, `a.txt` are disjoint) on a
/// shared `small_tree` fixture.
#[test]
fn m4_s05_shared_type_conflict_previews() {
    run_isolated_test(
        "m4_s05_shared_type_conflict_previews",
        "KESTIC_M4_S05_SHARED_3_INNER",
        |root| {
            for_each_variant(root, "M4R3S", small_tree, |fx, v| {
                check_m4_s05_folder_replacing_a_file_counts_as_overwritten(fx, v);
                check_m4_s05_symlink_replaced_by_folder_counts_as_overwritten(fx, v);
                check_m4_s05_file_over_a_folder_with_content_is_refused(fx, v);
            });
        },
    );
}

/// With `never`, restic still puts a folder of the snapshot in place of a file at the target;
/// the preview counts that file as overwritten instead of reporting nothing.
fn check_m4_s05_folder_replacing_a_file_counts_as_overwritten(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    fs::remove_dir(fx.src.join("empty")).expect("remove empty folder");
    fs::write(fx.src.join("empty"), "precious").expect("file in its place");
    let (_, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
    assert_eq!(
        outcomes(&p).get("empty"),
        Some(&RestoreOutcome::Overwritten),
        "{}: the file is replaced: {p:?}",
        v.label
    );
    assert!(p.overwritten_files >= 1, "{}: counted", v.label);
    assert!(
        !p.notes
            .contains(&kestic_daemon::dbus_api::RestoreNoteCode::NothingSelectedMatches),
        "{}: something matches",
        v.label
    );
}

/// A symbolic link at the target where the snapshot has a folder is replaced by a real folder,
/// also with `never`: the preview counts it as overwritten, adds the note `symlink_in_target`,
/// and does not judge the files behind the link.
fn check_m4_s05_symlink_replaced_by_folder_counts_as_overwritten(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let elsewhere = fx.new_dir("elsewhere");
    fs::create_dir_all(&elsewhere).expect("mkdir elsewhere");
    fs::write(elsewhere.join("x.txt"), "x").expect("same content behind the link");
    fs::remove_dir_all(fx.src.join("docs")).expect("remove docs");
    symlink(&elsewhere, fx.src.join("docs")).expect("symlink");
    let (_, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
    let o = outcomes(&p);
    assert_eq!(
        o.get("docs"),
        Some(&RestoreOutcome::Overwritten),
        "{}: {p:?}",
        v.label
    );
    assert_eq!(
        o.get("x.txt"),
        Some(&RestoreOutcome::New),
        "{}: not judged through the link",
        v.label
    );
    assert!(
        p.notes
            .contains(&kestic_daemon::dbus_api::RestoreNoteCode::SymlinkInTarget),
        "{}: note",
        v.label
    );
}

/// A folder with content in the snapshot where the target has a file: the dry run of «Never»
/// cannot look below the file, but the preview still ends and counts the file as overwritten
/// and the entries below as new.
#[test]
fn m4_s05_folder_with_content_over_a_file_previews() {
    run_isolated_test(
        "m4_s05_folder_with_content_over_a_file_previews",
        "KESTIC_M4_S05_DIR_OVER_FILE_INNER",
        |root| {
            for_each_variant(root, "M4RD", small_tree, |fx, v| {
                fs::remove_dir_all(fx.src.join("docs")).expect("remove docs");
                fs::write(fx.src.join("docs"), "a file now").expect("file in its place");
                for mode in [RestoreOverwrite::Never, RestoreOverwrite::IfNewer] {
                    let (_, p) = fx.preview(&[], Some(fx.original()), mode);
                    let o = outcomes(&p);
                    assert_eq!(
                        o.get("docs"),
                        Some(&RestoreOutcome::Overwritten),
                        "{} {mode:?}",
                        v.label
                    );
                    assert_eq!(
                        o.get("x.txt"),
                        Some(&RestoreOutcome::New),
                        "{} {mode:?}",
                        v.label
                    );
                }
            });
        },
    );
}

/// A folder with content at the target where the snapshot has a file: where restic would write
/// the file (`always`, `if-changed`) the run fails and gives the folder the file's mode, so
/// (a) the preview refuses the target; with `never` restic leaves the folder alone, so (b) the
/// preview counts the file as kept and (c) the restore ends `ok` with (d) the folder, its mode
/// and its content unchanged.
fn check_m4_s05_file_over_a_folder_with_content_is_refused(fx: &RestoreFixture, v: &ResticVariant) {
    use std::os::unix::fs::PermissionsExt;
    fs::remove_file(fx.src.join("a.txt")).expect("remove a.txt");
    fs::create_dir_all(fx.src.join("a.txt/inner")).expect("folder in its place");
    fs::write(fx.src.join("a.txt/inner/f"), "keep").expect("content");
    let mode = || {
        fs::metadata(fx.src.join("a.txt"))
            .expect("folder")
            .permissions()
            .mode()
    };
    let before = mode();
    for overwrite in [RestoreOverwrite::Always, RestoreOverwrite::IfChanged] {
        let id = fx.start_preview(&["a.txt"], Some(fx.original()), overwrite);
        let st = fx.wait_query(&id, &big_page());
        assert_eq!(
            st.state, "error",
            "(a) {} {overwrite:?}: refused: {st:?}",
            v.label
        );
    }
    let (id, p) = fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
    assert_eq!(
        outcomes(&p).get("a.txt"),
        Some(&RestoreOutcome::Kept),
        "(b) {}",
        v.label
    );
    let run_id = fx
        .start_restore(
            &["a.txt"],
            fx.original(),
            RestoreOverwrite::Never,
            Some(&id),
        )
        .expect("StartRestore");
    let detail = fx.wait_run(&run_id);
    assert_eq!(
        detail.run.status(),
        RunStatus::Ok,
        "(c) {}: {detail:?}",
        v.label
    );
    assert_eq!(mode(), before, "(d) {}: the folder keeps its mode", v.label);
    assert_eq!(
        fs::read_to_string(fx.src.join("a.txt/inner/f")).expect("content"),
        "keep",
        "(d) {}: content kept",
        v.label
    );
}

/// AC-M4-05-16: a preview where (f) a folder of the snapshot already exists at the target has
/// the note `folder_metadata_reset` (restic sets the folder's mode from the snapshot, even with
/// `never`), and one where (g) no folder of the snapshot exists there has not.
#[test]
fn ac_m4_05_16_existing_folders_get_the_snapshot_metadata() {
    run_isolated_test(
        "ac_m4_05_16_existing_folders_get_the_snapshot_metadata",
        "KESTIC_AC_M4_05_16_FOLDERS_INNER",
        |root| {
            use kestic_daemon::dbus_api::RestoreNoteCode;
            use std::os::unix::fs::PermissionsExt;
            for_each_variant(root, "M4RM", small_tree, |fx, v| {
                let docs = fx.src.join("docs");
                set_mode(&docs, 0o700);
                let (_, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
                assert!(
                    p.notes.contains(&RestoreNoteCode::FolderMetadataReset),
                    "(f) {}: {:?}",
                    v.label,
                    p.notes
                );
                let (id, _) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
                let run_id = fx
                    .start_restore(&[], fx.original(), RestoreOverwrite::Never, Some(&id))
                    .expect("StartRestore");
                fx.wait_run(&run_id);
                assert_ne!(
                    fs::metadata(&docs).expect("docs").permissions().mode() & 0o777,
                    0o700,
                    "(f) {}: restic set the folder's mode from the snapshot",
                    v.label
                );

                let other = fx.new_dir("only-a-file");
                fs::create_dir_all(&other).expect("mkdir");
                fs::write(other.join("other.txt"), "x").expect("write other");
                let (_, p) = fx.preview(&[], Some(new_folder(&other)), RestoreOverwrite::Never);
                assert_eq!(
                    p.target.check.code,
                    RestoreTargetCode::ExistsNotEmpty,
                    "(g) {}",
                    v.label
                );
                assert!(
                    !p.notes.contains(&RestoreNoteCode::FolderMetadataReset),
                    "(g) {}: {:?}",
                    v.label,
                    p.notes
                );
            });
        },
    );
}

/// The walk of a preview reads only the selected entries: the recursive `restic ls` names
/// (a) the one selected file and (b) both selected entries of a selection of two, never their
/// common folder, and (c) the whole folder only when nothing is selected.
fn check_m4_s05_preview_walks_only_the_selected_entries(fx: &RestoreFixture) {
    let walks = || -> Vec<String> {
        fx.rig
            .wrapper
            .of('S', "ls")
            .into_iter()
            .map(|e| e.detail)
            .filter(|d| d.contains("--recursive"))
            .collect()
    };
    let walked = |before: usize| -> Vec<String> {
        let all = walks();
        assert_eq!(all.len(), before + 1, "one walk per preview: {all:?}");
        all[before]
            .split(' ')
            .skip_while(|a| *a != fx.snapshot_id)
            .skip(1)
            .map(str::to_string)
            .collect()
    };
    let before = walks().len();
    fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
    assert_eq!(walked(before), vec![fx.path("a.txt")], "(a)");
    let before = walks().len();
    fx.preview(
        &["a.txt", "docs"],
        Some(fx.original()),
        RestoreOverwrite::Never,
    );
    assert_eq!(
        walked(before),
        vec![fx.path("a.txt"), fx.path("docs")],
        "(b)"
    );
    let before = walks().len();
    fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
    assert_eq!(walked(before), vec![fx.path("")], "(c)");
}

/// The new folder of a restore is created only after restic was probed and removed again
/// while it is empty: (a) a start that fails at the probe leaves no folder, (b) a cancelled
/// restore and (c) a restore that restores nothing leave no empty folder, (d) neither does the
/// folder holding it (`~/Restored`) that the restore created.
fn check_m4_s05_new_folder_is_left_only_with_restored_files(fx: &RestoreFixture) {
    let probe_failed = fx.new_dir("probe-failed");
    fx.rig.wrapper.fail("version", 1, "restic: broken");
    let refused = fx.start_restore(
        &["a.txt"],
        new_folder(&probe_failed),
        RestoreOverwrite::Never,
        None,
    );
    assert!(refused.is_err(), "(a) {refused:?}");
    assert!(!probe_failed.exists(), "(a) no folder after a failed probe");
    fx.rig.wrapper.clear_fail("version");

    let cancelled = fx.new_dir("cancelled");
    let starts_before = fx.rig.wrapper.of('S', "restore").len();
    fx.rig.wrapper.hold("restore");
    let run_id = fx
        .start_restore(
            &["a.txt"],
            new_folder(&cancelled),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    fx.rig.wrapper.wait_for(
        'S',
        "restore",
        starts_before + 1,
        std::time::Duration::from_secs(30),
    );
    fx.rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
    assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Cancelled);
    fx.rig.wrapper.release("restore");
    assert!(!cancelled.exists(), "(b) no empty folder after a cancel");

    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let holder = home.join("Restored");
    let (_, p) = fx.preview(&["gone-1.txt", "gone-2.txt"], None, RestoreOverwrite::Never);
    let run_id = fx
        .start_restore(
            &["gone-1.txt", "gone-2.txt"],
            p.target.target.clone(),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    let detail = fx.wait_run(&run_id);
    assert_eq!(detail.run.status(), RunStatus::Warning, "(c) {detail:?}");
    assert!(
        !Path::new(&p.suggestion.new_folder).exists(),
        "(c) no empty new folder"
    );
    assert!(!holder.exists(), "(d) no empty ~/Restored");
}

/// The folders `e1` and `e2` without files, and a file `f.txt`.
fn folders_only_tree(work: &Path) -> std::path::PathBuf {
    let src = work.join("src");
    fs::create_dir_all(src.join("e1")).expect("mkdir e1");
    fs::create_dir_all(src.join("e2")).expect("mkdir e2");
    fs::write(src.join("f.txt"), "f").expect("write f.txt");
    src
}

/// A selection of folders without files is not «nothing selected matches»: (a) the preview has
/// no such note, (b) the restore ends `ok` and (c) restic created the folders.
#[test]
fn m4_s05_selection_of_folders_only_is_restored() {
    run_isolated_test(
        "m4_s05_selection_of_folders_only_is_restored",
        "KESTIC_M4_S05_FOLDERS_ONLY_INNER",
        |root| {
            for_each_variant(root, "M4RF", folders_only_tree, |fx, v| {
                let target = fx.new_dir("with-content");
                fs::create_dir_all(&target).expect("mkdir target");
                fs::write(target.join("other.txt"), "other").expect("content");
                let (id, p) = fx.preview(
                    &["e1", "e2"],
                    Some(new_folder(&target)),
                    RestoreOverwrite::Never,
                );
                assert!(
                    !p.notes.contains(
                        &kestic_daemon::dbus_api::RestoreNoteCode::NothingSelectedMatches
                    ),
                    "(a) {}: {:?}",
                    v.label,
                    p.notes
                );
                let run_id = fx
                    .start_restore(
                        &["e1", "e2"],
                        new_folder(&target),
                        RestoreOverwrite::Never,
                        Some(&id),
                    )
                    .expect("StartRestore");
                let detail = fx.wait_run(&run_id);
                assert_eq!(
                    detail.run.status(),
                    RunStatus::Ok,
                    "(b) {}: {detail:?}",
                    v.label
                );
                assert!(
                    target.join("e1").is_dir() && target.join("e2").is_dir(),
                    "(c) {}",
                    v.label
                );
            });
        },
    );
}

/// AC-M4-05-4 (b), AC-M4-05-16 (f) and AC-M4-05-25 for a selection that spans folders (`a.txt`
/// and `docs/deep/y.txt`): restic creates the folders
/// in between, and the preview treats them as folders: at the original location (a) the
/// preview ends without refusing its target, (b) counts the two files only and (c) notes that
/// the existing folders get the snapshot's metadata; into a folder with content (d) both files
/// are new and nothing else is counted.
fn check_m4_s05_selection_across_folders_previews_its_folders_as_folders(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let selection = ["a.txt", "docs/deep/y.txt"];
    let id = fx.start_preview(&selection, Some(fx.original()), RestoreOverwrite::Never);
    let st = fx.wait_query(&id, &big_page());
    assert_eq!(st.state, "done", "(a) {}: {st:?}", v.label);
    let (_, p) = fx.preview(&selection, Some(fx.original()), RestoreOverwrite::Never);
    assert_eq!(p.entries.total, 2, "(b) {}: {:?}", v.label, p.entries.items);
    assert_eq!(p.identical_files, 2, "(b) {}", v.label);
    assert!(
        p.notes
            .contains(&kestic_daemon::dbus_api::RestoreNoteCode::FolderMetadataReset),
        "(c) {}: {:?}",
        v.label,
        p.notes
    );
    let target = fx.new_dir("with-content");
    fs::create_dir_all(&target).expect("mkdir target");
    fs::write(target.join("other.txt"), "other").expect("content");
    let (_, into) = fx.preview(
        &selection,
        Some(new_folder(&target)),
        RestoreOverwrite::Never,
    );
    assert_eq!(
        into.new_files, 2,
        "(d) {}: {:?}",
        v.label, into.entries.items
    );
    assert_eq!(into.entries.total, 2, "(d) {}", v.label);
}

/// A preview counts for one restore: after a restore with it was accepted, (a) a second
/// `StartRestore` with the same preview is refused with `PreviewRequired`, and (b) restic
/// restored once only.
fn check_m4_s05_preview_counts_for_one_restore(fx: &RestoreFixture) {
    let real_before = real_restores(fx);
    let (preview_id, _) = fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
    let run_id = fx
        .start_restore(
            &["a.txt"],
            fx.original(),
            RestoreOverwrite::Always,
            Some(&preview_id),
        )
        .expect("first StartRestore");
    assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
    fs::write(fx.src.join("a.txt"), "edited after the restore").expect("edit a.txt");
    let again = fx.start_restore(
        &["a.txt"],
        fx.original(),
        RestoreOverwrite::Always,
        Some(&preview_id),
    );
    assert!(
        matches!(again, Err(KesticDbusError::PreviewRequired(_))),
        "(a) the used preview is refused: {again:?}"
    );
    assert_eq!(
        real_restores(fx) - real_before,
        1,
        "(b) one restic restore only"
    );
}

/// A preview whose walk of the snapshot would hold more than the memory limit of one query stops
/// there: (a) its list is too large and empty, (b) no dry run runs, and (c) `StartRestore` with
/// it is refused with `PreviewRequired`, since it classified nothing; (d) the same holds for a
/// new folder that already has content.
#[test]
fn m4_s05_preview_over_the_memory_limit_stops() {
    run_isolated_test(
        "m4_s05_preview_over_the_memory_limit_stops",
        "KESTIC_M4_S05_PREVIEW_LIMIT_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RL", thousand_tree, |o| {
                o.query_limits = QueryLimits {
                    per_query_bytes: 20_000,
                    total_bytes: 40_000,
                };
            });
            let (preview_id, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
            assert!(p.entries.too_large, "(a) too large: {:?}", p.entries.total);
            assert!(p.entries.items.is_empty(), "(a) no items");
            assert!(dry_runs(&fx).is_empty(), "(b) {:?}", dry_runs(&fx));
            let refused = fx.start_restore(
                &[],
                fx.original(),
                RestoreOverwrite::Never,
                Some(&preview_id),
            );
            assert!(
                matches!(refused, Err(KesticDbusError::PreviewRequired(_))),
                "(c) {refused:?}"
            );
            let full = fx.new_dir("with-content");
            fs::create_dir_all(&full).expect("mkdir");
            fs::write(full.join("keep.txt"), "keep").expect("content");
            let (full_id, full_preview) =
                fx.preview(&[], Some(new_folder(&full)), RestoreOverwrite::Never);
            assert!(full_preview.entries.too_large, "(d) too large");
            let refused = fx.start_restore(
                &[],
                new_folder(&full),
                RestoreOverwrite::Never,
                Some(&full_id),
            );
            assert!(
                matches!(refused, Err(KesticDbusError::PreviewRequired(_))),
                "(d) {refused:?}"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// A preview whose walk fits the memory limit of one query but whose dry run does not stops
/// at the dry run: (a) its list is too large and nothing is counted, (b) the second dry run
/// does not run, and (c) `StartRestore` with it is refused with `PreviewRequired`.
#[test]
fn m4_s05_preview_stops_when_the_dry_run_exceeds_the_memory_limit() {
    run_isolated_test(
        "m4_s05_preview_stops_when_the_dry_run_exceeds_the_memory_limit",
        "KESTIC_M4_S05_DRY_RUN_LIMIT_INNER",
        |root| {
            let variant = latest_variant();
            // The walk of 1000 files holds about 74 000 bytes, each dry run about as much.
            let fx = RestoreFixture::start(root, &variant, "M4RD", thousand_tree, |o| {
                o.query_limits = QueryLimits {
                    per_query_bytes: 100_000,
                    total_bytes: 200_000,
                };
            });
            let (preview_id, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
            assert!(p.entries.too_large, "(a) too large: {:?}", p.entries.total);
            assert_eq!(
                (
                    p.new_files,
                    p.overwritten_files,
                    p.kept_files,
                    p.identical_files
                ),
                (0, 0, 0, 0),
                "(a) nothing counted"
            );
            assert_eq!(dry_runs(&fx).len(), 1, "(b) {:?}", dry_runs(&fx));
            let refused = fx.start_restore(
                &[],
                fx.original(),
                RestoreOverwrite::Never,
                Some(&preview_id),
            );
            assert!(
                matches!(refused, Err(KesticDbusError::PreviewRequired(_))),
                "(c) {refused:?}"
            );
            fx.rig.daemon.stop();
        },
    );
}
