// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::excludes::Source;
use crate::model::{Backup, Destination, DestinationKind, RunStats};
use std::path::PathBuf;
use time::Duration;
use time::macros::datetime;

const FULL: &str = "4f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0";
const OTHER: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

fn backup() -> Backup {
    let dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: PathBuf::from("/media/usb/repo"),
        },
    )
    .expect("dest");
    Backup::new(
        "Docs",
        Source::folder(PathBuf::from("/home/u/Docs")),
        dest.id,
    )
    .expect("backup")
}

/// A finished backup run of `backup`, `minutes` after a fixed start, with `snapshot_id`.
fn run(backup: &Backup, minutes: i64, status: RunStatus, snapshot_id: Option<&str>) -> Run {
    let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC) + Duration::minutes(minutes));
    let mut run = Run::new_backup(&clock, backup).expect("run");
    run.status = status;
    run.finished_at = Some(run.started_at + Duration::minutes(1));
    run.stats = snapshot_id.map(|id| RunStats {
        snapshot_id: Some(id.to_string()),
        ..RunStats::default()
    });
    run
}

fn snap(id: &str, original: Option<&str>) -> ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "time": "2026-12-01T12:00:00Z",
        "paths": ["/home/u/Docs"],
        "tags": ["kestic:x"],
        "original": original,
    }))
    .expect("snapshot")
}

/// AC-M6-42-1 (d1): the snapshot to check, and its destination, are the ones of the newest Ok or Warning
/// backup run.
#[test]
fn ac_m6_42_1_d_last_successful_snapshot_is_the_newest_success() {
    let backup = backup();
    let other = Backup::new(
        "Other",
        Source::folder(PathBuf::from("/o")),
        backup.destination_id.clone(),
    )
    .expect("other");
    // Newest first.
    let runs = vec![
        run(&other, 50, RunStatus::Ok, Some(OTHER)),
        run(&backup, 40, RunStatus::Error, None),
        run(&backup, 30, RunStatus::Warning, Some(FULL)),
        run(&backup, 20, RunStatus::Ok, Some(OTHER)),
    ];
    assert_eq!(
        last_successful_snapshot(&runs, &backup.id),
        Some((&backup.destination_id, FULL)),
        "(a) a newer failed run and another backup's run are skipped, a warning counts"
    );
    let without_id = vec![
        run(&backup, 30, RunStatus::Ok, None),
        run(&backup, 20, RunStatus::Ok, Some(OTHER)),
    ];
    assert_eq!(
        last_successful_snapshot(&without_id, &backup.id),
        None,
        "(b) the newest success without a recorded ID gives none, not an older run's ID"
    );
    assert_eq!(
        last_successful_snapshot(&[], &backup.id),
        None,
        "(c) none without a successful run"
    );
}

/// AC-M6-42-1 (d1): a snapshot counts as listed by its full or abbreviated ID, or as the
/// original of a rewritten snapshot.
#[test]
fn ac_m6_42_1_d_snapshot_listed_by_id_or_original() {
    let listed = vec![snap(OTHER, None)];
    assert!(snapshot_listed(OTHER, &listed), "(a) the full ID is listed");
    assert!(
        snapshot_listed(&OTHER[..8], &listed),
        "(b) an abbreviated ID is listed"
    );
    assert!(
        !snapshot_listed(FULL, &listed),
        "(c) a forgotten snapshot is not listed"
    );
    let rewritten = vec![snap(OTHER, Some(FULL))];
    assert!(
        snapshot_listed(FULL, &rewritten),
        "(d) a snapshot rewritten from it counts as listed"
    );
    assert!(
        !snapshot_listed("", &listed),
        "(e) an empty ID never matches"
    );
}

fn expected(backup: &Backup, snapshot_id: &str) -> ExpectedSnapshot {
    ExpectedSnapshot {
        backup_id: backup.id.clone(),
        snapshot_id: snapshot_id.to_string(),
    }
}

fn tagged(id: &str, backup: &Backup) -> ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "time": "2026-12-01T12:00:00Z",
        "paths": ["/home/u/Docs"],
        "tags": [format!("kestic:{}", backup.id)],
    }))
    .expect("snapshot")
}

/// AC-M6-42-1 (d1): only last successes that wrote to the listed destination are looked for.
#[test]
fn ac_m6_42_1_d_expected_snapshots_only_for_the_listed_destination() {
    let docs = backup();
    let elsewhere = Backup::new(
        "Elsewhere",
        Source::folder(PathBuf::from("/e")),
        Destination::new(
            "NAS",
            DestinationKind::Local {
                path: PathBuf::from("/mnt/nas/repo"),
            },
        )
        .expect("dest")
        .id,
    )
    .expect("backup");
    let never = Backup::new(
        "Never",
        Source::folder(PathBuf::from("/n")),
        docs.destination_id.clone(),
    )
    .expect("backup");
    let runs = vec![
        run(&elsewhere, 20, RunStatus::Ok, Some(OTHER)),
        run(&docs, 10, RunStatus::Ok, Some(FULL)),
    ];
    let found = expected_snapshots(
        &runs,
        [&docs.id, &elsewhere.id, &never.id],
        &docs.destination_id,
    );
    assert_eq!(
        found,
        vec![expected(&docs, FULL)],
        "(a) the backup on this destination, (b) not the one on another destination, (c) not one without a success"
    );
}

/// AC-M6-42-1 (d2)/(d3): a list without the last-success snapshot marks it missing; a list
/// with it or a newer success clears it.
#[test]
fn ac_m6_42_1_d_missing_snapshot_recorded_and_cleared() {
    let docs = backup();
    let other = Backup::new(
        "Other",
        Source::folder(PathBuf::from("/o")),
        docs.destination_id.clone(),
    )
    .expect("other");
    let configured = [docs.id.as_str(), other.id.as_str()];
    let runs = vec![run(&docs, 10, RunStatus::Ok, Some(FULL))];
    let want = [expected(&docs, FULL)];
    let mut missing = MissingSnapshots::default();
    assert!(
        !missing.is_missing(&runs, &docs.id),
        "(a) nothing counts as missing before a list was read"
    );

    // The same ID, but tagged for another backup: not this backup's snapshot.
    let forgotten = vec![tagged(OTHER, &docs), tagged(FULL, &other)];
    assert!(
        missing.record(&want, &forgotten, &configured),
        "(b) marking it missing is a change"
    );
    assert!(
        missing.is_missing(&runs, &docs.id),
        "(c) the snapshot is missing from the backup's own snapshots"
    );
    assert!(
        !missing.record(&want, &forgotten, &configured),
        "(d) reading the same list again changes nothing"
    );

    let newer = vec![
        run(&docs, 20, RunStatus::Ok, Some(OTHER)),
        run(&docs, 10, RunStatus::Ok, Some(FULL)),
    ];
    assert!(
        !missing.is_missing(&newer, &docs.id),
        "(e) a newer success with another snapshot is not missing"
    );

    assert!(
        missing.record(&want, &[tagged(FULL, &docs)], &configured),
        "(f) a list with the snapshot clears it, a change"
    );
    assert!(
        !missing.is_missing(&runs, &docs.id),
        "(g) after the list with the snapshot it is no longer missing"
    );
}
