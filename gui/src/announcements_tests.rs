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

fn run(backup: &Backup, status: RunStatus) -> Run {
    let clock = FakeClock::new(datetime!(2026-11-21 15:25:00 UTC));
    let mut run = Run::new_backup(&clock, backup).expect("run");
    run.status = status;
    run
}

fn summary(backup: &Backup, last: Option<&Run>, active: Option<&Run>) -> BackupSummaryDto {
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
        "has_error": last.is_some_and(|r| r.status == RunStatus::Error),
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
    let mut done = running.clone();
    done.status = RunStatus::Ok;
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
            ("Documents: Backup failed: Backup failed".to_string(), true),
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
