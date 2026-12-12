// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::model::{Backup, DestinationId, Source};
use std::time::Duration;
use time::macros::datetime;

fn sample_backup() -> (FakeClock, DestinationId, Backup) {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = DestinationId::parse("destaaaa").expect("dest id");
    let backup = Backup::new("Docs", Source::folder("/home/alice/Docs"), dest.clone()).expect("bk");
    (clock, dest, backup)
}

/// AC-M7-503-3 (a), (b): state transitions and payload coupling reject illegal transitions and
/// mismatched stats payloads.
#[test]
fn ac_m7_503_3_unit_state_transitions_and_payloads() {
    let (clock, dest, backup) = sample_backup();

    let mut pending = Run::new_pending_backup(&clock, &backup, PendingReason::Queued).expect("run");
    assert_eq!(pending.status(), RunStatus::Pending);
    assert!(!pending.is_terminal());
    assert!(pending.finish_ok(&clock, Some(0)).is_err());
    assert!(pending.finish_warning(&clock, Some(3), None).is_err());
    assert!(
        pending
            .defer_to_pending(&clock, PendingReason::Backoff, Some(11))
            .is_err()
    );

    pending
        .update_pending(PendingReason::ConditionNotMet, Some("on battery".into()))
        .expect("update pending");
    assert_eq!(
        pending.pending_reason(),
        Some(PendingReason::ConditionNotMet)
    );
    assert_eq!(pending.summary_message(), Some("on battery"));

    clock.advance(Duration::from_secs(30));
    pending.start(&clock).expect("start");
    assert_eq!(pending.status(), RunStatus::Running);
    assert_eq!(pending.pending_reason(), None);
    assert!(pending.start(&clock).is_err());
    assert!(pending.update_pending(PendingReason::Queued, None).is_err());

    clock.advance(Duration::from_secs(12));
    pending
        .finish_warning(&clock, Some(3), Some(ErrorKind::IncompleteSnapshot))
        .expect("finish warning");
    assert_eq!(pending.status(), RunStatus::Warning);
    assert_eq!(pending.duration_ms(), Some(12_000));
    assert_eq!(pending.error_kind(), Some(ErrorKind::IncompleteSnapshot));
    assert!(pending.is_terminal());
    assert!(pending.finish_cancelled(&clock, None).is_err());
    assert!(!pending.backfill_error_kind(ErrorKind::Unknown));

    let mut meta = Run::new_meta(&clock, dest, None).expect("meta");
    assert!(meta.set_backup_stats(RunStats::default()).is_err());
    assert!(
        meta.set_maintenance_stats(MaintenanceStats::default())
            .is_err()
    );
    assert!(meta.set_restore_stats(RestoreStats::default()).is_err());
    meta.finish_cancelled(&clock, None).expect("cancel meta");
    assert_eq!(meta.status(), RunStatus::Cancelled);
}

/// AC-M7-503-3 (c): legacy SQLite `Error` rows with `pending_reason` normalize into `error_kind`,
/// whereas strict JSON deserialization rejects `Error` with `pending_reason`.
#[test]
fn ac_m7_503_3_unit_legacy_sqlite_vs_strict_json_wire() {
    let (clock, dest, backup) = sample_backup();
    let run = Run::new_backup(&clock, &backup).expect("run");
    let wire = RunWire {
        id: run.id().clone(),
        kind: RunKind::Backup {
            backup_id: backup.id,
        },
        destination_id: dest,
        status: RunStatus::Error,
        pending_reason: Some(PendingReason::DestinationUnreachable),
        started_at: clock.now_utc(),
        finished_at: None,
        duration_ms: None,
        exit_code: None,
        error_kind: None,
        interruption_reason: None,
        summary_message: None,
        commands: Vec::new(),
        stats: None,
        maintenance: None,
        restore: None,
        log_path: None,
    };

    let json = serde_json::to_string(&wire).expect("json");
    assert!(
        serde_json::from_str::<Run>(&json).is_err(),
        "strict JSON rejects Error + pending_reason"
    );

    let normalized = Run::from_wire(wire, true).expect("legacy SQLite normalizes");
    assert_eq!(normalized.status(), RunStatus::Error);
    assert_eq!(normalized.pending_reason(), None);
    assert_eq!(
        normalized.error_kind(),
        Some(ErrorKind::DestinationUnreachable)
    );
}
