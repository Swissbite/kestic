// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `run_texts`: run detail page of a maintenance run.

use super::*;
use crate::qt_bridge::ffi::format_decimal;
use kestic_core::clock::FakeClock;
use kestic_core::model::{
    Backup, CheckSummary, Destination, DestinationKind, MaintenanceForget, Source,
};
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
    run.maintenance = stats;
    clock.advance(Duration::from_secs(6));
    run.finish(&clock, RunStatus::Ok, Some(0));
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
    let started = format_datetime_display(run.started_at);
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
    let mut warned = maintenance_run(Some(stats));
    warned.status = RunStatus::Warning;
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
    run.stats = Some(kestic_core::model::RunStats {
        files_new: 3,
        snapshot_id: Some(SNAP_A.to_string()),
        ..Default::default()
    });
    run.commands = vec![
        record(&["backup", "--json"], run.started_at),
        record(
            &["forget", "--tag", "kestic:x", "--dry-run", "--no-lock"],
            run.started_at,
        ),
        record(forget_args, run.started_at),
    ];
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
    without.stats.as_mut().expect("stats").snapshot_id = None;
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
    preview_only.commands.pop();
    assert_eq!(
        backup_result_lines(&preview_only).len(),
        2,
        "(b) the plan alone removes nothing"
    );
    let mut failed = backup_run_with_retention(&["forget", SNAP_B]);
    failed.commands.last_mut().expect("forget").exit_code = 1;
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
    run.finish(&clock, RunStatus::Ok, Some(0));

    let started = format_datetime_display(run.started_at);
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
