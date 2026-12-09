// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `run_texts`: run detail page of a maintenance run.

use super::*;
use crate::qt_bridge::ffi::{format_count, format_decimal};
use kestic_core::clock::FakeClock;
use kestic_core::model::{
    Backup, CheckSummary, Destination, DestinationKind, MaintenanceForget, RestoreStats,
    SnapshotId, Source,
};
use kestic_core::mount::current_home_dir;
use std::time::Duration;
use time::macros::datetime;

fn sample_backup() -> Backup {
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/nas".into(),
        },
    )
    .expect("dest");
    Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("backup")
}

fn maintenance_run(stats: Option<MaintenanceStats>) -> Run {
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let mut run = Run::new_maintenance(&clock, sample_backup().destination_id).expect("run");
    if let Some(stats) = stats {
        run.set_maintenance_stats(stats).expect("maintenance stats");
    }
    clock.advance(Duration::from_secs(6));
    run.finish_ok(&clock, Some(0)).expect("ok");
    run
}

fn full_stats(backup_id: &BackupId) -> MaintenanceStats {
    MaintenanceStats {
        forgets: vec![MaintenanceForget {
            backup_id: backup_id.clone(),
            removed_snapshots: Some(2),
        }],
        pruned: true,
        freed_bytes: Some(1_262_485),
        checked: true,
        check: Some(CheckSummary::default()),
    }
}

/// AC-M3-05-9 (a): the page title of a maintenance run reads «Maintenance on …»; a backup run
/// keeps «Run on …».
#[test]
fn ac_m3_05_9_a_maintenance_title_names_the_run_kind() {
    let backup = sample_backup();
    let run = maintenance_run(None);
    let started = format_datetime_display(run.started_at());
    assert_eq!(run_detail_title(&run), format!("Maintenance on {started}"));
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let backup_run = Run::new_backup(&clock, &backup).expect("run");
    assert_eq!(run_detail_title(&backup_run), format!("Run on {started}"));
}

/// AC-M3-05-9 (b): the status of a successful maintenance run names its steps: both, only clean
/// up or only verify; neither or no recorded result gives «Completed».
#[test]
fn ac_m3_05_9_b_maintenance_status_names_completed_steps() {
    let with = |pruned, checked| {
        run_status(&maintenance_run(Some(MaintenanceStats {
            pruned,
            checked,
            ..MaintenanceStats::default()
        })))
        .0
    };
    assert_eq!(
        with(true, true),
        "Cleaned up and verified",
        "(b) both steps"
    );
    assert_eq!(with(true, false), "Cleaned up", "(b) only clean up");
    assert_eq!(with(false, true), "Verified", "(b) only verify");
    assert_eq!(with(false, false), "Completed", "(b) only forget");
    assert_eq!(
        run_status(&maintenance_run(None)).0,
        "Completed",
        "(b) old run without result"
    );
}

/// AC-M3-05-9 (c): below the status a maintenance run shows its destination, not «… added».
#[test]
fn ac_m3_05_9_c_maintenance_subtitle_is_the_destination() {
    let run = maintenance_run(None);
    assert_eq!(run_detail_subtitle(&run, None, "NAS"), "NAS");
}

/// AC-M3-05-9 (d), (e), (f): the «Result» tab lists (d) the removed snapshots per backup, (e) the
/// space prune freed and (f) the check result. Also: one removed snapshot uses the singular,
/// without forget it says that no snapshot was removed, and a deleted backup is named as deleted.
#[test]
fn ac_m3_05_9_maintenance_result_lists_removed_snapshots_freed_space_and_check() {
    let backup = sample_backup();
    let names = |id: &BackupId| (id == &backup.id).then(|| backup.name.clone());
    let mut stats = full_stats(&backup.id);
    let text = run_result_summary(&maintenance_run(Some(stats.clone())), &names, "NAS");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some("Documents: 2 snapshots removed"),
        "(d)"
    );
    // Sizes carry the decimal separator of the test's locale.
    let freed = format!("Clean up: {} MB freed", format_decimal(1.3, 1));
    assert_eq!(lines.get(1).copied(), Some(freed.as_str()), "(e)");
    assert_eq!(
        lines.get(2).copied(),
        Some("Verify: no errors found"),
        "(f)"
    );

    stats.forgets[0].removed_snapshots = Some(1);
    let single = run_result_summary(&maintenance_run(Some(stats.clone())), &names, "NAS");
    assert!(
        single.starts_with("Documents: 1 snapshot removed\n"),
        "singular: {single}"
    );

    stats.forgets.clear();
    let none = run_result_summary(&maintenance_run(Some(stats.clone())), &names, "NAS");
    assert!(
        none.starts_with("No snapshots removed."),
        "without forget: {none}"
    );

    stats.forgets.push(MaintenanceForget {
        backup_id: BackupId::generate().expect("id"),
        removed_snapshots: Some(3),
    });
    let deleted = run_result_summary(&maintenance_run(Some(stats)), &names, "NAS");
    assert!(
        deleted.starts_with("Deleted backup: 3 snapshots removed"),
        "deleted backup: {deleted}"
    );
}

/// A check that found errors names their number (singular for one).
#[test]
fn finding1_maintenance_result_counts_check_errors() {
    let backup = sample_backup();
    let mut stats = full_stats(&backup.id);
    stats.checked = false;
    stats.check = Some(CheckSummary { num_errors: 1 });
    let text = run_result_summary(&maintenance_run(Some(stats)), &|_| None, "NAS");
    assert!(text.ends_with("Verify: 1 error found"), "{text}");
}

/// The «Result» tab claims nothing it does not know: (a) a forget without a readable count names
/// no number; (b) after a failed forget (run `Warning`) it does not say that no snapshot was
/// removed; (c) a run that is still active shows no result yet; (d) without a readable size from
/// prune it names no freed space.
#[test]
fn finding1_maintenance_result_claims_nothing_unknown() {
    let backup = sample_backup();
    let names = |id: &BackupId| (id == &backup.id).then(|| backup.name.clone());
    let mut stats = full_stats(&backup.id);
    stats.forgets[0].removed_snapshots = None;
    let unknown = run_result_summary(&maintenance_run(Some(stats.clone())), &names, "NAS");
    assert!(
        unknown.starts_with("Documents: snapshots removed\n"),
        "(a) {unknown}"
    );

    stats.forgets.clear();
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let mut warned = Run::new_maintenance(&clock, backup.destination_id.clone()).expect("run");
    warned
        .set_maintenance_stats(stats)
        .expect("maintenance stats");
    clock.advance(Duration::from_secs(6));
    warned
        .finish_warning(&clock, Some(1), None)
        .expect("warning");
    assert_eq!(
        run_result_summary(&warned, &names, "NAS"),
        format!(
            "Clean up: {} MB freed\nVerify: no errors found",
            format_decimal(1.3, 1)
        ),
        "(b)"
    );

    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let active = Run::new_maintenance(&clock, backup.destination_id.clone()).expect("run");
    assert_eq!(run_result_summary(&active, &names, "NAS"), "", "(c)");

    let mut no_size = full_stats(&backup.id);
    no_size.freed_bytes = None;
    let text = run_result_summary(&maintenance_run(Some(no_size)), &names, "NAS");
    assert_eq!(
        text, "Documents: 2 snapshots removed\nVerify: no errors found",
        "(d)"
    );
}

const SNAP_A: &str = "aaaaaaaa11111111111111111111111111111111111111111111111111111111";
const SNAP_B: &str = "bbbbbbbb22222222222222222222222222222222222222222222222222222222";
const SNAP_C: &str = "cccccccc33333333333333333333333333333333333333333333333333333333";

fn record(args: &[&str], started_at: time::OffsetDateTime) -> kestic_core::model::CommandRecord {
    kestic_core::model::CommandRecord {
        executable: "restic".into(),
        args: args.iter().map(|a| (*a).to_string()).collect(),
        env_keys: Vec::new(),
        started_at,
        duration_ms: 1000,
        exit_code: 0,
    }
}

fn backup_run_with_retention(forget_args: &[&str]) -> Run {
    let backup = sample_backup();
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    run.set_backup_stats(kestic_core::model::RunStats {
        files_new: 3,
        snapshot_id: Some(SnapshotId::parse(SNAP_A).expect("snapshot id")),
        ..Default::default()
    })
    .expect("backup stats");
    run.set_commands(vec![
        record(&["backup", "--json"], run.started_at()),
        record(
            &["forget", "--tag", "kestic:x", "--dry-run", "--no-lock"],
            run.started_at(),
        ),
        record(forget_args, run.started_at()),
    ]);
    run
}

fn backup_result_lines(run: &Run) -> Vec<String> {
    run_result_summary(run, &|_| None, "NAS")
        .lines()
        .map(str::to_string)
        .collect()
}

/// AC-M6-50-1 (a): the result of a backup run names the snapshot it created by its short ID.
#[test]
fn ac_m6_50_1_a_result_names_the_created_snapshot() {
    let run = backup_run_with_retention(&["forget", SNAP_B]);
    let lines = backup_result_lines(&run);
    assert_eq!(
        lines.get(1).map(String::as_str),
        Some("Snapshot created: aaaaaaaa"),
        "(a) {lines:?}"
    );
    let mut without = run;
    let mut stats = without.stats().cloned().expect("stats");
    stats.snapshot_id = None;
    without.set_backup_stats(stats).expect("backup stats");
    assert!(
        !run_result_summary(&without, &|_| None, "NAS").contains("Snapshot created"),
        "(a) no ID, no claim"
    );
}

/// AC-M6-50-1 (b): the result names the snapshots `forget` removed (count and short IDs); a run
/// whose `forget` did not run, or only previewed, removes none and says nothing.
#[test]
fn ac_m6_50_1_b_result_names_the_removed_snapshots() {
    let run = backup_run_with_retention(&["forget", SNAP_B, SNAP_C]);
    let lines = backup_result_lines(&run);
    assert_eq!(
        lines.get(2).map(String::as_str),
        Some("2 snapshots removed: bbbbbbbb, cccccccc"),
        "(b) {lines:?}"
    );
    let single = backup_run_with_retention(&["forget", SNAP_B]);
    assert_eq!(
        backup_result_lines(&single).get(2).map(String::as_str),
        Some("1 snapshot removed: bbbbbbbb"),
        "(b) singular"
    );
    let mut preview_only = backup_run_with_retention(&["forget", SNAP_B]);
    let mut cmds = preview_only.commands().to_vec();
    cmds.pop();
    preview_only.set_commands(cmds);
    assert_eq!(
        backup_result_lines(&preview_only).len(),
        2,
        "(b) the plan alone removes nothing"
    );
    let mut failed = backup_run_with_retention(&["forget", SNAP_B]);
    let mut cmds = failed.commands().to_vec();
    cmds.last_mut().expect("forget").exit_code = 1;
    failed.set_commands(cmds);
    assert_eq!(
        backup_result_lines(&failed).len(),
        2,
        "(b) a forget that failed removed nothing"
    );
}

/// AC-M6-50-1 (c): the command list carries the start time of each command.
#[test]
fn ac_m6_50_1_c_command_meta_shows_the_start_time() {
    let rec = record(&["backup"], datetime!(2026-11-21 15:25:07 UTC));
    let meta = command_meta(&rec);
    let started = crate::time_texts::format_datetime_display(rec.started_at);
    assert!(meta.contains(&started), "(c) {meta}");
    assert!(meta.contains("Exit code 0"), "(c) exit code stays: {meta}");
}

/// Issue #376 (AC #376-2): detail page of a `RunKind::Meta` with a backup reference shows
/// «Description on …», «Saved» status, and the affected backup and destination in subtitle and
/// Result tab.
#[test]
fn issue_376_2_meta_run_detail_texts() {
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let backup = sample_backup();
    let mut run = Run::new_meta(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
    )
    .expect("meta run");
    clock.advance(Duration::from_secs(2));
    run.finish_ok(&clock, Some(0)).expect("ok");

    let started = format_datetime_display(run.started_at());
    assert_eq!(
        run_detail_title(&run),
        format!("Description on {started}"),
        "meta run detail title"
    );
    assert_eq!(run_status(&run).0, "Saved", "meta run detail status");
    assert_eq!(
        run_detail_subtitle(&run, Some("Documents"), "NAS"),
        "Documents · NAS",
        "meta run detail subtitle names backup and destination"
    );
    let names = |id: &BackupId| (id == &backup.id).then(|| "Documents".to_string());
    assert_eq!(
        run_result_summary(&run, &names, "NAS"),
        "Backup: Documents\nDestination: NAS",
        "meta run Result tab names affected backup and destination"
    );
    assert_eq!(
        run_result_summary(&run, &|_| None, "NAS"),
        "Backup: Deleted backup\nDestination: NAS",
        "deleted backup is named as deleted"
    );

    let adopt_run = Run::new_meta(&clock, backup.destination_id, None).expect("adopt meta");
    assert_eq!(
        run_detail_subtitle(&adopt_run, None, "NAS"),
        "NAS",
        "destination-level meta run subtitle is the destination"
    );
}

fn restore_run(backup_id: Option<BackupId>, stats: Option<RestoreStats>) -> Run {
    let clock = FakeClock::new(datetime!(2026-12-07 17:40:00 UTC));
    let dest = sample_backup().destination_id;
    let mut run = Run::new_restore(&clock, dest, backup_id).expect("restore run");
    if let Some(stats) = stats {
        run.set_restore_stats(stats).expect("restore stats");
    }
    clock.advance(Duration::from_secs(345));
    run.finish_ok(&clock, Some(0)).expect("ok");
    run
}

/// Issue #497 (#497-1): detail title reads «Restore on …» and status reads «Restored» for Ok.
#[test]
fn issue_497_restore_title_and_status() {
    let backup = sample_backup();
    let run = restore_run(Some(backup.id), None);
    let started = format_datetime_display(run.started_at());

    assert_eq!(
        run_detail_title(&run),
        format!("Restore on {started}"),
        "(b) restore detail title"
    );
    assert_eq!(
        run_status(&run),
        ("Restored".to_string(), "state-ok", "positive"),
        "(a) restore detail status"
    );
}

/// Issue #497 (#497-2): restore detail subtitle shows restored bytes (never «0 B added»), or
/// falls back to destination / kind name when restore stats are absent or 0 B.
#[test]
fn issue_497_restore_detail_subtitle() {
    let backup = sample_backup();
    let with_bytes = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            files_new: 621_041,
            bytes_restored: 1_262_485,
            target_dir: "/tmp/out".into(),
            ..Default::default()
        }),
    );
    let expected_size = format!("{} MB", format_decimal(1.3, 1));
    assert_eq!(
        run_detail_subtitle(&with_bytes, Some("Projects"), "NAS"),
        format!("Restore Projects · {expected_size} restored"),
        "(a) backup restore with bytes"
    );
    assert_eq!(
        run_detail_subtitle(&with_bytes, None, "NAS"),
        format!("Restore NAS · {expected_size} restored"),
        "(a) unassigned restore with bytes"
    );

    let zero_bytes = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            files_new: 1,
            bytes_restored: 0,
            target_dir: "/tmp/out".into(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_detail_subtitle(&zero_bytes, Some("Projects"), "NAS"),
        "Restore Projects · NAS",
        "(b) backup restore with 0 bytes names destination instead of 0 B added"
    );
    assert_eq!(
        run_detail_subtitle(&zero_bytes, None, "NAS"),
        "Restore NAS",
        "(b) unassigned restore with 0 bytes does not duplicate destination"
    );

    let no_stats = restore_run(Some(backup.id), None);
    assert_eq!(
        run_detail_subtitle(&no_stats, Some("Projects"), "NAS"),
        "Restore Projects · NAS",
        "(b) restore without stats names destination"
    );
    assert_eq!(
        run_detail_subtitle(&no_stats, None, "NAS"),
        "Restore NAS",
        "(b) unassigned restore without stats avoids duplicate destination"
    );
}

/// Issue #497 (#497-3a): Result tab for a restore run with `RestoreStats` shows file counts
/// (new, overwritten, not overwritten when > 0, singular/plural), restored bytes, home-shortened
/// target folder, backup name (or deleted / omitted for unassigned), and destination.
#[test]
fn issue_497_restore_result_summary_with_stats() {
    let backup = sample_backup();
    let names = |id: &BackupId| (id == &backup.id).then(|| "Projects".to_string());
    let home = current_home_dir().expect("home dir");
    let home_str = home.to_string_lossy();
    let under_home = format!("{home_str}/Restored/Projects 2026-12-07 17-40");

    let full = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            files_new: 10,
            files_overwritten: 5,
            files_kept: 3,
            bytes_restored: 1_262_485,
            target_dir: under_home,
            ..Default::default()
        }),
    );
    let expected_size = format!("{} MB", format_decimal(1.3, 1));
    assert_eq!(
        run_result_summary(&full, &names, "NAS"),
        format!(
            "10 new files · 5 files overwritten · 3 files not overwritten · {expected_size} restored\nFolder: ~/Restored/Projects 2026-12-07 17-40\nBackup: Projects\nDestination: NAS"
        ),
        "(a) full restore stats with home-shortened folder"
    );

    let singular = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            files_new: 1,
            files_overwritten: 1,
            files_kept: 1,
            bytes_restored: 512,
            target_dir: "/tmp/restore-out".into(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&singular, &|_| None, "NAS"),
        "1 new file · 1 file overwritten · 1 file not overwritten · 512 B restored\nFolder: /tmp/restore-out\nBackup: Deleted backup\nDestination: NAS",
        "(a) singular forms, non-home path unchanged, deleted backup labelled"
    );

    // Unassigned snapshot restore omits Backup line; sibling home prefix must not become `~2`.
    let sibling = format!("{home_str}2/Restored");
    let unassigned = restore_run(
        None,
        Some(RestoreStats {
            files_new: 621_041,
            bytes_restored: 2_000,
            target_dir: sibling.clone(),
            ..Default::default()
        }),
    );
    let count_str = format_count(621_041);
    assert_eq!(
        run_result_summary(&unassigned, &names, "NAS"),
        format!("{count_str} new files · 2 KB restored\nFolder: {sibling}\nDestination: NAS"),
        "(a) unassigned restore omits Backup line and leaves sibling prefix untouched"
    );

    // Exact home path (with or without trailing slash) shortens to `~`.
    let exact_home = restore_run(
        None,
        Some(RestoreStats {
            files_new: 2,
            bytes_restored: 100,
            target_dir: home_str.to_string(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&exact_home, &names, "NAS"),
        "2 new files · 100 B restored\nFolder: ~\nDestination: NAS",
        "(a) exact home dir shortens to ~"
    );

    let home_trailing_slash = restore_run(
        None,
        Some(RestoreStats {
            files_new: 2,
            bytes_restored: 100,
            target_dir: format!("{home_str}/"),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&home_trailing_slash, &names, "NAS"),
        "2 new files · 100 B restored\nFolder: ~\nDestination: NAS",
        "(a) home dir with trailing slash shortens to ~"
    );

    // Trailing space in a directory name under home is preserved, never trimmed into `~/`.
    let trailing_space = restore_run(
        None,
        Some(RestoreStats {
            files_new: 1,
            bytes_restored: 50,
            target_dir: format!("{home_str}/ "),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&trailing_space, &names, "NAS"),
        "1 new file · 50 B restored\nFolder: ~/ \nDestination: NAS",
        "(a) trailing space in folder name is preserved"
    );

    // Paths containing `..` traversal components are never shortened to `~`.
    let parent_traversal = format!("{home_str}/../etc");
    let traversal_run = restore_run(
        None,
        Some(RestoreStats {
            files_new: 1,
            bytes_restored: 50,
            target_dir: parent_traversal.clone(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&traversal_run, &names, "NAS"),
        format!("1 new file · 50 B restored\nFolder: {parent_traversal}\nDestination: NAS"),
        "(a) parent-directory traversal is not shortened"
    );
}

/// Issue #497 (#497-3b, #497-3c): empty counts, kept-only counts, active running/pending
/// restores, and ended restores without `RestoreStats`.
#[test]
fn issue_497_restore_result_summary_edge_cases_and_none() {
    let backup = sample_backup();
    let names = |id: &BackupId| (id == &backup.id).then(|| "Projects".to_string());

    let kept_only = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            files_kept: 4,
            target_dir: "/tmp/existing".into(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&kept_only, &names, "NAS"),
        "4 files not overwritten\nFolder: /tmp/existing\nBackup: Projects\nDestination: NAS",
        "(b) kept-only restore omits 0 B restored"
    );

    let zero = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            target_dir: "/tmp/empty".into(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&zero, &names, "NAS"),
        "0 files restored\nFolder: /tmp/empty\nBackup: Projects\nDestination: NAS",
        "(b) zero files restored"
    );

    let empty_file_ok = restore_run(
        Some(backup.id.clone()),
        Some(RestoreStats {
            files_new: 1,
            bytes_restored: 0,
            target_dir: "/tmp/docs".into(),
            ..Default::default()
        }),
    );
    assert_eq!(
        run_result_summary(&empty_file_ok, &names, "NAS"),
        "1 new file · 0 B restored\nFolder: /tmp/docs\nBackup: Projects\nDestination: NAS",
        "(b) completed empty-file restore reports 0 B restored"
    );

    // Failed restore before restic ran must not claim preview `files_kept` as an outcome.
    let clock = FakeClock::new(datetime!(2026-12-07 17:40:00 UTC));
    let mut failed_with_preview = Run::new_restore(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
    )
    .expect("restore run");
    failed_with_preview
        .set_restore_stats(RestoreStats {
            files_kept: 4,
            target_dir: "/tmp/docs".into(),
            ..Default::default()
        })
        .expect("restore stats");
    failed_with_preview
        .finish_error(&clock, Some(1), None)
        .expect("error");
    assert_eq!(
        run_result_summary(&failed_with_preview, &names, "NAS"),
        "0 files restored\nFolder: /tmp/docs\nBackup: Projects\nDestination: NAS",
        "(b) failed restore omits preview files_kept"
    );

    // Cancelled/failed partial restore without summary bytes must not claim `0 B restored`.
    let mut cancelled_partial = Run::new_restore(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
    )
    .expect("restore run");
    cancelled_partial
        .set_restore_stats(RestoreStats {
            files_new: 2,
            files_kept: 3,
            bytes_restored: 0,
            target_dir: "/tmp/docs".into(),
            ..Default::default()
        })
        .expect("restore stats");
    cancelled_partial
        .finish_cancelled(&clock, None)
        .expect("cancelled");
    assert_eq!(
        run_result_summary(&cancelled_partial, &names, "NAS"),
        "2 new files\nFolder: /tmp/docs\nBackup: Projects\nDestination: NAS",
        "(b) partial cancelled restore omits 0 B restored and preview files_kept"
    );

    let pending = Run::new_pending_restore(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
        kestic_core::model::PendingReason::Queued,
    )
    .expect("pending restore");
    assert_eq!(
        run_result_summary(&pending, &names, "NAS"),
        "",
        "(c) pending restore has empty result"
    );

    let mut running = pending;
    running.start(&clock).expect("start");
    assert_eq!(
        run_result_summary(&running, &names, "NAS"),
        "",
        "(c) running restore has empty result"
    );

    let ended_without_stats = restore_run(Some(backup.id.clone()), None);
    assert_eq!(
        run_result_summary(&ended_without_stats, &names, "NAS"),
        "No restore statistics recorded for this run.",
        "(c) ended restore without stats shows fallback"
    );
}

/// AC-M7-496-3 (b, c): an active (`Running` or `Pending`) restore run with a recorded
/// `target_dir` shows its folder, optional backup and destination without premature file counts;
/// one without `target_dir` keeps the result tab empty.
#[test]
fn ac_m7_496_3_active_restore_shows_target_folder_without_counts() {
    let backup = sample_backup();
    let names = |id: &BackupId| (id == &backup.id).then(|| "Projects".to_string());
    let clock = FakeClock::new(datetime!(2026-12-07 17:40:00 UTC));

    let mut running = Run::new_restore(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
    )
    .expect("running restore");
    running
        .set_restore_stats(RestoreStats {
            target_dir: "/tmp/restoring-here".into(),
            ..Default::default()
        })
        .expect("restore stats");
    let summary = run_result_summary(&running, &names, "NAS");
    assert_eq!(
        summary, "Folder: /tmp/restoring-here\nBackup: Projects\nDestination: NAS",
        "(b) running restore shows folder, backup and destination"
    );
    assert!(
        !summary.contains("0 files restored"),
        "(b) running restore must not show premature 0 files restored"
    );

    let mut pending = Run::new_pending_restore(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
        kestic_core::model::PendingReason::Queued,
    )
    .expect("pending restore");
    pending
        .set_restore_stats(RestoreStats {
            target_dir: "/tmp/restoring-here".into(),
            ..Default::default()
        })
        .expect("restore stats");
    assert_eq!(
        run_result_summary(&pending, &names, "NAS"),
        "Folder: /tmp/restoring-here\nBackup: Projects\nDestination: NAS",
        "(b) pending restore shows folder, backup and destination"
    );

    let mut unassigned =
        Run::new_restore(&clock, backup.destination_id, None).expect("unassigned running restore");
    unassigned
        .set_restore_stats(RestoreStats {
            target_dir: "/tmp/unassigned-restore".into(),
            ..Default::default()
        })
        .expect("restore stats");
    assert_eq!(
        run_result_summary(&unassigned, &names, "NAS"),
        "Folder: /tmp/unassigned-restore\nDestination: NAS",
        "(b) unassigned running restore omits Backup line"
    );

    let mut blank_target = running;
    blank_target
        .set_restore_stats(RestoreStats {
            target_dir: "   ".into(),
            ..Default::default()
        })
        .expect("restore stats");
    assert_eq!(
        run_result_summary(&blank_target, &names, "NAS"),
        "",
        "(c) running restore with blank target_dir keeps result tab empty"
    );
}

/// Issue #497 (#497-4): under a German GUI locale (`LANG=en_US.UTF-8`, `LANGUAGE=de`), all
/// restore detail texts translate through the compiled `kestic.mo` catalog using Swiss-German
/// (no `ß`, restore folder labelled «Ordner»).
#[test]
fn issue_497_restore_texts_translate_in_german_gui_locale() {
    const CHILD: &str = "KESTIC_TEST_RESTORE_TEXTS_DE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
        cxx_kde_frameworks::ki18n::KLocalizedString::set_application_domain(
            &cxx_qt_lib::QByteArray::from("kestic"),
        );
        let backup = sample_backup();
        let names = |id: &BackupId| (id == &backup.id).then(|| "Projects".to_string());
        let run = restore_run(
            Some(backup.id.clone()),
            Some(RestoreStats {
                files_new: 2,
                files_overwritten: 1,
                files_kept: 3,
                bytes_restored: 512,
                target_dir: "/tmp/out".into(),
                ..Default::default()
            }),
        );
        let started = format_datetime_display(run.started_at());
        assert_eq!(
            run_detail_title(&run),
            format!("Wiederherstellung vom {started}"),
            "(de) title"
        );
        assert_eq!(run_status(&run).0, "Wiederhergestellt", "(de) status");
        assert_eq!(
            run_detail_subtitle(&run, Some("Projects"), "NAS"),
            "Wiederherstellung Projects · 512 B wiederhergestellt",
            "(de) subtitle"
        );
        assert_eq!(
            run_result_summary(&run, &names, "NAS"),
            "2 neue Dateien · 1 Datei überschrieben · 3 Dateien nicht überschrieben · 512 B wiederhergestellt\nOrdner: /tmp/out\nBackup: Projects\nZiel: NAS",
            "(de) result summary"
        );
        let no_stats = restore_run(Some(backup.id.clone()), None);
        assert_eq!(
            run_result_summary(&no_stats, &names, "NAS"),
            "Für diesen Wiederherstellungslauf sind keine Statistiken gespeichert.",
            "(de) ended without stats"
        );
        let clock = FakeClock::new(datetime!(2026-12-07 17:40:00 UTC));
        let mut active = Run::new_restore(&clock, backup.destination_id, Some(backup.id.clone()))
            .expect("active run");
        active
            .set_restore_stats(RestoreStats {
                target_dir: "/tmp/out".into(),
                ..Default::default()
            })
            .expect("restore stats");
        assert_eq!(
            run_result_summary(&active, &names, "NAS"),
            "Ordner: /tmp/out\nBackup: Projects\nZiel: NAS",
            "(de) AC-M7-496-3 running restore shows Ordner without counts"
        );
        return;
    }

    let dev_locale_dir = std::path::PathBuf::from(env!("KESTIC_DEV_LOCALE_DIR"));
    let data_root = dev_locale_dir
        .parent()
        .expect("KESTIC_DEV_LOCALE_DIR has parent data root");
    let exe = std::env::current_exe().expect("test binary");
    let output = std::process::Command::new(exe)
        .args([
            "--exact",
            "run::run_texts::tests::issue_497_restore_texts_translate_in_german_gui_locale",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("XDG_DATA_DIRS", data_root)
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", "de")
        .env_remove("LC_ALL")
        .output()
        .expect("child test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "child failed:\n{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "child ran the check: {stdout}");
}
