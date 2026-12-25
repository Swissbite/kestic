// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::model::{Backup, Destination, DestinationKind, RunStats, SnapshotId, Source};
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
    if let Some(id) = snapshot_id {
        run.set_backup_stats(RunStats {
            snapshot_id: Some(SnapshotId::parse(id).expect("snapshot id")),
            ..RunStats::default()
        })
        .expect("stats");
    }
    clock.advance(std::time::Duration::from_secs(60));
    match status {
        RunStatus::Ok => run.finish_ok(&clock, Some(0)).expect("ok"),
        RunStatus::Warning => run.finish_warning(&clock, Some(3), None).expect("warn"),
        RunStatus::Error => run.finish_error(&clock, Some(1), None).expect("err"),
        RunStatus::Cancelled => run.finish_cancelled(&clock, None).expect("cancel"),
        RunStatus::Interrupted => run.finish_interrupted(&clock, None, None).expect("int"),
        RunStatus::Pending | RunStatus::Running => {}
    }
    run
}

fn snap(id: &str, original: Option<&str>) -> ResticSnapshot {
    snap_at(id, original, "2026-12-01T12:00:00Z")
}

fn snap_at(id: &str, original: Option<&str>, time: &str) -> ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "time": time,
        "paths": ["/home/u/Docs"],
        "tags": ["kestic:x"],
        "original": original,
    }))
    .expect("snapshot")
}

/// The expected snapshot of a run of `backup` from 12:10 to 12:11.
fn expected(backup: &Backup, snapshot_id: SnapshotId) -> ExpectedSnapshot {
    ExpectedSnapshot {
        backup_id: backup.id.clone(),
        destination_id: backup.destination_id.clone(),
        snapshot_id,
        run_started_at: datetime!(2026-12-01 12:10:00 UTC),
        run_finished_at: datetime!(2026-12-01 12:11:00 UTC),
    }
}

fn sid(raw: &str) -> SnapshotId {
    SnapshotId::parse(raw).expect("snapshot id")
}

/// AC-M6-42-1 (d): the snapshot to check, and its destination, are the ones of the newest Ok or
/// Warning backup run.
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
        run(&backup, 10, RunStatus::Warning, Some(FULL)),
        run(&backup, 5, RunStatus::Ok, Some(OTHER)),
    ];
    assert_eq!(
        last_successful_snapshot(&runs, &backup.id),
        Some(expected(&backup, sid(FULL))),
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
    let empty_stats: RunStats =
        serde_json::from_str(r#"{"snapshot_id":""}"#).expect("legacy empty snapshot_id");
    assert_eq!(
        empty_stats.snapshot_id, None,
        "(d) an empty JSON snapshot_id deserializes to None"
    );
    assert_eq!(
        last_successful_snapshot(&[run(&backup, 30, RunStatus::Ok, None)], &backup.id),
        None,
        "(d) a run without a recorded snapshot ID gives none"
    );
}

/// AC-M6-42-1 (d): a snapshot counts as listed by its full or abbreviated ID, or as the
/// original of a rewritten snapshot, also after a second rewrite.
#[test]
fn ac_m6_42_1_d_snapshot_listed_by_id_or_rewrite() {
    let docs = backup();
    let want = expected(&docs, sid(FULL));
    assert!(
        snapshot_listed(&want, &[snap(FULL, None)]),
        "(a) the full ID is listed"
    );
    assert!(
        snapshot_listed(&expected(&docs, sid(&FULL[..8])), &[snap(FULL, None)]),
        "(b) an abbreviated ID is listed"
    );
    assert!(
        !snapshot_listed(&want, &[snap(OTHER, None)]),
        "(c) a forgotten snapshot is not listed"
    );
    assert!(
        snapshot_listed(&want, &[snap(OTHER, Some(FULL))]),
        "(d) a snapshot rewritten from it counts as listed"
    );
    assert!(
        SnapshotId::parse("").is_err(),
        "(e) an empty ID is rejected at parse time"
    );
    // A second rewrite names the first rewrite as original, but keeps the time of the run.
    let twice = snap_at(OTHER, Some(&"9".repeat(64)), "2026-12-01T12:10:30Z");
    assert!(
        snapshot_listed(&want, &[twice]),
        "(f) a rewritten snapshot from the time of the run counts as listed"
    );
    let late = snap_at(OTHER, Some(&"9".repeat(64)), "2026-12-01T12:20:00Z");
    assert!(
        !snapshot_listed(&want, &[late]),
        "(g) a rewritten snapshot from another time does not"
    );
    let plain = snap_at(OTHER, None, "2026-12-01T12:10:30Z");
    assert!(
        !snapshot_listed(&want, &[plain]),
        "(h) a snapshot from the time of the run that is no rewrite does not"
    );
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

fn nas() -> DestinationId {
    Destination::new(
        "NAS",
        DestinationKind::Local {
            path: PathBuf::from("/mnt/nas/repo"),
        },
    )
    .expect("dest")
    .id
}

/// AC-M6-42-1 (d): only last successes that wrote to the listed destination are looked for.
#[test]
fn ac_m6_42_1_d_expected_snapshots_only_for_the_listed_destination() {
    let docs = backup();
    let elsewhere =
        Backup::new("Elsewhere", Source::folder(PathBuf::from("/e")), nas()).expect("backup");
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
        found.iter().map(|e| &e.backup_id).collect::<Vec<_>>(),
        vec![&docs.id],
        "(a) the backup on this destination, not one on another destination or without a success"
    );
    assert_eq!(
        found,
        vec![expected(&docs, sid(FULL))],
        "(b) with ID and run times"
    );
}

/// AC-M6-42-1 (d): a list without the last-success snapshot marks it missing; a list with it or
/// a newer success clears it; the mark holds only for the destination it was read from.
#[test]
fn ac_m6_42_1_d_missing_snapshot_recorded_and_cleared() {
    let docs = backup();
    let other = Backup::new(
        "Other",
        Source::folder(PathBuf::from("/o")),
        docs.destination_id.clone(),
    )
    .expect("other");
    let dest = docs.destination_id.clone();
    let configured = [docs.id.as_str(), other.id.as_str()];
    let runs = vec![run(&docs, 10, RunStatus::Ok, Some(FULL))];
    let want = [expected(&docs, sid(FULL))];
    let mut missing = MissingSnapshots::default();
    assert!(
        missing.missing(&runs, &docs.id, &dest).is_none(),
        "(a) nothing counts as missing before a list was read"
    );

    // The same ID, but tagged for another backup: not this backup's snapshot.
    let forgotten = vec![tagged(OTHER, &docs), tagged(FULL, &other)];
    assert!(
        missing.record(&want, &forgotten, &configured),
        "(b) marking it missing is a change"
    );
    assert!(
        missing.missing(&runs, &docs.id, &dest).is_some(),
        "(c) the snapshot is missing from the backup's own snapshots"
    );
    assert!(
        !missing.record(&want, &forgotten, &configured),
        "(d) reading the same list again changes nothing"
    );
    assert!(
        missing.missing(&runs, &docs.id, &nas()).is_none(),
        "(e) after a change of destination the mark no longer counts"
    );

    let newer = vec![
        run(&docs, 20, RunStatus::Ok, Some(OTHER)),
        run(&docs, 10, RunStatus::Ok, Some(FULL)),
    ];
    assert!(
        missing.missing(&newer, &docs.id, &dest).is_none(),
        "(f) a newer success with another snapshot is not missing"
    );

    assert!(
        missing.record(&want, &[tagged(FULL, &docs)], &configured),
        "(g) a list with the snapshot clears it, a change"
    );
    assert!(
        missing.missing(&runs, &docs.id, &dest).is_none(),
        "(h) after the list with the snapshot it is no longer missing"
    );
}

fn tagged_at(id: &str, backup: &Backup, time: &str) -> ResticSnapshot {
    let mut snap = tagged(id, backup);
    snap.time = time.to_string();
    snap
}

/// AC-M6-42-1 (f): while the last success's snapshot is missing, the state comes from the newest
/// snapshot of the backup that the list still holds; without one the backup counts as never
/// backed up.
#[test]
fn ac_m6_42_1_f_state_from_the_newest_existing_snapshot() {
    let docs = backup();
    let other = Backup::new(
        "Other",
        Source::folder(PathBuf::from("/o")),
        docs.destination_id.clone(),
    )
    .expect("other");
    let dest = docs.destination_id.clone();
    let configured = [docs.id.as_str(), other.id.as_str()];
    let runs = vec![run(&docs, 10, RunStatus::Ok, Some(FULL))];
    let want = [expected(&docs, sid(FULL))];
    let mut missing = MissingSnapshots::default();

    let older = vec![
        tagged_at(OTHER, &docs, "2026-11-28T12:00:00Z"),
        tagged_at(&"7".repeat(64), &docs, "2026-11-30T12:00:00Z"),
        tagged_at(&"8".repeat(64), &other, "2026-12-01T11:00:00Z"),
    ];
    missing.record(&want, &older, &configured);
    assert_eq!(
        missing.missing(&runs, &docs.id, &dest),
        Some(MissingLastSnapshot {
            newest_existing_at: Some(datetime!(2026-11-30 12:00:00 UTC)),
        }),
        "(a) the newest of the backup's own remaining snapshots, not another backup's"
    );

    assert!(
        missing.record(
            &want,
            &[tagged_at(OTHER, &docs, "2026-11-28T12:00:00Z")],
            &configured
        ),
        "(b) another newest remaining snapshot is a change"
    );
    missing.record(&want, &[tagged(FULL, &other)], &configured);
    assert_eq!(
        missing.missing(&runs, &docs.id, &dest),
        Some(MissingLastSnapshot {
            newest_existing_at: None
        }),
        "(c) without a remaining snapshot there is no time: never backed up"
    );
}

/// AC-M6-42-1 (g): while the last success's snapshot is missing, the backup is due at once and
/// counts from the newest remaining snapshot; a backup «manual only» never starts on its own.
#[test]
fn ac_m6_42_1_g_backup_due_while_the_snapshot_is_missing() {
    use crate::clock::Clock;
    use crate::schedule::scheduler::{TimezoneSpec, catchup_due_slot};
    use crate::schedule::{Schedule, TimeOfDay};

    let utc = TimezoneSpec::Named("UTC".to_string());
    let daily = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    // The last success ran at today's slot; the outside forget came right after.
    let clock = FakeClock::new(datetime!(2026-12-01 12:30:00 UTC));
    let last_success = Some(datetime!(2026-12-01 12:00:00 UTC));
    let baseline = Some(datetime!(2026-11-01 08:00:00 UTC));
    let due = |missing| {
        catchup_due_slot(
            &daily,
            last_success,
            missing,
            baseline,
            clock.now_utc(),
            &utc,
        )
    };

    assert_eq!(
        due(None),
        None,
        "(a) with the snapshot there, nothing is due before tomorrow"
    );
    let older = MissingLastSnapshot {
        newest_existing_at: Some(datetime!(2026-11-29 12:05:00 UTC)),
    };
    assert_eq!(
        due(Some(older)),
        Some(datetime!(2026-12-01 12:00:00 UTC)),
        "(b) missing: due for the latest slot since the newest remaining snapshot"
    );
    let recent = MissingLastSnapshot {
        newest_existing_at: Some(datetime!(2026-12-01 12:10:00 UTC)),
    };
    assert_eq!(
        due(Some(recent)),
        Some(datetime!(2026-12-01 12:10:00 UTC)),
        "(c) missing without a slot since the newest remaining snapshot: due all the same"
    );
    let none_left = MissingLastSnapshot {
        newest_existing_at: None,
    };
    assert_eq!(
        due(Some(none_left)),
        Some(datetime!(2026-12-01 12:00:00 UTC)),
        "(d) no snapshot left: counts as never backed up, from the registration on"
    );
    clock.set(datetime!(2026-12-01 12:40:00 UTC));
    assert_eq!(
        due(Some(none_left)),
        Some(datetime!(2026-12-01 12:00:00 UTC)),
        "(e) stays due as time goes on until a run succeeds"
    );
    assert_eq!(
        catchup_due_slot(
            &Schedule::ManualOnly,
            last_success,
            Some(none_left),
            baseline,
            clock.now_utc(),
            &utc
        ),
        None,
        "(f) a backup «manual only» does not start on its own"
    );
    let future = MissingLastSnapshot {
        newest_existing_at: Some(datetime!(2026-12-02 09:00:00 UTC)),
    };
    assert_eq!(
        due(Some(future)),
        Some(clock.now_utc()),
        "(g) a snapshot dated in the future makes the backup due now, not later"
    );
}

/// AC-M6-42-1 (g): a backup that is due because its snapshot is missing still waits for the run
/// conditions, and «overdue» still follows the history.
#[test]
fn ac_m6_42_1_g_missing_snapshot_due_under_the_usual_run_conditions() {
    use crate::run::history::BackupRuntimeState;
    use crate::schedule::scheduler::{
        BackupScheduleEvalInput, SystemEnvironment, TimezoneSpec, UnmetPrecondition,
        evaluate_backup_schedule,
    };

    let mut docs = backup();
    docs.schedule = crate::schedule::Schedule::Daily {
        time: crate::schedule::TimeOfDay::NOON,
    };
    docs.run_conditions.require_ac_power = true;
    let rs = BackupRuntimeState {
        baseline_at: Some(datetime!(2026-11-01 08:00:00 UTC)),
        ..BackupRuntimeState::default()
    };
    let now = datetime!(2026-12-01 12:30:00 UTC);
    let input = BackupScheduleEvalInput {
        backup: &docs,
        runtime_state: &rs,
        last_success_at: Some(datetime!(2026-12-01 12:00:00 UTC)),
        overdue_anchor_at: None,
        global_pause: None,
        global_overdue_threshold: 2,
        source_available: true,
        destination_reachable: true,
        destination_busy: false,
        has_permanent_error: false,
        missing_last_snapshot: Some(MissingLastSnapshot {
            newest_existing_at: Some(datetime!(2026-11-29 12:05:00 UTC)),
        }),
        destination_is_removable: false,
        on_connect_armed_at: None,
    };
    let utc = TimezoneSpec::Named("UTC".to_string());
    let on_battery = SystemEnvironment {
        on_battery: true,
        battery_percent: Some(50),
        ..SystemEnvironment::desktop_connected()
    };

    let waiting = evaluate_backup_schedule(&input, &on_battery, now, &utc);
    assert!(waiting.due_slot.is_some(), "(a) the backup is due");
    assert!(
        !waiting.should_start_now,
        "(b) but does not start on battery"
    );
    assert!(
        waiting
            .unmet_preconditions
            .contains(&UnmetPrecondition::OnBattery),
        "(c) it waits for AC power"
    );
    assert!(
        !waiting.is_overdue,
        "(d) and is not overdue: the history has today's success"
    );
    let on_ac =
        evaluate_backup_schedule(&input, &SystemEnvironment::desktop_connected(), now, &utc);
    assert!(on_ac.should_start_now, "(e) on AC power it starts");
}
