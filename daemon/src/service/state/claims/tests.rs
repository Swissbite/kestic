// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::FakeClock;
use kestic_core::model::{Backup, DestinationKind, Source};
use kestic_i18n::codes::{RunKindCode, RunProgressPhase};
use std::path::PathBuf;
use time::macros::datetime;

fn sample_dest() -> Destination {
    Destination::new(
        "NAS",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/nas"),
        },
    )
    .expect("dest")
}

fn sample_backup(dest_id: DestinationId) -> Backup {
    Backup::new("Docs", Source::folder(PathBuf::from("/tmp/docs")), dest_id).expect("backup")
}

fn progress_for(run: &Run, kind: RunKindCode) -> ActiveRunProgressDto {
    ActiveRunProgressDto {
        run_id: run.id().as_str().to_string(),
        kind,
        backup_id: run.backup_id().map(|b| b.as_str().to_string()),
        backup_name: "Docs".to_string(),
        phase: RunProgressPhase::Scanning,
        percent_done: 0.0,
        bytes_done: 0,
        total_bytes: 0,
        files_done: 0,
        speed_bps: 0,
        seconds_remaining: 0,
        errors: 0,
    }
}

/// AC-M7-511-7 (b): `DestinationClaims` enforces the compatibility matrix across backup, restore,
/// maintenance, meta/adopt, and key-flow claims.
#[test]
fn ac_m8_552_3_claims_shared_lock_and_busy() {
    let clock = FakeClock::new(time::OffsetDateTime::UNIX_EPOCH);
    let dest = sample_dest();
    let backup = sample_backup(dest.id.clone());
    let bid = backup.id.clone();
    let mut claims = DestinationClaims::default();

    claims.mounted_destinations.insert(dest.id.clone());
    assert!(claims.has_active_mount(&dest.id));
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_any_active_work());

    // Shared lock: concurrent backups and restores are allowed.
    assert!(!claims.is_destination_busy(&dest.id));
    assert!(!claims.has_exclusive_run(&dest.id));

    // Exclusive operations are blocked while mounted.
    assert!(
        matches!(
            claims.refuse_while_mounted(&dest.id),
            Err(KesticServiceErr::AlreadyRunning(ref msg))
                if msg.contains("currently mounted")
        ),
        "mounted destination must refuse with AlreadyRunning"
    );
    let backup_run = Run::new_backup(&clock, &backup).expect("run");
    let _cancel = claims.insert_active_run(
        &backup_run,
        Some(&bid),
        "Docs",
        progress_for(&backup_run, RunKindCode::Backup),
    );
    assert!(!claims.claim_exclusive_phase(backup_run.id(), &dest.id));
    assert!(!claims.claim_meta_forget(backup_run.id(), &dest.id, false));

    // Unmount clears busy/exclusive block.
    claims.active_runs.clear();
    claims.mounted_destinations.remove(&dest.id);
    assert!(!claims.has_active_mount(&dest.id));
    assert!(!claims.has_any_activity(&dest.id));
    assert!(claims.refuse_while_mounted(&dest.id).is_ok());
}

#[test]
fn ac_511_7_destination_claims_compatibility_matrix() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = sample_dest();
    let backup = sample_backup(dest.id.clone());
    let bid = backup.id.clone();
    let mut claims = DestinationClaims::default();

    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.is_destination_busy(&dest.id));
    assert!(!claims.has_exclusive_run(&dest.id));

    // Backup run occupies destination for other backups/maintenance, but does NOT block restore.
    let backup_run = Run::new_backup(&clock, &backup).expect("run");
    let _cancel = claims.insert_active_run(
        &backup_run,
        Some(&bid),
        "Docs",
        progress_for(&backup_run, RunKindCode::Backup),
    );
    assert!(claims.is_destination_busy(&dest.id));
    assert!(claims.meta_destination_busy(&dest.id));
    assert!(!claims.has_exclusive_run(&dest.id));
    assert!(
        matches!(
            claims.refuse_while_destination_active(&dest.id),
            Err(KesticServiceErr::AlreadyRunning(ref msg))
                if msg.contains("already active")
        ),
        "active destination must refuse with AlreadyRunning"
    );

    // Restore starts beside non-exclusive backup, then blocks claim_exclusive_phase.
    let restore_run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
    claims.insert_restore_claim(
        restore_run.id().clone(),
        RestoreClaim {
            destination_id: dest.id.clone(),
            target: PathBuf::from("/tmp/restore-a"),
        },
    );
    let _rcancel = claims.insert_active_run(
        &restore_run,
        None,
        "NAS",
        progress_for(&restore_run, RunKindCode::Restore),
    );
    assert!(claims.has_active_restore(&dest.id));
    assert!(claims.has_restore_on(&dest.id));
    assert!(
        matches!(
            claims.refuse_while_restoring(&dest.id),
            Err(KesticServiceErr::RestoreRunning(ref msg))
                if msg.contains("runs or waits")
        ),
        "active restore must refuse with RestoreRunning"
    );
    assert!(claims.has_overlapping_restore_target(Path::new("/tmp/restore-a/sub")));
    assert!(!claims.has_overlapping_restore_target(Path::new("/tmp/restore-ab")));
    assert!(!claims.claim_exclusive_phase(backup_run.id(), &dest.id));

    // After restore ends, backup can claim exclusive phase and blocks restores.
    claims.active_runs.remove(restore_run.id());
    claims.release_restore(restore_run.id());
    assert!(!claims.has_restore_on(&dest.id));
    assert!(claims.claim_exclusive_phase(backup_run.id(), &dest.id));
    assert!(claims.has_exclusive_run(&dest.id));

    // Meta run admits backup until claim_meta_forget promotes it to exclusive.
    claims.active_runs.clear();
    let meta_run = Run::new_meta(&clock, dest.id.clone(), Some(bid.clone())).expect("meta");
    let _mcancel = claims.insert_active_run(
        &meta_run,
        None,
        "Docs",
        progress_for(&meta_run, RunKindCode::Meta),
    );
    assert!(claims.has_active_meta(&dest.id));
    assert!(
        matches!(
            claims.refuse_while_meta(&dest),
            Err(KesticServiceErr::AlreadyRunning(ref msg))
                if msg.contains("metadata snapshot")
        ),
        "active meta run must refuse with AlreadyRunning"
    );
    assert!(!claims.is_destination_busy(&dest.id));
    assert!(claims.claim_meta_forget(meta_run.id(), &dest.id, false));
    assert!(claims.is_destination_busy(&dest.id));
    assert!(claims.has_exclusive_run(&dest.id));

    // Key flow blocks edits/restores and counts as exclusive.
    claims.active_runs.clear();
    claims.key_flow_destinations.insert(dest.id.clone());
    assert!(claims.has_exclusive_run(&dest.id));
    assert!(claims.meta_destination_busy(&dest.id));
    assert!(
        matches!(
            claims.refuse_while_key_flow(&dest.id),
            Err(KesticServiceErr::AlreadyRunning(ref msg))
                if msg.contains("keys of destination")
        ),
        "active key flow must refuse with AlreadyRunning"
    );
}

/// AC-M7-511-7 (b): `interrupt_and_cancel_all` marks active runs with `Interruption::Stop` and
/// cancels them.
#[test]
fn ac_511_7_interrupt_and_cancel_all_marks_and_cancels() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = sample_dest();
    let backup = sample_backup(dest.id);
    let bid = backup.id.clone();
    let mut claims = DestinationClaims::default();
    let run = Run::new_backup(&clock, &backup).expect("run");
    let cancel = claims.insert_active_run(
        &run,
        Some(&bid),
        "Docs",
        progress_for(&run, RunKindCode::Backup),
    );
    assert!(!cancel.is_cancelled());
    claims.interrupt_and_cancel_all(Interruption::Stop);
    assert!(cancel.is_cancelled());
    assert_eq!(
        claims
            .active_runs
            .get(run.id())
            .and_then(|e| e.interruption),
        Some(Interruption::Stop)
    );
}

/// Regression: `exclusive_claiming_destinations` is a subset of `claiming_destinations`, so
/// `has_in_flight_runs_or_claims`, `claim_meta_forget`, and `has_exclusive_run` all observe
/// exclusive preflight claims, while non-exclusive backup preflight claims never block restores.
#[test]
fn exclusive_claim_subset_enforces_in_flight_meta_and_restore_barriers() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = sample_dest();
    let meta_run_id = Run::new_meta(&clock, dest.id.clone(), None)
        .expect("meta run")
        .id()
        .clone();
    let mut claims = DestinationClaims::default();

    // Non-exclusive claim (normal backup preflight): blocks shutdown/meta-forget, not restores.
    claims.claiming_destinations.insert(dest.id.clone());
    assert!(claims.has_in_flight_runs_or_claims());
    assert!(!claims.claim_meta_forget(&meta_run_id, &dest.id, false));
    assert!(!claims.has_exclusive_run(&dest.id));

    // Exclusive claim (subset): also blocks restores.
    claims
        .exclusive_claiming_destinations
        .insert(dest.id.clone());
    assert!(claims.has_in_flight_runs_or_claims());
    assert!(!claims.claim_meta_forget(&meta_run_id, &dest.id, false));
    assert!(claims.has_exclusive_run(&dest.id));
}

/// AC-M7-385-2 / #544: `DestinationClaims::has_any_activity` (backing `DestinationSummaryDto.busy`)
/// reports `true` for every active run, preflight claim, metadata dispatch/recheck, restore claim,
/// key flow, and scheduled dispatch on a destination, and `false` for unrelated destinations.
#[test]
fn destination_summary_busy_covers_all_active_claims_and_dispatches() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = sample_dest();
    let other = Destination::new(
        "Other",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/other"),
        },
    )
    .expect("other dest");
    let backup = sample_backup(dest.id.clone());
    let mut claims = DestinationClaims::default();
    assert!(!claims.has_any_activity(&dest.id));

    // Active run (restore, which admits backups, still counts as destination activity).
    let restore_run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
    let _rcancel = claims.insert_active_run(
        &restore_run,
        None,
        "NAS",
        progress_for(&restore_run, RunKindCode::Restore),
    );
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_in_flight_runs_or_claims());
    assert!(claims.has_any_active_work());
    assert!(!claims.has_any_activity(&other.id));
    claims.active_runs.clear();
    assert!(!claims.has_any_activity(&dest.id));
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_active_work());

    // Preflight claim (`claiming_destinations`).
    claims.claiming_destinations.insert(dest.id.clone());
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_in_flight_runs_or_claims());
    assert!(claims.has_any_active_work());
    assert!(!claims.has_any_activity(&other.id));
    claims.claiming_destinations.clear();

    // Exclusive preflight claim (`exclusive_claiming_destinations`).
    claims
        .exclusive_claiming_destinations
        .insert(dest.id.clone());
    assert!(claims.has_any_activity(&dest.id));
    assert!(!claims.has_any_activity(&other.id));
    claims.exclusive_claiming_destinations.clear();

    // Metadata dispatch / post-backup recheck (`meta_dispatching`): blocks re-exec, not shutdown wait.
    claims.meta_dispatching.insert(dest.id.clone());
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_any_active_work());
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_activity(&other.id));
    claims.meta_dispatching.clear();

    // Restore claim (`restore_claims`): marks summary busy and blocks re-exec, not shutdown wait.
    claims.insert_restore_claim(
        restore_run.id().clone(),
        RestoreClaim {
            destination_id: dest.id.clone(),
            target: PathBuf::from("/tmp/restore-busy"),
        },
    );
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_any_active_work());
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_activity(&other.id));
    claims.release_restore(restore_run.id());

    // Key flow (`key_flow_destinations`): blocks re-exec, not shutdown wait.
    claims.key_flow_destinations.insert(dest.id.clone());
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_any_active_work());
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_activity(&other.id));
    claims.key_flow_destinations.clear();

    // Scheduled dispatch (`scheduled_dispatch`): blocks re-exec, not shutdown wait.
    claims
        .scheduled_dispatch
        .insert(dest.id.clone(), Some(backup.id));
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_any_active_work());
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_activity(&other.id));
    claims.scheduled_dispatch.clear();

    // Destination connection (`connecting_dest_ids`): blocks re-exec, not shutdown wait.
    claims.connecting_dest_ids.insert(dest.id.clone());
    assert!(claims.has_any_active_work());
    assert!(!claims.has_in_flight_runs_or_claims());
    claims.connecting_dest_ids.clear();

    assert!(!claims.has_any_activity(&dest.id));
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_active_work());
}

/// AC-M9-478-3 (b), (c): `kit_testing_destinations` marks `has_any_activity` and
/// `has_any_active_work`, refuses exclusive/key-flow ops, defers `claim_exclusive_phase` and
/// `claim_meta_forget`, and leaves normal backups, restores, mounts, and other destinations unblocked.
#[test]
fn ac_m9_478_3_kit_testing_claims_matrix() {
    let clock = FakeClock::new(datetime!(2026-12-10 10:00 UTC));
    let dest = sample_dest();
    let other = sample_dest();
    let backup = sample_backup(dest.id.clone());
    let bid = backup.id.clone();
    let mut claims = DestinationClaims::default();

    claims.kit_testing_destinations.insert(dest.id.clone());
    assert!(claims.has_any_activity(&dest.id));
    assert!(claims.has_any_active_work());
    assert!(!claims.has_any_activity(&other.id));
    assert!(
        matches!(
            claims.refuse_while_kit_testing(&dest.id),
            Err(KesticServiceErr::AlreadyRunning(ref msg))
                if msg.contains("recovery kit")
        ),
        "active kit test must refuse with AlreadyRunning"
    );
    assert!(claims.refuse_while_kit_testing(&other.id).is_ok());

    // Normal backups, restores, mounts, and non-exclusive meta are NOT blocked.
    assert!(!claims.is_destination_busy(&dest.id));
    assert!(!claims.has_exclusive_run(&dest.id));
    assert!(!claims.meta_destination_busy(&dest.id));
    assert!(!claims.is_busy_for_mount(&dest.id));

    // Exclusive phases defer cleanly while kit testing is active.
    let backup_run = Run::new_backup(&clock, &backup).expect("run");
    let _cancel = claims.insert_active_run(
        &backup_run,
        Some(&bid),
        "Docs",
        progress_for(&backup_run, RunKindCode::Backup),
    );
    assert!(!claims.claim_exclusive_phase(backup_run.id(), &dest.id));
    claims.active_runs.clear();
    let meta_run = Run::new_meta(&clock, dest.id.clone(), None).expect("meta");
    let _meta_cancel = claims.insert_active_run(
        &meta_run,
        None,
        "Meta",
        progress_for(&meta_run, RunKindCode::Meta),
    );
    assert!(!claims.claim_meta_forget(meta_run.id(), &dest.id, false));
}

/// AC-M3-11-2 (#771-1.1): `has_in_flight_runs_or_claims()` and `has_any_active_work()` must
/// both return `true` while `exclusive_claiming_destinations` or `sftp_setups` is non-empty.
#[test]
fn ac_771_1_1_claims_include_exclusive_claiming_and_sftp_setups() {
    let dest = sample_dest();
    let mut claims = DestinationClaims::default();
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_active_work());

    claims.exclusive_claiming_destinations.insert(dest.id);
    assert!(
        claims.has_in_flight_runs_or_claims(),
        "(a) exclusive_claiming_destinations blocks shutdown/in-flight check"
    );
    assert!(
        claims.has_any_active_work(),
        "(a) exclusive_claiming_destinations blocks re-exec active-work check"
    );
    claims.exclusive_claiming_destinations.clear();

    let sftp_dest = Destination::new(
        "SFTP",
        DestinationKind::Sftp {
            host: "backup.example.test".to_owned(),
            port: 22,
            user: "alice".to_owned(),
            path: "/srv/repo".to_owned(),
        },
    )
    .expect("sftp dest");
    let token = claims.sftp_setups.begin(&sftp_dest);
    assert!(token.is_some());
    assert!(
        claims.has_in_flight_runs_or_claims(),
        "(b) sftp_setups blocks shutdown/in-flight check"
    );
    assert!(
        claims.has_any_active_work(),
        "(b) sftp_setups blocks re-exec active-work check"
    );
    claims.sftp_setups.end(token);
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_active_work());
}

/// AC-M6-36-9 (c) and AC-M3-11-2: `verify_in_flight` is refcounted per destination, keeps
/// `has_in_flight_runs_or_claims()`, `has_any_active_work()`, and `has_any_activity(dest_id)`
/// `true` while positive (blocking `EjectDestination` and safe-to-remove notices), leaves other
/// destinations idle, and never blocks `RemoveDestination`, backups, restores, mounts, or meta.
#[test]
fn ac_m6_36_9_verify_in_flight_refcounted_and_non_exclusive() {
    let dest = sample_dest();
    let other = sample_dest();
    let mut claims = DestinationClaims::default();
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_active_work());
    assert!(!claims.has_any_activity(&dest.id));

    claims.begin_verify(dest.id.clone());
    claims.begin_verify(dest.id.clone());
    assert_eq!(claims.verify_in_flight_count(&dest.id), 2);
    assert!(
        claims.has_in_flight_runs_or_claims(),
        "AC-M3-11-2: verify_in_flight defers shutdown/in-flight check"
    );
    assert!(
        claims.has_any_active_work(),
        "AC-M3-11-2: verify_in_flight defers re-exec active-work check"
    );
    assert!(
        claims.has_any_activity(&dest.id),
        "verify_in_flight marks the target destination active for EjectDestination and safe notices"
    );
    assert!(!claims.has_any_activity(&other.id));
    assert!(!claims.is_destination_busy(&dest.id));
    assert!(!claims.has_exclusive_run(&dest.id));
    assert!(!claims.meta_destination_busy(&dest.id));
    assert!(!claims.is_busy_for_mount(&dest.id));
    assert!(!claims.destination_in_use(&dest.id));
    assert!(claims.refuse_while_destination_active(&dest.id).is_ok());

    claims.end_verify(&dest.id);
    assert_eq!(claims.verify_in_flight_count(&dest.id), 1);
    assert!(claims.has_in_flight_runs_or_claims());
    assert!(claims.has_any_active_work());
    assert!(claims.has_any_activity(&dest.id));

    claims.end_verify(&dest.id);
    assert_eq!(claims.verify_in_flight_count(&dest.id), 0);
    assert!(!claims.has_in_flight_runs_or_claims());
    assert!(!claims.has_any_active_work());
    assert!(!claims.has_any_activity(&dest.id));
    assert!(claims.verify_in_flight.is_empty());

    claims.ejecting_destinations.insert(dest.id.clone());
    assert!(matches!(
        claims.refuse_while_ejecting(&dest.id),
        Err(KesticServiceErr::AlreadyRunning(_))
    ));
    assert!(claims.refuse_while_ejecting(&other.id).is_ok());
}

/// AC-M6-36-9: an entry in `exclusive_claiming_destinations` alone (without
/// `claiming_destinations`) still prevents `claim_meta_forget`.
#[test]
fn ac_m6_36_9_exclusive_claim_alone_blocks_claim_meta_forget() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = sample_dest();
    let meta_run = Run::new_meta(&clock, dest.id.clone(), None).expect("meta run");
    let mut claims = DestinationClaims::default();
    let _cancel = claims.insert_active_run(
        &meta_run,
        None,
        "Meta",
        progress_for(&meta_run, RunKindCode::Meta),
    );
    claims
        .exclusive_claiming_destinations
        .insert(dest.id.clone());

    assert!(
        !claims.claim_meta_forget(meta_run.id(), &dest.id, false),
        "exclusive_claiming_destinations alone must block claim_meta_forget"
    );
}
