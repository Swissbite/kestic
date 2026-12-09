// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `announcements`: which run changes a screen reader hears (AC-M6-41-10).

use super::*;
use kestic_core::clock::FakeClock;
use kestic_core::model::{Backup, Destination, DestinationKind, Source};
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

fn finish_with_status(run: &mut Run, clock: &FakeClock, status: RunStatus) {
    match status {
        RunStatus::Pending => run
            .defer_to_pending(clock, kestic_core::model::PendingReason::Queued, None)
            .expect("defer"),
        RunStatus::Running => {}
        RunStatus::Ok => run.finish_ok(clock, Some(0)).expect("ok"),
        RunStatus::Warning => run.finish_warning(clock, Some(3), None).expect("warning"),
        RunStatus::Error => run.finish_error(clock, Some(1), None).expect("error"),
        RunStatus::Cancelled => run.finish_cancelled(clock, None).expect("cancelled"),
        RunStatus::Interrupted => run
            .finish_interrupted(clock, None, None)
            .expect("interrupted"),
    }
}

fn run(backup: &Backup, status: RunStatus) -> Run {
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let mut run = Run::new_backup(&clock, backup).expect("run");
    finish_with_status(&mut run, &clock, status);
    run
}

fn summary(backup: &Backup, last: Option<&Run>, active: Option<&Run>) -> BackupSummaryDto {
    summary_with_cause(backup, last, active, None)
}

fn summary_with_cause(
    backup: &Backup,
    last: Option<&Run>,
    active: Option<&Run>,
    error_kind: Option<&str>,
) -> BackupSummaryDto {
    serde_json::from_value(serde_json::json!({
        "backup": backup,
        "revision": "r",
        "destination_name": "NAS",
        "last_run": last,
        "active_run": active,
        "availability": {
            "backup_id": backup.id.as_str(),
            "source_available": true,
            "destination_available": true,
            "available": true,
            "blocked_reason": null,
        },
        "has_error": last.is_some_and(|r| r.status() == RunStatus::Error),
        "error_kind": error_kind,
        "is_overdue": false,
        "error_action": null,
        "unreadable_files": [],
    }))
    .expect("summary")
}

fn messages(said: &[Announcement]) -> Vec<(String, bool)> {
    said.iter()
        .map(|a| (a.message.clone(), a.assertive))
        .collect()
}

#[test]
fn ac_m6_41_10_first_state_is_not_announced() {
    let backup = sample_backup();
    let running = run(&backup, RunStatus::Running);
    let mut announcer = RunAnnouncer::default();
    let said = announcer.observe(&[summary(&backup, None, Some(&running))]);
    assert!(said.is_empty(), "first state announced: {said:?}");
}

#[test]
fn ac_m6_41_10_start_and_end_are_polite() {
    let backup = sample_backup();
    let mut announcer = RunAnnouncer::default();
    announcer.observe(&[summary(&backup, None, None)]);
    let running = run(&backup, RunStatus::Running);
    let start = announcer.observe(&[summary(&backup, None, Some(&running))]);
    assert_eq!(
        messages(&start),
        vec![("Documents: Backup started".to_string(), false)]
    );
    let again = announcer.observe(&[summary(&backup, None, Some(&running))]);
    assert!(again.is_empty(), "the same run announced twice: {again:?}");
    let mut done = running;
    let clock = FakeClock::new(datetime!(2026-11-21 15:26:00 UTC));
    done.finish_ok(&clock, Some(0)).expect("ok");
    let end = announcer.observe(&[summary(&backup, Some(&done), None)]);
    assert_eq!(
        messages(&end),
        vec![("Documents: Backup finished: Backed up".to_string(), false)]
    );
}

#[test]
fn ac_m6_41_10_failure_is_assertive_and_names_the_cause() {
    let backup = sample_backup();
    let mut announcer = RunAnnouncer::default();
    announcer.observe(&[summary(&backup, None, None)]);
    let failed = run(&backup, RunStatus::Error);
    let said = announcer.observe(&[summary(&backup, Some(&failed), None)]);
    assert_eq!(
        messages(&said),
        vec![
            ("Documents: Backup started".to_string(), false),
            ("Documents: Backup failed".to_string(), true),
        ]
    );
    let missing = run(&backup, RunStatus::Error);
    let said = announcer.observe(&[summary_with_cause(
        &backup,
        Some(&missing),
        None,
        Some("repo_missing"),
    )]);
    let last = said.last().expect("an announcement of the failure");
    let cause = last
        .message
        .strip_prefix("Documents: Backup failed: ")
        .expect("the failure names the backup");
    assert!(!cause.is_empty(), "the cause is missing: {last:?}");
    assert!(last.assertive, "a failure interrupts: {last:?}");
}

#[test]
fn ac_m6_41_10_end_of_one_run_comes_before_the_next_start() {
    let backup = sample_backup();
    let mut announcer = RunAnnouncer::default();
    announcer.observe(&[summary(&backup, None, None)]);
    let first = run(&backup, RunStatus::Ok);
    let second = run(&backup, RunStatus::Running);
    let said = announcer.observe(&[summary(&backup, Some(&first), Some(&second))]);
    assert_eq!(
        messages(&said),
        vec![
            ("Documents: Backup started".to_string(), false),
            ("Documents: Backup finished: Backed up".to_string(), false),
            ("Documents: Backup started".to_string(), false),
        ]
    );
}

#[test]
fn ac_m6_41_10_refused_start_is_assertive() {
    let said = refused_start("Documents", "Source unavailable");
    assert_eq!(
        said.message,
        "Documents: Backup could not be started: Source unavailable"
    );
    assert!(said.assertive);
}

fn sample_destination() -> Destination {
    Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/nas".into(),
        },
    )
    .expect("dest")
}

fn destination_of(dest: &Destination, running: bool, last: Option<&Run>) -> DestinationSummaryDto {
    serde_json::from_value(serde_json::json!({
        "destination": dest,
        "revision": "r",
        "backup_count": 1,
        "availability": {
            "destination_id": dest.id.as_str(),
            "reachable": true,
            "detail": null,
            "checked_at_unix": 0,
        },
        "password_rejected": false,
        "has_stale_lock": false,
        "has_problem": false,
        "last_maintenance_run": last,
        "maintenance_running": running,
        "pending_forget_count": 0,
        "stale_lock_count": 0,
    }))
    .expect("destination summary")
}

fn maintenance(dest: &Destination, status: RunStatus) -> Run {
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let mut run = Run::new_maintenance(&clock, dest.id.clone()).expect("run");
    finish_with_status(&mut run, &clock, status);
    run
}

#[test]
fn ac_m6_41_10_maintenance_start_end_and_failure() {
    let dest = sample_destination();
    let mut announcer = RunAnnouncer::default();
    let first = announcer.observe_maintenance(&[destination_of(&dest, true, None)]);
    assert!(first.is_empty(), "first state announced: {first:?}");
    let ok = maintenance(&dest, RunStatus::Ok);
    let end = announcer.observe_maintenance(&[destination_of(&dest, false, Some(&ok))]);
    assert_eq!(end.len(), 1, "one announcement of the end: {end:?}");
    assert!(
        end[0].message.starts_with("NAS: Maintenance finished: "),
        "the end is announced: {end:?}"
    );
    assert!(!end[0].assertive, "an end waits: {end:?}");
    let start = announcer.observe_maintenance(&[destination_of(&dest, true, Some(&ok))]);
    assert_eq!(
        messages(&start),
        vec![("NAS: Maintenance started".to_string(), false)]
    );
    let failed = maintenance(&dest, RunStatus::Error);
    let fail = announcer.observe_maintenance(&[destination_of(&dest, false, Some(&failed))]);
    assert_eq!(
        messages(&fail),
        vec![("NAS: Maintenance failed".to_string(), true)]
    );
}
