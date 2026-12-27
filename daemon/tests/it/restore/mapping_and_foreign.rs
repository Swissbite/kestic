// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S06 restoring another user's home into the isolated home and M4-S07 foreign and orphaned
//! snapshots (listing, browsing, comparing, searching, restoring, and read-only commands) over
//! D-Bus against real restic with temp repositories.

use crate::common::fixtures::{
    RawSnapshot, backup_dir, backup_stdin, big_page, restic_ls_nodes, small_tree, snapshot_username,
};
use crate::common::isolation::{latest_variant, restic_variants_latest, run_isolated_test};
use crate::common::restic_spy::restic_cmd;
use crate::common::restore_fixture::{
    RestoreFixture, assert_cancelled_confirmation_leaves_target_unchanged, for_each_tagged_variant,
    outcomes, set_mtime, tree_contents,
};
use kestic_core::model::{RunKind, RunStatus};
use kestic_core::snapshot::find::FindScope;
use kestic_daemon::dbus_api::{
    DestinationSnapshotsDto, KesticDbusError, RestoreOutcome, RestoreOverwrite, RestoreRequest,
    RestoreTarget, RestoreTargetCode, RunDetailDto, SnapshotQueryRequest, SnapshotQueryResultDto,
    SnapshotQueryStatusDto,
};
use kestic_i18n::codes::ServiceErrorCode;
use std::fs;
use std::path::{Path, PathBuf};

/// A fixture whose snapshot holds `/home/<user>/<file>` with the content «hello», `<user>`
/// being the user restic records (so the snapshot's `username` matches the folder). Paths
/// passed to the fixture are relative to `/home/<user>`.
fn other_home_fixture(root: &Path, base: &str, file: &str) -> (RestoreFixture, String) {
    let variant = latest_variant();
    let fx = RestoreFixture::start(root, &variant, base, small_tree, |_| {});
    let user = snapshot_username(&variant.bin, &fx.repo, &fx.password, &fx.snapshot_id);
    let snapshot_id = backup_stdin(
        &variant.bin,
        &fx.repo,
        &fx.password,
        &format!("home/{user}/{file}"),
        "hello",
        &RawSnapshot {
            tag: &format!("kestic:{}", fx.backup.id),
            time: "2026-11-15 13:00:00",
            host: "old-laptop",
        },
    );
    let fx = RestoreFixture {
        snapshot_id,
        src: PathBuf::from(format!("/home/{user}")),
        ..fx
    };
    (fx, user)
}

/// The home folder of the test (and of the daemon under test).
fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").expect("HOME set"))
}

fn original(dir: &Path) -> RestoreTarget {
    RestoreTarget::Original {
        dir: dir.to_string_lossy().into_owned(),
    }
}

fn restore_runs(fx: &RestoreFixture) -> usize {
    fx.rig
        .daemon
        .client
        .get_state()
        .expect("GetState")
        .recent_runs
        .iter()
        .filter(|r| matches!(r.kind(), RunKind::Restore { .. }))
        .count()
}

/// AC-M4-06-1 (a, b) end to end: `/home/<user>/Dokumente/a.txt` of another computer is
/// suggested in `Dokumente` of the user's home with the mapping `<user> → <home>`, and a restore
/// there writes `a.txt` into the user's `Dokumente`.
#[test]
fn ac_m4_06_1_restore_lands_in_the_users_home() {
    run_isolated_test(
        "ac_m4_06_1_restore_lands_in_the_users_home",
        "KESTIC_AC_M4_06_1_INNER",
        |root| {
            let (fx, user) = other_home_fixture(root, "M4M1", "Dokumente/a.txt");
            let dokumente = home().join("Dokumente");
            fs::create_dir_all(&dokumente).expect("mkdir Dokumente");
            let (_, suggested) = fx.preview(&["Dokumente/a.txt"], None, RestoreOverwrite::Never);
            let suggestion = &suggested.suggestion.original;
            assert_eq!(
                suggestion.mapped_dir.as_deref(),
                Some(dokumente.to_string_lossy().as_ref()),
                "(a) Dokumente in the user's home"
            );
            assert!(!suggestion.needs_user_choice, "(a) usable");
            let home_name = home()
                .file_name()
                .expect("home name")
                .to_string_lossy()
                .into_owned();
            assert_eq!(
                suggestion.mapping,
                Some((user, home_name)),
                "(b) mapping old user → user"
            );
            let (preview_id, _) = fx.preview(
                &["Dokumente/a.txt"],
                Some(original(&dokumente)),
                RestoreOverwrite::Never,
            );
            let run_id = fx
                .start_restore(
                    &["Dokumente/a.txt"],
                    original(&dokumente),
                    RestoreOverwrite::Never,
                    Some(&preview_id),
                )
                .expect("StartRestore");
            assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
            assert_eq!(
                fs::read_to_string(dokumente.join("a.txt")).expect("a.txt restored"),
                "hello",
                "(a) a.txt lands in the user's Dokumente"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M4-06-2 end to end: with `Dokumente` suggested in the user's home, a folder the user
/// chooses instead (a) is the target of the preview and of the restore; nothing lands in the
/// suggested folder.
#[test]
fn ac_m4_06_2_chosen_folder_wins_over_the_mapping() {
    run_isolated_test(
        "ac_m4_06_2_chosen_folder_wins_over_the_mapping",
        "KESTIC_AC_M4_06_2_INNER",
        |root| {
            let (fx, _) = other_home_fixture(root, "M4M2", "Dokumente/a.txt");
            let dokumente = home().join("Dokumente");
            fs::create_dir_all(&dokumente).expect("mkdir Dokumente");
            let chosen = RestoreTarget::NewFolder {
                dir: fx.new_dir("chosen").to_string_lossy().into_owned(),
            };
            let (_, preview) = fx.preview(
                &["Dokumente/a.txt"],
                Some(chosen.clone()),
                RestoreOverwrite::Never,
            );
            assert_eq!(
                preview.suggestion.original.mapped_dir.as_deref(),
                Some(dokumente.to_string_lossy().as_ref()),
                "the mapped folder is still suggested"
            );
            assert_eq!(preview.target.target, chosen, "(a) the preview's target");
            let run_id = fx
                .start_restore(&["Dokumente/a.txt"], chosen, RestoreOverwrite::Never, None)
                .expect("StartRestore");
            assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
            assert_eq!(
                fs::read_to_string(fx.new_dir("chosen").join("a.txt")).expect("a.txt restored"),
                "hello",
                "(a) a.txt lands in the chosen folder"
            );
            assert!(
                fs::symlink_metadata(dokumente.join("a.txt")).is_err(),
                "(a) nothing lands in the suggested folder"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M4-06-4: `/home/<user>/Projekte/a.txt` and no `Projekte` in the user's home: (a) the
/// original location needs a chosen folder, (b) `Projekte` is never created, (c) no restore
/// starts until a folder is chosen, and (d) the daemon checks the mapped folder at the
/// suggestion and again right before the start, without a restic process when it is missing
/// then (`missing_mapped_dir`).
#[test]
fn ac_m4_06_4_missing_mapped_folder_is_never_created() {
    run_isolated_test(
        "ac_m4_06_4_missing_mapped_folder_is_never_created",
        "KESTIC_AC_M4_06_4_INNER",
        |root| {
            let (fx, _) = other_home_fixture(root, "M4M4", "Projekte/a.txt");
            let projekte = home().join("Projekte");
            let selection = ["Projekte/a.txt"];
            let (_, suggested) = fx.preview(&selection, None, RestoreOverwrite::Never);
            let suggestion = &suggested.suggestion.original;
            assert!(
                suggestion.needs_user_choice,
                "(a) a folder has to be chosen"
            );
            assert_eq!(
                suggestion.mapped_dir.as_deref(),
                Some(projekte.to_string_lossy().as_ref()),
                "(d) the missing folder is named at the suggestion"
            );
            let (_, checked) = fx.preview(
                &selection,
                Some(original(&projekte)),
                RestoreOverwrite::Never,
            );
            assert_eq!(
                checked.target.check.code,
                RestoreTargetCode::MissingMappedDir,
                "(d) the check of the target"
            );
            assert!(
                fx.restore_calls().is_empty(),
                "(d) no dry run for a missing folder: {:?}",
                fx.restore_calls()
            );

            let refused = |preview_id: Option<&str>, case: &str| {
                let started = fx.rig.wrapper.started_repo_count();
                let runs = restore_runs(&fx);
                let err = fx
                    .start_restore(
                        &selection,
                        original(&projekte),
                        RestoreOverwrite::Never,
                        preview_id,
                    )
                    .expect_err("StartRestore must be refused");
                assert_eq!(
                    err.code(),
                    ServiceErrorCode::InvalidInput,
                    "(d) {case}: refused as invalid input"
                );
                assert!(
                    matches!(&err, KesticDbusError::InvalidInput(m) if m.contains("missing_mapped_dir")),
                    "(d) {case}: the refusal names missing_mapped_dir"
                );
                assert_eq!(
                    fx.rig.wrapper.started_repo_count(),
                    started,
                    "(d) {case}: no restic process"
                );
                assert_eq!(restore_runs(&fx), runs, "(c) {case}: no run");
                assert!(
                    fs::symlink_metadata(&projekte).is_err(),
                    "(b) {case}: Projekte is not created"
                );
            };
            refused(None, "missing at the suggestion");

            // The folder exists for the preview and is gone at the start.
            fs::create_dir_all(&projekte).expect("mkdir Projekte");
            let (preview_id, ready) = fx.preview(
                &selection,
                Some(original(&projekte)),
                RestoreOverwrite::Never,
            );
            assert!(
                !ready.suggestion.original.needs_user_choice,
                "the existing folder is usable"
            );
            fs::remove_dir(&projekte).expect("remove Projekte");
            refused(Some(&preview_id), "missing right before the start");
            assert!(
                !fx.restore_calls().is_empty(),
                "(c) the preview of the existing folder ran its dry run"
            );
            assert!(
                fx.restore_calls().iter().all(|c| c.contains("--dry-run")),
                "(c) only dry runs: {:?}",
                fx.restore_calls()
            );

            let chosen = fx.new_dir("chosen");
            let run_id = fx
                .start_restore(
                    &selection,
                    RestoreTarget::NewFolder {
                        dir: chosen.to_string_lossy().into_owned(),
                    },
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore into the chosen folder");
            assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
            assert_eq!(
                fs::read_to_string(chosen.join("a.txt")).expect("a.txt restored"),
                "hello",
                "(c) the restore runs into the chosen folder"
            );
            assert!(
                fs::symlink_metadata(&projekte).is_err(),
                "(b) Projekte is not created"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// The restic subcommands Kestic may run on a foreign or orphaned snapshot.
const READ_ONLY_COMMANDS: [&str; 5] = ["snapshots", "ls", "find", "diff", "restore"];

fn list_destination(fx: &RestoreFixture) -> DestinationSnapshotsDto {
    let dto = fx
        .rig
        .daemon
        .client
        .list_destination_snapshots(fx.dest.id.as_str())
        .expect("ListDestinationSnapshots");
    assert!(dto.error_kind.is_none(), "destination listed: {dto:?}");
    dto
}

fn unassigned_ids(dto: &DestinationSnapshotsDto) -> Vec<String> {
    dto.unassigned.iter().map(|s| s.id.clone()).collect()
}

fn orphaned_ids(dto: &DestinationSnapshotsDto, backup_id: &str) -> Vec<String> {
    dto.orphaned
        .iter()
        .filter(|o| o.backup_id == backup_id)
        .flat_map(|o| o.snapshots.iter().map(|s| s.id.clone()))
        .collect()
}

fn described_ids(dto: &DestinationSnapshotsDto, backup_id: &str) -> Vec<String> {
    dto.described
        .iter()
        .filter(|d| d.backup_id == backup_id)
        .flat_map(|d| d.snapshots.iter().map(|s| s.id.clone()))
        .collect()
}

/// The folder [`extra_snapshot`] backs up for the snapshot at `time`; it holds `note.txt`.
fn extra_source(fx: &RestoreFixture, time: &str) -> PathBuf {
    fx.rig
        .root
        .join(&fx.rig.sub)
        .join(format!("extra-{}", time.replace([' ', ':'], "-")))
}

/// Writes a further snapshot of a small folder into the fixture's repository with `tag`.
fn extra_snapshot(fx: &RestoreFixture, tag: &str, time: &str) -> String {
    let src = extra_source(fx, time);
    fs::create_dir_all(&src).expect("mkdir extra source");
    fs::write(src.join("note.txt"), format!("{tag} {time}")).expect("write extra source");
    backup_dir(
        &fx.rig.variant.bin,
        &fx.repo,
        &fx.password,
        &src,
        &RawSnapshot {
            tag,
            time,
            host: "old-laptop",
        },
    )
}

/// Runs the query `request` to its end and returns its first page of up to 1000 entries.
fn run_query(fx: &RestoreFixture, request: &SnapshotQueryRequest) -> SnapshotQueryStatusDto {
    let id = fx
        .rig
        .daemon
        .client
        .start_snapshot_query(request)
        .expect("StartSnapshotQuery");
    let status = fx.wait_query(&id, &big_page());
    assert_eq!(status.state, "done", "query ended with {status:?}");
    status
}

/// Name, type, size and modification time of every entry of the backed-up folder, as Kestic
/// lists them and as `restic ls --json` prints them.
type EntryView = (String, String, Option<u64>, Option<String>);

fn listed_by_kestic(fx: &RestoreFixture) -> Vec<EntryView> {
    let request = SnapshotQueryRequest::ls(fx.dest.id.as_str(), &fx.snapshot_id, &fx.path(""));
    let Some(SnapshotQueryResultDto::Ls(ls)) = run_query(fx, &request).result else {
        panic!("ls result expected");
    };
    let mut entries: Vec<EntryView> = ls
        .entries
        .items
        .iter()
        .map(|e| {
            (
                e.name.clone(),
                e.entry_type.clone(),
                e.size,
                e.mtime.clone(),
            )
        })
        .collect();
    entries.sort();
    entries
}

fn listed_by_restic(fx: &RestoreFixture) -> Vec<EntryView> {
    let mut entries: Vec<EntryView> = restic_ls_nodes(
        &fx.rig.variant.bin,
        &fx.repo,
        &fx.password,
        &fx.snapshot_id,
        &fx.path(""),
    )
    .iter()
    .map(|n| {
        (
            n["name"].as_str().unwrap_or_default().to_string(),
            n["type"].as_str().unwrap_or_default().to_string(),
            n["size"].as_u64(),
            n["mtime"].as_str().map(str::to_string),
        )
    })
    .collect();
    entries.sort();
    entries
}

/// Restores `a.txt` of the fixture's snapshot into a new folder and returns the run's detail.
fn restore_into_new_folder(fx: &RestoreFixture, name: &str) -> (std::path::PathBuf, RunDetailDto) {
    let target = fx.new_dir(name);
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
    (target, detail)
}

/// AC-M4-07-1: a snapshot made with the restic CLI without a Kestic tag (a) is listed under
/// «unassigned» and (b) in no backup list.
#[test]
fn ac_m4_07_1_snapshot_without_kestic_tag_is_unassigned() {
    run_isolated_test(
        "ac_m4_07_1_snapshot_without_kestic_tag_is_unassigned",
        "KESTIC_AC_M4_07_1_INNER",
        |root| {
            for_each_tagged_variant(root, "M4F1", "", |fx, v| {
                let dto = list_destination(fx);
                assert_eq!(
                    unassigned_ids(&dto),
                    std::slice::from_ref(&fx.snapshot_id),
                    "(a) {}: unassigned",
                    v.label
                );
                assert_eq!(
                    dto.backups.iter().map(|b| b.count).sum::<u64>(),
                    0,
                    "(b) {}: counted for no backup: {:?}",
                    v.label,
                    dto.backups
                );
                let home = fx
                    .rig
                    .daemon
                    .client
                    .list_backup_snapshots(fx.backup.id.as_str())
                    .expect("ListBackupSnapshots");
                assert!(
                    home.current_snapshots.is_empty(),
                    "(b) {}: not in the list of «Home»: {:?}",
                    v.label,
                    home.current_snapshots
                );
            });
        },
    );
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read file")
}

/// AC-M4-03-1 on a foreign snapshot: browsing shows the entries of `restic ls --json` without
/// `restic mount`.
fn check_browse(fx: &RestoreFixture, label: &str) {
    let theirs = listed_by_restic(fx);
    assert!(!theirs.is_empty(), "{label}: the folder has entries");
    assert_eq!(listed_by_kestic(fx), theirs, "(a) AC-M4-03-1 {label}");
    assert!(
        fx.rig.wrapper.of('S', "mount").is_empty(),
        "(a) AC-M4-03-1 {label}: no restic mount"
    );
}

/// AC-M4-05-1 and -05-2: a new folder is preselected, and restoring into it writes `a.txt`
/// with identical content and ends `ok`. Returns the run's detail.
fn check_new_folder(fx: &RestoreFixture, label: &str) -> RunDetailDto {
    let (_, suggested) = fx.preview(&["a.txt"], None, RestoreOverwrite::Never);
    assert!(
        matches!(suggested.target.target, RestoreTarget::NewFolder { .. }),
        "(a) AC-M4-05-1 {label}: new folder preselected: {:?}",
        suggested.target.target
    );
    let (target, detail) = restore_into_new_folder(fx, "new");
    assert_eq!(
        read(&target.join("a.txt")),
        "hello",
        "(a) AC-M4-05-2 {label}: identical content"
    );
    assert_eq!(
        detail.run.status(),
        RunStatus::Ok,
        "(a) AC-M4-05-2 {label}: {detail:?}"
    );
    detail
}

/// AC-M4-05-4 and -05-7: at the original location the restore needs a preview; the preview
/// (a) dry-runs first, (b) sorts every file into the four outcomes, (c) changes nothing without
/// confirmation, and (d) tells «not overwritten» from «unchanged» with a second dry run with
/// `--overwrite always`, which an `always` preview does not need.
fn check_preview_first(fx: &RestoreFixture, label: &str) {
    // `a.txt` older and different, `docs/deep/y.txt` newer and different, `b.bin` as backed up
    // and `docs/x.txt` gone.
    fs::write(fx.src.join("a.txt"), "older local").expect("write a.txt");
    set_mtime(&fx.src.join("a.txt"), 1_000_000);
    fs::write(fx.src.join("docs/deep/y.txt"), "newer local").expect("write y.txt");
    set_mtime(&fx.src.join("docs/deep/y.txt"), 4_000_000_000);
    fs::remove_file(fx.src.join("docs/x.txt")).expect("remove x.txt");
    let before = tree_contents(&fx.src);

    let refused = fx
        .start_restore(&[], fx.original(), RestoreOverwrite::IfNewer, None)
        .expect_err("the original location needs a preview");
    assert_eq!(
        refused.code(),
        ServiceErrorCode::PreviewRequired,
        "(a) AC-M4-05-4 {label}: preview required"
    );
    let runs_before = fx.restore_calls().len();
    let (_, p) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::IfNewer);
    let calls = &fx.restore_calls()[runs_before..];
    assert!(
        !calls.is_empty() && calls.iter().all(|c| c.contains("--dry-run")),
        "(a) AC-M4-05-4 {label}: only dry runs: {calls:?}"
    );
    let o = outcomes(&p);
    assert_eq!(
        o.get("x.txt"),
        Some(&RestoreOutcome::New),
        "(b) AC-M4-05-4 {label}"
    );
    assert_eq!(
        o.get("a.txt"),
        Some(&RestoreOutcome::Overwritten),
        "(b) AC-M4-05-4 {label}"
    );
    assert_eq!(
        o.get("y.txt"),
        Some(&RestoreOutcome::Kept),
        "(b) AC-M4-05-4 {label}"
    );
    assert_eq!(
        o.get("b.bin"),
        Some(&RestoreOutcome::Identical),
        "(b) AC-M4-05-4 {label}"
    );
    assert_eq!(
        (
            p.new_files,
            p.overwritten_files,
            p.kept_files,
            p.identical_files
        ),
        (1, 1, 1, 1),
        "(b) AC-M4-05-4 {label}: counts"
    );
    assert_eq!(
        tree_contents(&fx.src),
        before,
        "(c) AC-M4-05-4/-05-7 {label}: nothing written without confirmation"
    );
    assert_eq!(
        calls.len(),
        2,
        "(d) AC-M4-05-4 {label}: two dry runs: {calls:?}"
    );
    assert!(
        calls[1].contains("--overwrite always"),
        "(d) AC-M4-05-4 {label}: second dry run with always: {calls:?}"
    );
    let runs_before = fx.restore_calls().len();
    fx.preview(&[], Some(fx.original()), RestoreOverwrite::Always);
    let calls = &fx.restore_calls()[runs_before..];
    assert_eq!(
        calls.len(),
        1,
        "(d) AC-M4-05-4 {label}: one dry run in mode always: {calls:?}"
    );
}

/// AC-M4-05-3: at the original location the mode stays `never`; a differing `a.txt` is «not
/// overwritten» and stays as it is.
fn check_kept_by_default(fx: &RestoreFixture, label: &str) {
    fs::write(fx.src.join("a.txt"), "changed locally").expect("change a.txt");
    let (preview_id, preview) =
        fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::default());
    assert_eq!(
        outcomes(&preview).get("a.txt"),
        Some(&RestoreOutcome::Kept),
        "(a) AC-M4-05-3 {label}: «not overwritten»"
    );
    let run_id = fx
        .start_restore(
            &["a.txt"],
            fx.original(),
            RestoreOverwrite::default(),
            Some(&preview_id),
        )
        .expect("StartRestore with preview");
    let detail = fx.wait_run(&run_id);
    assert_eq!(detail.run.status(), RunStatus::Ok, "{label}: {detail:?}");
    let args = &detail.run.commands().last().expect("restore command").args;
    let mode = args
        .iter()
        .position(|a| a == "--overwrite")
        .and_then(|i| args.get(i + 1));
    assert_eq!(
        mode.map(String::as_str),
        Some("never"),
        "(a) AC-M4-05-3 {label}: never: {args:?}"
    );
    assert_eq!(
        read(&fx.src.join("a.txt")),
        "changed locally",
        "(a) AC-M4-05-3 {label}: kept"
    );
}

/// AC-M4-05-5: `if-newer`, `if-changed` and `always` give the result of
/// `restic restore --overwrite <mode>`.
fn check_modes(fx: &RestoreFixture, label: &str) {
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
        let out = restic_cmd(&fx.rig.variant.bin, &fx.repo, &fx.password)
            .args(["restore", "--no-cache"])
            .arg(format!("{}:{}", fx.snapshot_id, fx.path("")))
            .arg("--target")
            .arg(&reference)
            .args(["--overwrite", arg, "--include=/a.txt"])
            .output()
            .expect("run restic restore");
        assert!(out.status.success(), "restic restore --overwrite {arg}");
        let (id, _) = fx.preview(&["a.txt"], Some(fx.original()), mode);
        let run_id = fx
            .start_restore(&["a.txt"], fx.original(), mode, Some(&id))
            .expect("StartRestore");
        assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Ok);
        assert_eq!(
            read(&fx.src.join("a.txt")),
            read(&reference.join("a.txt")),
            "(a) AC-M4-05-5 {label}: {arg} with local mtime {mtime}"
        );
    }
}

/// AC-M4-05-6: every restore call (a) has `--overwrite`, (b) with one of the four modes as
/// its value, never restic's default left implicit, and (c) carries neither `--sparse` nor
/// `--verify`.
fn check_overwrite_args(fx: &RestoreFixture, label: &str) {
    let calls = fx.restore_calls();
    assert!(!calls.is_empty(), "{label}: restores ran");
    for call in calls {
        let words: Vec<&str> = call.split_whitespace().collect();
        let flag = words.iter().position(|w| *w == "--overwrite");
        assert!(flag.is_some(), "(a) AC-M4-05-6 {label}: {call}");
        let mode = flag.and_then(|i| words.get(i + 1)).copied();
        assert!(
            matches!(mode, Some("never" | "if-newer" | "if-changed" | "always")),
            "(b) AC-M4-05-6 {label}: explicit mode {mode:?}: {call}"
        );
        assert!(!call.contains("--sparse"), "(c) AC-M4-05-6 {label}: {call}");
        assert!(!call.contains("--verify"), "(c) AC-M4-05-6 {label}: {call}");
    }
}

/// AC-M4-07-2: a foreign snapshot (a) is browsed and restored under the rules of AC-M4-03-1 and
/// AC-M4-05-1 to -05-7 (AC-M4-05-7: a cancelled confirmation leaves the target unchanged in
/// entries, content, permissions and mtime), and (b) its restore is a run of kind `Restore` of
/// the destination without a backup.
#[test]
fn ac_m4_07_2_foreign_snapshot_is_browsed_and_restored_like_any_other() {
    run_isolated_test(
        "ac_m4_07_2_foreign_snapshot_is_browsed_and_restored_like_any_other",
        "KESTIC_AC_M4_07_2_INNER",
        |root| {
            for_each_tagged_variant(root, "M4F2", "", |fx, v| {
                let label = v.label;
                check_browse(fx, label);
                let detail = check_new_folder(fx, label);
                check_preview_first(fx, label);
                assert_cancelled_confirmation_leaves_target_unchanged(fx, label);
                check_kept_by_default(fx, label);
                check_modes(fx, label);
                check_overwrite_args(fx, label);

                assert!(
                    matches!(detail.run.kind(), RunKind::Restore { .. }),
                    "(b) {label}: kind Restore: {:?}",
                    detail.run.kind()
                );
                assert_eq!(
                    detail.run.destination_id(),
                    &fx.dest.id,
                    "(b) {label}: run of the destination"
                );
                assert_eq!(
                    detail.run.backup_id(),
                    None,
                    "(b) {label}: without a backup"
                );
            });
        },
    );
}

/// AC-M4-07-3: metadata snapshots `kestic-meta:b1` and snapshots with `kestic:b1` are (a) never
/// listed under «unassigned».
#[test]
fn ac_m4_07_3_metadata_and_backup_snapshots_are_not_unassigned() {
    run_isolated_test(
        "ac_m4_07_3_metadata_and_backup_snapshots_are_not_unassigned",
        "KESTIC_AC_M4_07_3_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let fx = RestoreFixture::start(root, &variant, "M4F3", small_tree, |_| {});
                let meta_tag = format!("kestic-meta:{}", fx.backup.id);
                let meta = extra_snapshot(&fx, &meta_tag, "2026-11-15 12:05:00");
                let foreign = extra_snapshot(&fx, "", "2026-11-14 12:00:00");
                let dto = list_destination(&fx);
                let unassigned = unassigned_ids(&dto);
                assert!(
                    !unassigned.contains(&meta),
                    "(a) {}: metadata snapshot not unassigned: {unassigned:?}",
                    variant.label
                );
                assert!(
                    !unassigned.contains(&fx.snapshot_id),
                    "(a) {}: snapshot of the backup not unassigned: {unassigned:?}",
                    variant.label
                );
                assert_eq!(
                    unassigned,
                    [foreign],
                    "{}: only the foreign snapshot",
                    variant.label
                );
                fx.rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-07-4: a snapshot with `kestic:x9`, where `x9` is neither configured nor described by
/// a metadata snapshot, is (a) orphaned and (b) not unassigned.
#[test]
fn ac_m4_07_4_snapshot_of_an_unknown_backup_is_orphaned() {
    run_isolated_test(
        "ac_m4_07_4_snapshot_of_an_unknown_backup_is_orphaned",
        "KESTIC_AC_M4_07_4_INNER",
        |root| {
            for_each_tagged_variant(root, "M4F4", "kestic:x9", |fx, v| {
                let dto = list_destination(fx);
                assert_eq!(
                    orphaned_ids(&dto, "x9"),
                    std::slice::from_ref(&fx.snapshot_id),
                    "(a) {}: orphaned under x9: {:?}",
                    v.label,
                    dto.orphaned
                );
                assert!(
                    !unassigned_ids(&dto).contains(&fx.snapshot_id),
                    "(b) {}: not unassigned",
                    v.label
                );
            });
        },
    );
}

/// AC-M4-07-5: a snapshot with `kestic:x9` and a metadata snapshot `kestic-meta:x9` (x9 not
/// configured) is (a) not orphaned but listed with its described backup; (b) orphaned snapshots
/// are browsed and restored like foreign ones.
#[test]
fn ac_m4_07_5_described_backup_is_not_orphaned_and_orphaned_ones_restore() {
    run_isolated_test(
        "ac_m4_07_5_described_backup_is_not_orphaned_and_orphaned_ones_restore",
        "KESTIC_AC_M4_07_5_INNER",
        |root| {
            // The fixture's snapshot is orphaned (y7 has no metadata snapshot).
            for_each_tagged_variant(root, "M4F5", "kestic:y7", |fx, v| {
                let label = v.label;
                let described = extra_snapshot(fx, "kestic:x9", "2026-11-14 12:00:00");
                extra_snapshot(fx, "kestic-meta:x9", "2026-11-14 12:01:00");
                let dto = list_destination(fx);
                assert!(
                    orphaned_ids(&dto, "x9").is_empty(),
                    "(a) {label}: x9 is not orphaned: {:?}",
                    dto.orphaned
                );
                assert_eq!(
                    described_ids(&dto, "x9"),
                    std::slice::from_ref(&described),
                    "(a) {label}: listed with its described backup x9: {:?}",
                    dto.described
                );
                assert!(
                    !unassigned_ids(&dto).contains(&described),
                    "(a) {label}: not unassigned either"
                );
                assert_eq!(
                    orphaned_ids(&dto, "y7"),
                    std::slice::from_ref(&fx.snapshot_id),
                    "{label}: y7 is orphaned"
                );

                assert_eq!(
                    listed_by_kestic(fx),
                    listed_by_restic(fx),
                    "(b) {label}: an orphaned snapshot is browsed"
                );
                let (target, detail) = restore_into_new_folder(fx, "orphaned");
                assert_eq!(
                    fs::read_to_string(target.join("a.txt")).expect("a.txt restored"),
                    "hello",
                    "(b) {label}: an orphaned snapshot is restored"
                );
                assert_eq!(
                    detail.run.status(),
                    RunStatus::Ok,
                    "(b) {label}: {detail:?}"
                );
                assert_eq!(
                    detail.run.backup_id(),
                    None,
                    "(b) {label}: like a foreign one, without a backup"
                );
            });
        },
    );
}

/// AC-M4-07-6: showing, browsing, comparing, searching and restoring a foreign and an orphaned
/// snapshot (both restores end `ok`) (a) runs only `snapshots`, `ls`, `find`, `diff` and
/// `restore`, and (b) never `tag`, `forget` or `rewrite`.
#[test]
fn ac_m4_07_6_foreign_and_orphaned_snapshots_are_only_read() {
    run_isolated_test(
        "ac_m4_07_6_foreign_and_orphaned_snapshots_are_only_read",
        "KESTIC_AC_M4_07_6_INNER",
        |root| {
            for_each_tagged_variant(root, "M4F6", "", |fx, v| {
                let label = v.label;
                let orphaned = extra_snapshot(fx, "kestic:x9", "2026-11-14 12:00:00");
                let orphaned_note = extra_source(fx, "2026-11-14 12:00:00").join("note.txt");
                let older_foreign = extra_snapshot(fx, "", "2026-11-13 12:00:00");
                let entries_before = fx.rig.wrapper.entries().len();
                let dest = fx.dest.id.as_str();

                list_destination(fx);
                listed_by_kestic(fx);
                run_query(fx, &SnapshotQueryRequest::ls(dest, &orphaned, "/"));
                run_query(
                    fx,
                    &SnapshotQueryRequest::diff(dest, &older_foreign, &fx.snapshot_id),
                );
                run_query(
                    fx,
                    &SnapshotQueryRequest::diff(dest, &orphaned, &fx.snapshot_id),
                );
                run_query(
                    fx,
                    &SnapshotQueryRequest::find(dest, FindScope::Unassigned, "a.txt"),
                );
                run_query(
                    fx,
                    &SnapshotQueryRequest::find(
                        dest,
                        FindScope::Orphaned {
                            backup_id: "x9".to_string(),
                        },
                        "note",
                    ),
                );
                fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Never);
                let (_, foreign_run) = restore_into_new_folder(fx, "read-only");
                assert_eq!(
                    foreign_run.run.status(),
                    RunStatus::Ok,
                    "{label}: the foreign snapshot is restored: {foreign_run:?}"
                );
                let orphaned_run_id = fx
                    .rig
                    .daemon
                    .client
                    .start_restore(&RestoreRequest {
                        destination_id: dest.to_string(),
                        snapshot_id: orphaned.clone(),
                        selection: vec![orphaned_note.to_string_lossy().into_owned()],
                        target: RestoreTarget::NewFolder {
                            dir: fx
                                .new_dir("read-only-orphaned")
                                .to_string_lossy()
                                .into_owned(),
                        },
                        overwrite: RestoreOverwrite::Never,
                        preview_id: None,
                    })
                    .expect("StartRestore of the orphaned snapshot");
                let orphaned_run = fx.wait_run(&orphaned_run_id);
                assert_eq!(
                    orphaned_run.run.status(),
                    RunStatus::Ok,
                    "{label}: the orphaned snapshot is restored: {orphaned_run:?}"
                );
                let restores = fx.restore_calls();
                for (id, which) in [(&fx.snapshot_id, "foreign"), (&orphaned, "orphaned")] {
                    assert!(
                        restores
                            .iter()
                            .any(|c| c.contains(&format!("{id}:")) && !c.contains("--dry-run")),
                        "{label}: restic restore ran for the {which} snapshot: {restores:?}"
                    );
                }

                let started: Vec<String> = fx.rig.wrapper.entries()[entries_before..]
                    .iter()
                    // `restic version` only probes the binary and reaches no repository.
                    .filter(|e| e.kind == 'S' && e.sub != "version")
                    .map(|e| e.sub.clone())
                    .collect();
                for (sub, wanted) in [
                    ("snapshots", "show"),
                    ("ls", "browse"),
                    ("diff", "compare"),
                    ("find", "search"),
                    ("restore", "restore"),
                ] {
                    assert!(
                        started.iter().any(|s| s == sub),
                        "{label}: {wanted} ran `{sub}`: {started:?}"
                    );
                }
                assert!(
                    started
                        .iter()
                        .all(|s| READ_ONLY_COMMANDS.contains(&s.as_str())),
                    "(a) {label}: only snapshots, ls, find, diff and restore: {started:?}"
                );
                for forbidden in ["tag", "forget", "rewrite"] {
                    assert!(
                        !started.iter().any(|s| s == forbidden),
                        "(b) {label}: never `{forbidden}`: {started:?}"
                    );
                }
            });
        },
    );
}
