// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S05 target validation, special/unmatchable names, repository-in-target refusal,
//! post-preview target changes, and issue #578 single-folder restore layouts against real
//! restic with temp repositories.

use crate::common::daemon_rig::daemon_paths;
use crate::common::fixtures::{
    RawSnapshot, add_local_destination, backup_dir, big_page, small_tree,
};
use crate::common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
    run_isolated_test,
};
use crate::common::restore_fixture::{
    RestoreFixture, assert_refusal_text, dry_runs, for_each_variant, for_variants, new_folder,
    real_restores, set_mode, tree_contents, wait_for_held_version,
};
use kestic_core::model::RunStatus;
use kestic_daemon::dbus_api::{
    RestoreOutcome, RestoreOverwrite, RestoreRequest, RestoreTarget, RestoreTargetCode,
};
use kestic_i18n::codes::RestoreNoteCode;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::Path;

/// Consolidated M4-S05 target validation checks (`AC-M4-05-15`, `AC-M4-05-17`, `AC-M4-05-21`)
/// on a shared `small_tree` fixture.
#[test]
fn m4_s05_shared_target_validation() {
    run_isolated_test(
        "m4_s05_shared_target_validation",
        "KESTIC_M4_S05_SHARED_TARGET_INNER",
        |root| {
            for_each_variant(root, "M4RT", small_tree, |fx, v| {
                check_ac_m4_05_15_default_target_needs_no_dry_run_and_targets_are_checked(fx, v);
                check_ac_m4_05_17_invalid_paths_refused_and_missing_folder_is_an_error(fx, v);
                check_ac_m4_05_21_symlinked_target_folder_is_allowed_and_resolved(fx, v);
            });
        },
    );
}

/// AC-M4-05-15: at the default target (a new, empty folder) the preview (a) gives only the
/// suggestion and the check, without `restore --dry-run`, with empty counts and no notes, and
/// (b) `StartRestore` needs no `preview_id`. For an existing folder with content (d) the
/// preview is mandatory. A file as target is (f) `not_a_directory`, a folder without write
/// permission (g) `not_writable`, a folder inside the repository of a local destination
/// (h) `inside_repository`, each as status, not as error.
fn check_ac_m4_05_15_default_target_needs_no_dry_run_and_targets_are_checked(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let dry_before = dry_runs(fx).len();
    let (_, p) = fx.preview(&["a.txt"], None, RestoreOverwrite::Never);
    assert_eq!(
        dry_runs(fx).len(),
        dry_before,
        "(a) {}: no dry run",
        v.label
    );
    assert_eq!(
        (
            p.new_files,
            p.overwritten_files,
            p.kept_files,
            p.identical_files
        ),
        (0, 0, 0, 0),
        "(a) {}: empty counts",
        v.label
    );
    assert_eq!(p.entries.total, 0, "(a) {}: no entries", v.label);
    assert!(p.notes.is_empty(), "(a) {}: no notes", v.label);
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::Ok,
        "(a) {}",
        v.label
    );
    assert_eq!(
        p.target.target.dir(),
        p.suggestion.new_folder,
        "(a) {}: suggested folder",
        v.label
    );
    let run_id = fx
        .start_restore(&["a.txt"], p.target.target, RestoreOverwrite::Never, None)
        .expect("(b) StartRestore without preview");
    assert_eq!(
        fx.wait_run(&run_id).run.status(),
        RunStatus::Ok,
        "(b) {}",
        v.label
    );
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let restored = home.join("Restored");
    if restored.exists() {
        fs::remove_dir_all(&restored).expect("clean up ~/Restored");
    }

    let full = fx.new_dir("full");
    fs::create_dir_all(&full).expect("mkdir full");
    fs::write(full.join("other.txt"), "x").expect("write other");
    let err = fx
        .start_restore(&["a.txt"], new_folder(&full), RestoreOverwrite::Never, None)
        .expect_err("(d) preview required");
    assert_eq!(
        err.code(),
        kestic_i18n::codes::ServiceErrorCode::PreviewRequired,
        "(d) {}",
        v.label
    );
    let (_, p) = fx.preview(&["a.txt"], Some(new_folder(&full)), RestoreOverwrite::Never);
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::ExistsNotEmpty,
        "(d) {}",
        v.label
    );

    let file = fx.new_dir("a-file");
    fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
    fs::write(&file, "x").expect("write file");
    let (_, p) = fx.preview(&["a.txt"], Some(new_folder(&file)), RestoreOverwrite::Never);
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::NotADirectory,
        "(f) {}",
        v.label
    );

    let locked = fx.new_dir("locked");
    fs::create_dir_all(&locked).expect("mkdir locked");
    set_mode(&locked, 0o555);
    let (_, p) = fx.preview(
        &["a.txt"],
        Some(new_folder(&locked)),
        RestoreOverwrite::Never,
    );
    set_mode(&locked, 0o755);
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::NotWritable,
        "(g) {}",
        v.label
    );

    let in_repo = fx.repo.join("restored-here");
    let (_, p) = fx.preview(
        &["a.txt"],
        Some(new_folder(&in_repo)),
        RestoreOverwrite::Never,
    );
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::InsideRepository,
        "(h) {}",
        v.label
    );
}

/// AC-M4-05-17 (integration part): (a) a path with a `..` segment, a relative, an empty one and
/// one with NUL, as selection, folder or target, is refused with `InvalidInput` without calling
/// restic; (d) a folder missing in the snapshot is the error `path_not_in_snapshot`, not a
/// success with 0 files.
fn check_ac_m4_05_17_invalid_paths_refused_and_missing_folder_is_an_error(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let client = &fx.rig.daemon.client;
    let started = fx.rig.wrapper.started_repo_count();
    let bad = format!("{}/../x", fx.path(""));
    let as_selection = client.start_snapshot_query(
        &kestic_daemon::dbus_api::SnapshotQueryRequest::restore_preview(
            fx.dest.id.as_str(),
            &fx.snapshot_id,
            std::slice::from_ref(&bad),
            None,
            RestoreOverwrite::Never,
        ),
    );
    let as_target = fx.start_restore(
        &["a.txt"],
        RestoreTarget::NewFolder { dir: bad.clone() },
        RestoreOverwrite::Never,
        None,
    );
    let as_folder =
        client.start_snapshot_query(&kestic_daemon::dbus_api::SnapshotQueryRequest::ls(
            fx.dest.id.as_str(),
            &fx.snapshot_id,
            &bad,
        ));
    for (what, res) in [
        ("selection", as_selection),
        ("target", as_target),
        ("folder", as_folder),
    ] {
        let err = res.expect_err("must be refused");
        assert_eq!(
            err.code(),
            kestic_i18n::codes::ServiceErrorCode::InvalidInput,
            "(a) {}: {what} {bad:?}",
            v.label
        );
    }
    assert_eq!(
        fx.rig.wrapper.started_repo_count(),
        started,
        "(a) {}: no restic call",
        v.label
    );

    let id = fx.start_preview(&["nope"], None, RestoreOverwrite::Never);
    let st = fx.wait_query(&id, &big_page());
    assert_eq!(st.state, "error", "(d) {}: {st:?}", v.label);
    assert_eq!(
        st.error_kind,
        Some(kestic_i18n::codes::ErrorKind::PathNotInSnapshot),
        "(d) {}",
        v.label
    );
    let run_id = fx
        .start_restore(
            &["nope"],
            new_folder(&fx.new_dir("missing")),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore");
    let detail = fx.wait_run(&run_id);
    assert_eq!(
        detail.run.status(),
        RunStatus::Error,
        "(d) {}: {detail:?}",
        v.label
    );
    assert_eq!(
        detail.error_kind,
        Some(kestic_i18n::codes::ErrorKind::PathNotInSnapshot),
        "(d) {}: {detail:?}",
        v.label
    );
}

/// The names of AC-M4-05-18, each a file with its own content.
const SPECIAL_NAMES: [&str; 7] = [
    "[x].txt",
    "*star?.txt",
    "back\\slash",
    "-dash",
    "new\nline.txt",
    "with space.txt",
    "ümlaut.txt",
];

/// A folder with the files of [`SPECIAL_NAMES`] and a sub-folder `[dir]*` with one file.
fn special_tree(work: &Path) -> std::path::PathBuf {
    let src = work.join("special");
    fs::create_dir_all(src.join("[dir]*")).expect("mkdir special");
    for name in SPECIAL_NAMES {
        fs::write(src.join(name), format!("content of {name}")).expect("write special");
    }
    fs::write(src.join("[dir]*/inner.txt"), "inner").expect("write inner");
    src
}

/// The arguments of the `restic restore` call of finished run `run_id`.
fn restore_args(fx: &RestoreFixture, run_id: &str) -> Vec<String> {
    let detail = fx.wait_run(run_id);
    assert_eq!(detail.run.status(), RunStatus::Ok, "{detail:?}");
    detail
        .run
        .commands()
        .iter()
        .find(|c| c.args.iter().any(|a| a == "restore"))
        .map(|c| c.args.clone())
        .expect("restore command recorded")
}

/// AC-M4-05-18: each of the special names chosen alone and restored (a) brings exactly that one
/// file; (b) a single chosen folder into a new/chosen folder runs from its parent with escaped
/// `--include=/<name>` (preserving the folder name at the target), while at the original location
/// it is its own folder `<snapshot>:<folder>` (literally, without `--include`); and (c) every
/// chosen entry is its own `--include=<escaped>` argument (`\ * ? [` escaped, relative to the
/// folder).
#[test]
fn ac_m4_05_18_special_names_restore_exactly_the_chosen_file() {
    run_isolated_test(
        "ac_m4_05_18_special_names_restore_exactly_the_chosen_file",
        "KESTIC_AC_M4_05_18_INNER",
        |root| {
            for_variants(
                restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M4-05-18")),
                root,
                "M4R18",
                special_tree,
                |fx, v| {
                    for (i, name) in SPECIAL_NAMES.iter().enumerate() {
                        let target = fx.new_dir(&format!("special-{i}"));
                        let run_id = fx
                            .start_restore(
                                &[name],
                                new_folder(&target),
                                RestoreOverwrite::Never,
                                None,
                            )
                            .expect("StartRestore");
                        let args = restore_args(fx, &run_id);
                        let restored = tree_contents(&target);
                        assert_eq!(
                            restored.keys().collect::<Vec<_>>(),
                            vec![*name],
                            "(a) {}: only {name:?}",
                            v.label
                        );
                        assert_eq!(
                            restored.get(*name).map(String::as_str),
                            Some(format!("content of {name}").as_str()),
                            "(a) {}: content of {name:?}",
                            v.label
                        );
                        let escaped = kestic_core::restore::escape_glob(name);
                        assert!(
                            args.contains(&format!("--include=/{escaped}")),
                            "(c) {}: {name:?} as include in {args:?}",
                            v.label
                        );
                    }
                    let target = fx.new_dir("special-dir");
                    let run_id = fx
                        .start_restore(
                            &["[dir]*"],
                            new_folder(&target),
                            RestoreOverwrite::Never,
                            None,
                        )
                        .expect("StartRestore");
                    let args = restore_args(fx, &run_id);
                    assert!(
                        args.contains(&format!("{}:{}", fx.snapshot_id, fx.path(""))),
                        "(b) {}: parent folder in {args:?}",
                        v.label
                    );
                    assert!(
                        args.contains(&"--include=/\\[dir]\\*".to_string()),
                        "(b) {}: escaped include for single folder in {args:?}",
                        v.label
                    );
                    assert_eq!(
                        tree_contents(&target).keys().collect::<Vec<_>>(),
                        vec!["[dir]*/inner.txt"],
                        "(b) {} preserves folder name in new folder",
                        v.label
                    );

                    // Original location keeps `<snapshot>:<folder>` literally without `--include`.
                    let orig_inner = fx.src.join("[dir]*/inner.txt");
                    fs::write(&orig_inner, "modified local").expect("modify inner.txt");
                    let orig_target = RestoreTarget::Original {
                        dir: fx.path("[dir]*"),
                    };
                    let (preview_id, _) = fx.preview(
                        &["[dir]*"],
                        Some(orig_target.clone()),
                        RestoreOverwrite::Always,
                    );
                    let orig_run_id = fx
                        .start_restore(
                            &["[dir]*"],
                            orig_target,
                            RestoreOverwrite::Always,
                            Some(&preview_id),
                        )
                        .expect("StartRestore original");
                    let orig_args = restore_args(fx, &orig_run_id);
                    assert!(
                        orig_args.contains(&format!("{}:{}", fx.snapshot_id, fx.path("[dir]*"))),
                        "(b) {}: literal folder at Original in {orig_args:?}",
                        v.label
                    );
                    assert!(
                        !orig_args.iter().any(|a| a.starts_with("--include")),
                        "(b) {}: no include for single folder at Original: {orig_args:?}",
                        v.label
                    );
                    assert_eq!(
                        fs::read_to_string(&orig_inner).expect("read restored inner.txt"),
                        "inner",
                        "(b) {}: Original restores directly without doubling folder",
                        v.label
                    );
                    assert!(
                        !fx.src.join("[dir]*/[dir]*").exists(),
                        "(b) {}: Original must not nest [dir]*/[dir]*",
                        v.label
                    );
                },
            );
        },
    );
}

/// AC-M4-05-21: a target folder that is a symbolic link to another folder (a) is allowed, and
/// (b) the preview names the resolved folder.
fn check_ac_m4_05_21_symlinked_target_folder_is_allowed_and_resolved(
    fx: &RestoreFixture,
    v: &ResticVariant,
) {
    let real = fx.new_dir("real");
    fs::create_dir_all(&real).expect("mkdir real");
    let link = fx.new_dir("link");
    symlink(&real, &link).expect("symlink");
    let (_, p) = fx.preview(&["a.txt"], Some(new_folder(&link)), RestoreOverwrite::Never);
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::Ok,
        "(a) {}",
        v.label
    );
    assert_eq!(
        Path::new(&p.target.check.detail),
        fs::canonicalize(&real).expect("canonical"),
        "(b) {}",
        v.label
    );
}

/// Files `a\xff`, `a\xfe` and `b\xff`: names that are not UTF-8, which restic shows alike.
fn unmatchable_tree(work: &Path) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let src = work.join("src");
    fs::create_dir_all(&src).expect("mkdir src");
    for (name, content) in [
        (&b"a\xff"[..], "one"),
        (&b"a\xfe"[..], "two"),
        (&b"b\xff"[..], "file"),
    ] {
        fs::write(src.join(std::ffi::OsStr::from_bytes(name)), content).expect("write");
    }
    src
}

/// Names that restic shows alike (bytes that are not UTF-8 become U+FFFD) are still counted one
/// by one and found at the target, so a folder with content where the snapshot has such a file
/// is refused like any other.
#[test]
fn m4_s05_names_shown_alike_are_counted_and_checked_at_the_target() {
    run_isolated_test(
        "m4_s05_names_shown_alike_are_counted_and_checked_at_the_target",
        "KESTIC_M4_S05_SHOWN_ALIKE_INNER",
        |root| {
            use std::os::unix::ffi::OsStrExt;
            use std::os::unix::fs::PermissionsExt;
            let real =
                |fx: &RestoreFixture, name: &[u8]| fx.src.join(std::ffi::OsStr::from_bytes(name));
            for_each_variant(root, "M4RX", unmatchable_tree, |fx, v| {
                fs::write(real(fx, b"a\xff"), "local").expect("change a\\xff");
                fs::remove_file(real(fx, b"a\xfe")).expect("remove a\\xfe");
                let (_, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Always);
                assert_eq!(p.new_files, 1, "{}: a\\xfe is new", v.label);
                assert_eq!(p.overwritten_files, 1, "{}: a\\xff is overwritten", v.label);
                assert_eq!(p.identical_files, 1, "{}: b\\xff is unchanged", v.label);
                assert_eq!(p.entries.total, 3, "{}: three files listed", v.label);

                let folder = real(fx, b"b\xff");
                fs::remove_file(&folder).expect("remove b\\xff");
                fs::create_dir_all(folder.join("inner")).expect("folder in its place");
                fs::write(folder.join("inner/f"), "keep").expect("content");
                let mode = fs::metadata(&folder).expect("folder").permissions().mode();
                let id = fx.start_preview(&[], Some(fx.original()), RestoreOverwrite::Always);
                let st = fx.wait_query(&id, &big_page());
                assert_eq!(st.state, "error", "{}: refused: {st:?}", v.label);
                assert_eq!(
                    fs::metadata(&folder).expect("folder").permissions().mode(),
                    mode,
                    "{}: the folder keeps its mode",
                    v.label
                );
                assert!(
                    folder.join("inner/f").is_file(),
                    "{}: content kept",
                    v.label
                );
            });
        },
    );
}

/// A folder with a file named «not a directory».
fn not_a_directory_tree(work: &Path) -> std::path::PathBuf {
    let src = work.join("src");
    fs::create_dir_all(src.join("locked")).expect("mkdir locked");
    fs::write(src.join("locked/not a directory"), "x").expect("write");
    src
}

/// A dry run that fails for another reason is an error, also when the name of the file reads
/// like the failure the preview tolerates («not a directory»).
#[test]
fn m4_s05_dry_run_error_is_not_mistaken_by_the_file_name() {
    run_isolated_test(
        "m4_s05_dry_run_error_is_not_mistaken_by_the_file_name",
        "KESTIC_M4_S05_NOT_A_DIR_NAME_INNER",
        |root| {
            use std::os::unix::fs::PermissionsExt;
            for_each_variant(root, "M4RN", not_a_directory_tree, |fx, v| {
                let locked = fx.src.join("locked");
                fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
                let id = fx.start_preview(&[], Some(fx.original()), RestoreOverwrite::Never);
                let st = fx.wait_query(&id, &big_page());
                fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod");
                assert_eq!(st.state, "error", "{}: not hidden: {st:?}", v.label);
            });
        },
    );
}

/// Backs up the fixture's folder again after a second local destination was set up in its
/// subfolder `vault`, and returns the ID of that snapshot (it holds the repository's files).
fn snapshot_with_a_repository(fx: &RestoreFixture, variant: &ResticVariant) -> String {
    add_local_destination(
        &fx.rig.daemon.client,
        &variant.bin,
        &fx.src.join("vault"),
        "Vault",
        |_| {},
    );
    backup_dir(
        &variant.bin,
        &fx.repo,
        &fx.password,
        &fx.src,
        &RawSnapshot {
            tag: &format!("kestic:{}", fx.backup.id),
            time: "2026-11-15 13:00:00",
            host: "laptop",
        },
    )
}

/// AC-M4-05-15: a target that holds the repository of a local destination below it is refused
/// with `inside_repository` when (i) the selected entries reach that repository (no dry run, no
/// restore, `StartRestore` refused); it restores as usual when (j) the selection lies outside
/// the repository or (k) the snapshot has no entries there.
#[test]
fn ac_m4_05_15_target_holding_a_repository_reached_by_the_selection_is_refused() {
    run_isolated_test(
        "ac_m4_05_15_target_holding_a_repository_reached_by_the_selection_is_refused",
        "KESTIC_AC_M4_05_15_REPO_BELOW_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let mut fx = RestoreFixture::start(root, &variant, "M4RH", small_tree, |_| {});
                let v = &variant;
                let before = fx.snapshot_id.clone();
                fx.snapshot_id = snapshot_with_a_repository(&fx, v);

                let (id, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Always);
                assert_eq!(
                    p.target.check.code,
                    RestoreTargetCode::InsideRepository,
                    "(i) {}: {p:?}",
                    v.label
                );
                let err = fx
                    .start_restore(&[], fx.original(), RestoreOverwrite::Always, Some(&id))
                    .expect_err("(i) StartRestore refused");
                assert_eq!(
                    err.code(),
                    kestic_i18n::codes::ServiceErrorCode::InvalidInput,
                    "(i) {}",
                    v.label
                );
                assert_eq!(
                    fx.restore_calls(),
                    Vec::<String>::new(),
                    "(i) {}: no dry run and no restore",
                    v.label
                );
                let (_, p) = fx.preview(
                    &["a.txt", "vault/config"],
                    Some(new_folder(&fx.src)),
                    RestoreOverwrite::Never,
                );
                assert_eq!(
                    p.target.check.code,
                    RestoreTargetCode::InsideRepository,
                    "(i) {}: a selected entry inside the repository",
                    v.label
                );

                let (_, p) = fx.preview(
                    &["a.txt", "docs"],
                    Some(fx.original()),
                    RestoreOverwrite::Never,
                );
                assert_eq!(
                    p.target.check.code,
                    RestoreTargetCode::ExistsNotEmpty,
                    "(j) {}: selection outside the repository",
                    v.label
                );
                assert_eq!(p.identical_files, 3, "(j) {}: dry run ran", v.label);

                fx.snapshot_id = before;
                let (_, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
                assert_eq!(
                    p.target.check.code,
                    RestoreTargetCode::ExistsNotEmpty,
                    "(k) {}: snapshot without the repository",
                    v.label
                );
                fx.rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-25: a preview that refuses its target ends with (a) `error_kind` `invalid_target`
/// and (b) `error_detail` the folder concerned, for a file over a folder with content and for a
/// target whose real path is not UTF-8; (c) its text is a translatable message naming that
/// folder, in English and German, never English raw text. A target whose real path is not
/// UTF-8 is refused before any dry run; a file over a folder shows only in the dry run.
#[test]
fn ac_m4_05_25_refused_target_has_its_own_error_kind() {
    run_isolated_test(
        "ac_m4_05_25_refused_target_has_its_own_error_kind",
        "KESTIC_AC_M4_05_25_INNER",
        |root| {
            use kestic_i18n::codes::ErrorKind;
            use std::os::unix::ffi::OsStrExt;
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RK", small_tree, |_| {});
            fs::remove_file(fx.src.join("a.txt")).expect("remove a.txt");
            fs::create_dir_all(fx.src.join("a.txt/inner")).expect("folder in its place");
            fs::write(fx.src.join("a.txt/inner/f"), "keep").expect("content");
            let id = fx.start_preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
            let st = fx.wait_query(&id, &big_page());
            assert_eq!(
                st.error_kind,
                Some(ErrorKind::InvalidTarget),
                "(a) file over a folder: {st:?}"
            );
            let blocked = fs::canonicalize(fx.src.join("a.txt")).expect("canonical");
            assert_eq!(
                st.error_detail.as_deref(),
                Some(blocked.to_str().expect("utf-8")),
                "(b) file over a folder"
            );
            assert_refusal_text(
                st.error_detail.as_deref(),
                blocked.to_str().expect("utf-8"),
                "file over a folder",
            );

            let dry_runs_before = dry_runs(&fx).len();
            let base = fx.new_dir("latin1");
            fs::create_dir_all(&base).expect("mkdir base");
            let real = base.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
            fs::create_dir(&real).expect("mkdir caf\\xe9");
            // With content, the folder would need a dry run if it were not refused.
            fs::write(real.join("other.txt"), "other").expect("content");
            let link = base.join("link");
            symlink(&real, &link).expect("symlink");
            let id = fx.start_preview(&["b.bin"], Some(new_folder(&link)), RestoreOverwrite::Never);
            let st = fx.wait_query(&id, &big_page());
            assert_eq!(
                st.error_kind,
                Some(ErrorKind::InvalidTarget),
                "(a) target not UTF-8: {st:?}"
            );
            let real = fs::canonicalize(&real).expect("canonical");
            assert_eq!(
                st.error_detail.as_deref(),
                Some(real.to_string_lossy().as_ref()),
                "(b) target not UTF-8"
            );
            assert_refusal_text(
                st.error_detail.as_deref(),
                &real.to_string_lossy(),
                "target not UTF-8",
            );
            assert_eq!(
                dry_runs(&fx).len(),
                dry_runs_before,
                "target not UTF-8: refused before any dry run: {:?}",
                dry_runs(&fx)
            );
            // `StartRestore` must also refuse a non-UTF-8 real path before running restic.
            let non_utf8_start = fx
                .start_restore(&["b.bin"], new_folder(&link), RestoreOverwrite::Never, None)
                .expect_err("StartRestore into non-UTF-8 target must be refused");
            assert_eq!(
                non_utf8_start.code(),
                kestic_i18n::codes::ServiceErrorCode::InvalidInput,
                "StartRestore non-UTF-8 target code"
            );
            assert!(
                !base.join("caf\u{FFFD}").exists(),
                "StartRestore must not create a lossy UTF-8 replacement folder"
            );
            // `StartRestore` must refuse a target inside Kestic's own state folder before creating it.
            let (_, state_dir) = daemon_paths(root, &fx.rig.sub);
            let in_state = state_dir.join("restored");
            let state_start = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&in_state),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect_err("StartRestore into Kestic state dir must be refused");
            assert_eq!(
                state_start.code(),
                kestic_i18n::codes::ServiceErrorCode::InvalidInput,
                "StartRestore KesticData target code"
            );
            assert!(
                !in_state.exists(),
                "StartRestore into Kestic state dir must not create the target folder"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// The target is checked once more right before restic writes: an original location that
/// disappears while restic is probed (a) ends the run with `Fehler` and `invalid_target`, and
/// (b) is not created by restic.
#[test]
fn m4_s05_target_is_checked_again_right_before_the_run() {
    run_isolated_test(
        "m4_s05_target_is_checked_again_right_before_the_run",
        "KESTIC_M4_S05_RECHECK_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RY", small_tree, |_| {});
            let (preview_id, _) =
                fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
            let ended = fx.rig.wrapper.of('E', "version").len();
            fx.rig.wrapper.hold("version");
            let request = RestoreRequest {
                destination_id: fx.dest.id.as_str().to_string(),
                snapshot_id: fx.snapshot_id.clone(),
                selection: vec![fx.path("a.txt")],
                target: fx.original(),
                overwrite: RestoreOverwrite::Never,
                preview_id: Some(preview_id),
            };
            let moved = fx.new_dir("moved-away");
            fs::create_dir_all(moved.parent().expect("parent")).expect("mkdir targets");
            let started = std::thread::scope(|s| {
                let call = s.spawn(|| fx.rig.daemon.client.start_restore(&request));
                wait_for_held_version(&fx, ended);
                fs::rename(&fx.src, &moved).expect("move the original folder away");
                fx.rig.wrapper.release("version");
                call.join().expect("StartRestore thread")
            });
            let run_id = started.expect("StartRestore accepted");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Error, "(a) {detail:?}");
            assert_eq!(
                detail.error_kind,
                Some(kestic_i18n::codes::ErrorKind::InvalidTarget),
                "(a)"
            );
            assert!(!fx.src.exists(), "(b) restic did not create the folder");
            assert_eq!(real_restores(&fx), 0, "(b) no restic restore ran");
            fx.rig.daemon.stop();
        },
    );
}

/// The refusal of AC-M4-05-25, repeated right before the run: a folder above the selected
/// entries that becomes a symbolic link after the preview is caught before restic writes; the
/// run ends with `Fehler` and `invalid_target`, and the folder behind the link is unchanged.
#[test]
fn m4_s05_link_above_the_selection_after_the_preview_ends_the_run() {
    run_isolated_test(
        "m4_s05_link_above_the_selection_after_the_preview_ends_the_run",
        "KESTIC_M4_S05_LINK_LATER_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RZ", small_tree, |_| {});
            let selection = ["a.txt", "docs/deep/y.txt"];
            let (id, _) = fx.preview(&selection, Some(fx.original()), RestoreOverwrite::Always);
            let out = fx.new_dir("linked-later");
            fs::create_dir_all(out.join("deep")).expect("mkdir out/deep");
            fs::write(out.join("deep/y.txt"), "different").expect("file behind the link");
            fs::remove_dir_all(fx.src.join("docs")).expect("remove docs");
            symlink(&out, fx.src.join("docs")).expect("docs -> out");
            let run_id = fx
                .start_restore(
                    &selection,
                    fx.original(),
                    RestoreOverwrite::Always,
                    Some(&id),
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Error, "Fehler: {detail:?}");
            assert_eq!(
                detail.error_kind,
                Some(kestic_i18n::codes::ErrorKind::InvalidTarget),
                "invalid_target"
            );
            assert_eq!(
                fs::read_to_string(out.join("deep/y.txt")).expect("y.txt"),
                "different",
                "the folder behind the link is unchanged"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// [`unmatchable_tree`] plus a folder whose name is not UTF-8, with a file and an empty folder.
fn unmatchable_folder_tree(work: &Path) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let src = unmatchable_tree(work);
    let folder = src.join(std::ffi::OsStr::from_bytes(b"d\xff"));
    fs::create_dir_all(folder.join("sub")).expect("mkdir d/sub");
    fs::write(folder.join("x"), "x").expect("write x");
    src
}

/// A restore of names that are not UTF-8 (restic reports them with U+FFFD) counts every file it
/// wrote and no folder: (a) `files_new` is 4 (three files and one in such a folder) and (b) the
/// summary says so.
#[test]
fn m4_s05_restore_counts_names_that_are_not_utf8() {
    run_isolated_test(
        "m4_s05_restore_counts_names_that_are_not_utf8",
        "KESTIC_M4_S05_COUNT_UNMATCHABLE_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RN", unmatchable_folder_tree, |_| {});
            let run_id = fx
                .start_restore(
                    &[],
                    new_folder(&fx.new_dir("names")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Ok, "{detail:?}");
            let stats = detail.run.restore().expect("restore stats");
            assert_eq!(stats.files_new, 4, "(a) {stats:?}");
            assert_eq!(
                detail.run.summary_message(),
                Some("Restored 4 files"),
                "(b)"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// A FIFO that replaced a selected file after the preview is caught right before restic starts:
/// the run (a) ends `Fehler` with `invalid_target` and (b) starts no restic restore, where restic
/// would hang.
#[test]
fn m4_s05_fifo_after_the_preview_ends_the_run() {
    run_isolated_test(
        "m4_s05_fifo_after_the_preview_ends_the_run",
        "KESTIC_M4_S05_FIFO_LATE_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RG", small_tree, |_| {});
            let (preview_id, _) =
                fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
            let fifo = fx.src.join("a.txt");
            fs::remove_file(&fifo).expect("remove a.txt");
            let made = std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("mkfifo");
            assert!(made.success(), "mkfifo");
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    fx.original(),
                    RestoreOverwrite::Always,
                    Some(&preview_id),
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Error, "(a) {detail:?}");
            assert_eq!(
                detail.error_kind,
                Some(kestic_i18n::codes::ErrorKind::InvalidTarget),
                "(a)"
            );
            assert_eq!(real_restores(&fx), 0, "(b) no restic restore");
            fx.rig.daemon.stop();
        },
    );
}

/// The folder of [`small_tree`] with a plain folder `vault` holding a file `config`.
fn vault_tree(work: &Path) -> std::path::PathBuf {
    let src = small_tree(work);
    fs::create_dir_all(src.join("vault")).expect("mkdir vault");
    fs::write(src.join("vault/config"), "plain").expect("write vault/config");
    src
}

/// Runs a preview of `selection` at the original location with `always` and checks that it
/// passes: no refusal, the target can be written to.
fn passing_preview(fx: &RestoreFixture, selection: &[&str], case: &str) -> String {
    let id = fx.start_preview(selection, Some(fx.original()), RestoreOverwrite::Always);
    let st = fx.wait_query(&id, &big_page());
    assert_eq!(st.state, "done", "{case}: the preview passes: {st:?}");
    let p = fx.preview_page(&id, &big_page());
    assert_eq!(
        p.target.check.code,
        RestoreTargetCode::ExistsNotEmpty,
        "{case}: the preview passes"
    );
    id
}

/// The run of a restore accepted with preview `preview_id` for a target that changed since
/// ends (a) `Fehler` with `invalid_target` and (b) starts no restic `restore`.
fn refused_at_run(fx: &RestoreFixture, selection: &[&str], preview_id: &str, case: &str) {
    let real = real_restores(fx);
    let run_id = fx
        .start_restore(
            selection,
            fx.original(),
            RestoreOverwrite::Always,
            Some(preview_id),
        )
        .expect("StartRestore accepted");
    let detail = fx.wait_run(&run_id);
    assert_eq!(
        detail.run.status(),
        RunStatus::Error,
        "(a) {case}: {detail:?}"
    );
    assert_eq!(
        detail.error_kind,
        Some(kestic_i18n::codes::ErrorKind::InvalidTarget),
        "(a) {case}"
    );
    assert_eq!(real_restores(fx), real, "(b) {case}: no restic restore");
}

/// AC-M4-05-25, checked again right before restic: after a preview that passed, a target that
/// changed is caught before restic writes. The run (a) ends `Fehler` with `invalid_target` and
/// (b) starts no restic `restore`, for (1) a socket in place of a selected file, where restic
/// would hang, (2) the repository of a local destination set up at a selected folder,
/// (3) Kestic's data folder that now lies at a selected folder, and (4) the target folder that
/// comes to lie inside Kestic's data folder while `StartRestore` probes restic. The FIFO case is
/// `m4_s05_fifo_after_the_preview_ends_the_run`. A device in place of a selected file is checked
/// in the same step as FIFOs and sockets; that case is checked in core with `/dev/null`
/// (`core/tests/m4_s05_special_files.rs`).
#[test]
fn ac_m4_05_25_target_changed_after_the_preview_is_refused_right_before_restic() {
    run_isolated_test(
        "ac_m4_05_25_target_changed_after_the_preview_is_refused_right_before_restic",
        "KESTIC_AC_M4_05_25_RECHECK_INNER",
        |root| {
            let data_home =
                std::path::PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("isolated"));
            let kestic_data = data_home.join("kestic");
            fs::create_dir_all(&data_home).expect("mkdir XDG_DATA_HOME");
            for_each_variant(root, "M4RB", vault_tree, |fx, v| {
                let label = v.label;
                assert!(
                    fs::symlink_metadata(&kestic_data).is_err(),
                    "{label}: no Kestic data folder yet"
                );

                let case = format!("{label} (1) socket");
                let id = passing_preview(fx, &["b.bin"], &case);
                fs::remove_file(fx.src.join("b.bin")).expect("remove b.bin");
                let _listener = UnixListener::bind(fx.src.join("b.bin")).expect("socket");
                refused_at_run(fx, &["b.bin"], &id, &case);

                let case = format!("{label} (2) repository");
                let id = passing_preview(fx, &["a.txt", "vault"], &case);
                fs::remove_dir_all(fx.src.join("vault")).expect("remove vault");
                add_local_destination(
                    &fx.rig.daemon.client,
                    &v.bin,
                    &fx.src.join("vault"),
                    "Vault",
                    |_| {},
                );
                refused_at_run(fx, &["a.txt", "vault"], &id, &case);

                let case = format!("{label} (3) Kestic's folder at a selected folder");
                let id = passing_preview(fx, &["a.txt", "docs"], &case);
                symlink(fx.src.join("docs"), &kestic_data).expect("Kestic's data folder -> docs");
                refused_at_run(fx, &["a.txt", "docs"], &id, &case);
                fs::remove_file(&kestic_data).expect("remove the link");

                let case = format!("{label} (4) target inside Kestic's folder");
                let id = passing_preview(fx, &["a.txt"], &case);
                let real = real_restores(fx);
                let ended = fx.rig.wrapper.of('E', "version").len();
                fx.rig.wrapper.hold("version");
                let request = RestoreRequest {
                    destination_id: fx.dest.id.as_str().to_string(),
                    snapshot_id: fx.snapshot_id.clone(),
                    selection: vec![fx.path("a.txt")],
                    target: fx.original(),
                    overwrite: RestoreOverwrite::Always,
                    preview_id: Some(id),
                };
                let started = std::thread::scope(|s| {
                    let call = s.spawn(|| fx.rig.daemon.client.start_restore(&request));
                    wait_for_held_version(fx, ended);
                    symlink(&fx.src, &kestic_data).expect("Kestic's data folder -> the target");
                    fx.rig.wrapper.release("version");
                    call.join().expect("StartRestore thread")
                });
                let run_id = started.expect("StartRestore accepted");
                let detail = fx.wait_run(&run_id);
                assert_eq!(
                    detail.run.status(),
                    RunStatus::Error,
                    "(a) {case}: {detail:?}"
                );
                assert_eq!(
                    detail.error_kind,
                    Some(kestic_i18n::codes::ErrorKind::InvalidTarget),
                    "(a) {case}"
                );
                assert_eq!(real_restores(fx), real, "(b) {case}: no restic restore");
                fs::remove_file(&kestic_data).expect("remove the link");
            });
        },
    );
}

/// AC-M4-05-25, checked again right before restic, for the folder above the selected entries
/// (`docs` above `docs/deep/y.txt`): after a preview that passed, `docs` at the target becomes
/// (1) a file, (2) a symbolic link to nothing or (3) a symbolic link loop. The run (a) ends
/// `Fehler` with `invalid_target` and (b) starts no restic `restore`.
#[test]
fn ac_m4_05_25_folder_above_the_selection_changed_after_the_preview_is_refused() {
    run_isolated_test(
        "ac_m4_05_25_folder_above_the_selection_changed_after_the_preview_is_refused",
        "KESTIC_AC_M4_05_25_ABOVE_LATER_INNER",
        |root| {
            for_each_variant(root, "M4RV", small_tree, |fx, v| {
                let selection = ["a.txt", "docs/deep/y.txt"];
                let docs = fx.src.join("docs");
                let nowhere = fx.new_dir("nowhere");
                let cases: [(&str, &dyn Fn()); 3] = [
                    ("(1) a file at docs", &|| {
                        fs::write(&docs, "a file").expect("file in its place");
                    }),
                    ("(2) a link to nothing at docs", &|| {
                        symlink(&nowhere, &docs).expect("docs -> nothing");
                    }),
                    ("(3) a link loop at docs", &|| {
                        symlink("docs", &docs).expect("docs -> docs");
                    }),
                ];
                for (name, replace) in cases {
                    let case = format!("AC-M4-05-25 {} {name}", v.label);
                    fs::create_dir_all(docs.join("deep")).expect("real docs/deep");
                    fs::write(docs.join("deep/y.txt"), "yy").expect("write y.txt");
                    let id = passing_preview(fx, &selection, &case);
                    fs::remove_dir_all(&docs).expect("remove docs");
                    replace();
                    refused_at_run(fx, &selection, &id, &case);
                    fs::remove_file(&docs).expect("remove what replaced docs");
                }
            });
        },
    );
}

/// Verifies single-folder restore into a fresh or existing `NewFolder` (#578 (a)).
fn verify_issue_578_new_and_existing_folder(fx: &RestoreFixture, label: &str) {
    let single_new = fx.new_dir("single-new");
    let run_single = fx
        .start_restore(
            &["docs"],
            new_folder(&single_new),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore single folder");
    assert_eq!(fx.wait_run(&run_single).run.status(), RunStatus::Ok);
    assert_eq!(
        tree_contents(&single_new).keys().collect::<Vec<_>>(),
        vec!["docs/deep/y.txt", "docs/x.txt"],
        "(a) {label}: single folder in NewFolder preserves folder name"
    );

    let empty_target = fx.new_dir("single-empty");
    let run_empty = fx
        .start_restore(
            &["empty"],
            new_folder(&empty_target),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore single empty folder");
    assert_eq!(
        fx.wait_run(&run_empty).run.status(),
        RunStatus::Ok,
        "(a) {label}: single empty folder in NewFolder succeeds"
    );
    assert!(
        empty_target.join("empty").is_dir(),
        "(a) {label}: empty folder name is created inside target"
    );

    let multi_new = fx.new_dir("multi-new");
    let run_multi = fx
        .start_restore(
            &["a.txt", "docs"],
            new_folder(&multi_new),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore multi selection");
    assert_eq!(fx.wait_run(&run_multi).run.status(), RunStatus::Ok);
    assert_eq!(
        tree_contents(&multi_new).keys().collect::<Vec<_>>(),
        vec!["a.txt", "docs/deep/y.txt", "docs/x.txt"],
        "(a) {label}: multi-item restore places docs/ at same relative depth"
    );

    let existing = fx.new_dir("existing-folder");
    fs::create_dir_all(existing.join("docs")).expect("mkdir existing/docs");
    fs::write(existing.join("x.txt"), "root unrelated").expect("write root x.txt");
    fs::write(existing.join("docs/x.txt"), "existing docs x").expect("write existing docs/x.txt");
    let (preview_id, preview) = fx.preview(
        &["docs"],
        Some(new_folder(&existing)),
        RestoreOverwrite::Never,
    );
    assert_eq!(
        preview.suggestion.original.mapped_dir.as_deref(),
        Some(fx.path("docs").as_str()),
        "(a) {label}: NewFolder preview still suggests <src>/docs as original location"
    );
    assert_eq!(
        (
            preview.new_files,
            preview.overwritten_files,
            preview.kept_files,
            preview.identical_files
        ),
        (1, 0, 1, 0),
        "(a) {label}: existing folder preview counts (new=1, kept=1): {preview:?}"
    );
    assert!(
        preview
            .notes
            .contains(&RestoreNoteCode::FolderMetadataReset),
        "(a) {label}: existing docs/ triggers folder_metadata_reset: {:?}",
        preview.notes
    );
    let preview_paths: BTreeMap<String, RestoreOutcome> = preview
        .entries
        .items
        .iter()
        .map(|e| (e.path.clone(), e.outcome))
        .collect();
    let expected_docs_x = existing.join("docs/x.txt").to_string_lossy().into_owned();
    let expected_docs_y = existing
        .join("docs/deep/y.txt")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        preview_paths.get(&expected_docs_x),
        Some(&RestoreOutcome::Kept),
        "(a) {label}: preview path {expected_docs_x} in {preview_paths:?}"
    );
    assert_eq!(
        preview_paths.get(&expected_docs_y),
        Some(&RestoreOutcome::New),
        "(a) {label}: preview path {expected_docs_y} in {preview_paths:?}"
    );
    let run_existing = fx
        .start_restore(
            &["docs"],
            new_folder(&existing),
            RestoreOverwrite::Never,
            Some(&preview_id),
        )
        .expect("StartRestore existing folder");
    assert_eq!(fx.wait_run(&run_existing).run.status(), RunStatus::Ok);
    assert_eq!(
        fs::read_to_string(existing.join("x.txt")).expect("read root x.txt"),
        "root unrelated",
        "(a) {label}: unrelated root x.txt must stay untouched"
    );
    assert_eq!(
        fs::read_to_string(existing.join("docs/x.txt")).expect("read existing docs/x.txt"),
        "existing docs x",
        "(a) {label}: kept docs/x.txt unchanged with Never"
    );
    assert_eq!(
        fs::read_to_string(existing.join("docs/deep/y.txt"))
            .expect("read restored docs/deep/y.txt"),
        "yy",
        "(a) {label}: missing docs/deep/y.txt restored inside docs/"
    );
}

/// Verifies single-folder original-location restore and unchanged whole-snapshot / single-file
/// layouts (#578 (b), (c)).
fn verify_issue_578_original_and_unchanged(fx: &RestoreFixture, label: &str) {
    fs::write(fx.src.join("docs/x.txt"), "local modified").expect("modify docs/x.txt");
    let orig_target = RestoreTarget::Original {
        dir: fx.path("docs"),
    };
    let (orig_preview_id, orig_preview) = fx.preview(
        &["docs"],
        Some(orig_target.clone()),
        RestoreOverwrite::Always,
    );
    assert_eq!(
        (
            orig_preview.new_files,
            orig_preview.overwritten_files,
            orig_preview.kept_files,
            orig_preview.identical_files
        ),
        (0, 1, 0, 1),
        "(b) {label}: Original preview counts: {orig_preview:?}"
    );
    let run_orig = fx
        .start_restore(
            &["docs"],
            orig_target,
            RestoreOverwrite::Always,
            Some(&orig_preview_id),
        )
        .expect("StartRestore original");
    assert_eq!(fx.wait_run(&run_orig).run.status(), RunStatus::Ok);
    assert_eq!(
        fs::read_to_string(fx.src.join("docs/x.txt")).expect("read restored original x.txt"),
        "x",
        "(b) {label}: Original restores directly into <src>/docs"
    );
    assert!(
        !fx.src.join("docs/docs").exists(),
        "(b) {label}: Original must not double folder name docs/docs"
    );

    let whole_target = fx.new_dir("whole-snapshot");
    let run_whole = fx
        .start_restore(
            &[],
            new_folder(&whole_target),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore whole snapshot");
    assert_eq!(fx.wait_run(&run_whole).run.status(), RunStatus::Ok);
    assert_eq!(
        tree_contents(&whole_target).keys().collect::<Vec<_>>(),
        vec!["a.txt", "b.bin", "docs/deep/y.txt", "docs/x.txt"],
        "(c) {label}: whole snapshot unpacks root cleanly"
    );
    let file_target = fx.new_dir("single-file");
    let run_file = fx
        .start_restore(
            &["a.txt"],
            new_folder(&file_target),
            RestoreOverwrite::Never,
            None,
        )
        .expect("StartRestore single file");
    assert_eq!(fx.wait_run(&run_file).run.status(), RunStatus::Ok);
    assert_eq!(
        tree_contents(&file_target).keys().collect::<Vec<_>>(),
        vec!["a.txt"],
        "(c) {label}: single file restores at target root"
    );
}

/// #578: restoring a single selected folder into a new/chosen folder preserves the folder name
/// (`<target>/<folder>/...`) consistently with multi-selection, while original location restores
/// directly into `<original-path>` and whole-snapshot / single-file restores remain unchanged.
#[test]
fn issue_578_single_folder_new_existing_and_original_layouts() {
    run_isolated_test(
        "issue_578_single_folder_new_existing_and_original_layouts",
        "KESTIC_ISSUE_578_INNER",
        |root| {
            for_each_variant(root, "I578", small_tree, |fx, v| {
                verify_issue_578_new_and_existing_folder(fx, v.label);
                verify_issue_578_original_and_unchanged(fx, v.label);
            });
        },
    );
}
