// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::service::restore::runner::RestoreClaim;
use crate::service::state::{DaemonRunConfig, isolated_unit_run_config as isolated_run_config};
use kestic_core::clock::FakeClock;
use kestic_core::model::{Backup, DestinationKind, Run, RunId, Source};
use kestic_i18n::codes::{RunKindCode, RunProgressPhase};
use std::sync::atomic::{AtomicBool, Ordering};
use time::macros::datetime;

fn setup_dest(
    read_only: bool,
) -> (
    tempfile::TempDir,
    Arc<Mutex<DaemonCore>>,
    Destination,
    Arc<AtomicBool>,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let stop_signal = Arc::new(AtomicBool::new(false));
    let cfg = DaemonRunConfig {
        stop_signal: Some(Arc::clone(&stop_signal)),
        clock: Arc::new(FakeClock::new(datetime!(2026-12-28 12:00:00 UTC))),
        ..isolated_run_config(dir.path())
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut dest =
        Destination::new("Vault", DestinationKind::Local { path: repo_dir }).expect("dest");
    dest.read_only = read_only;
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add dest");
    core.persist_config(next).expect("persist config");
    (dir, Arc::new(Mutex::new(core)), dest, stop_signal)
}

fn assert_no_claims(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
    expect_claiming: bool,
) {
    let guard = shared.lock_unpoisoned();
    assert_eq!(
        guard.claims.claiming_destinations.contains(dest_id),
        expect_claiming,
        "claiming_destinations mismatch"
    );
    assert!(
        !guard
            .claims
            .exclusive_claiming_destinations
            .contains(dest_id),
        "exclusive_claiming_destinations must not contain destination after refusal"
    );
}

fn insert_active_backup_run(
    shared: &Arc<Mutex<DaemonCore>>,
    dir: &std::path::Path,
    dest_id: &DestinationId,
) -> RunId {
    let src_dir = dir.join("src");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");
    let backup = Backup::new("Docs", Source::folder(src_dir), dest_id.clone()).expect("backup");
    let clock = FakeClock::new(datetime!(2026-12-28 12:00:00 UTC));
    let backup_run = Run::new_backup(&clock, &backup).expect("run");
    let _cancel = shared.lock_unpoisoned().claims.insert_active_run(
        &backup_run,
        Some(&backup.id),
        "Docs",
        crate::dbus_api::ActiveRunProgressDto {
            run_id: backup_run.id().as_str().to_string(),
            kind: RunKindCode::Backup,
            backup_id: Some(backup.id.as_str().to_string()),
            backup_name: "Docs".to_string(),
            phase: RunProgressPhase::Scanning,
            percent_done: 0.0,
            bytes_done: 0,
            total_bytes: 0,
            files_done: 0,
            speed_bps: 0,
            seconds_remaining: 0,
            errors: 0,
        },
    );
    backup_run.id().clone()
}

/// #836 Item 2: `unlock_destination_async` routes through `refuse_while_restoring` and
/// `claim_exclusive_destination`, refusing when stopping, restoring, read-only, or busy without
/// leaking claim entries.
#[test]
fn item2_unlock_refuses_while_stopping_and_restoring_and_busy_without_leaking_claims() {
    // (a) stopping() == true -> Internal(STOPPING), no claims inserted.
    let (dir, shared, dest, stop_signal) = setup_dest(false);
    stop_signal.store(true, Ordering::SeqCst);
    let err = unlock_destination_async(&shared, dest.id.as_str())
        .expect_err("must refuse while stopping");
    assert!(
        matches!(err, KesticServiceErr::Internal(ref msg) if msg.contains("stopping")),
        "(a) expected Internal(STOPPING)"
    );
    assert_no_claims(&shared, &dest.id, false);
    stop_signal.store(false, Ordering::SeqCst);

    // (b) active restore claim -> RestoreRunning, no claims inserted.
    let restore_id = RunId::generate().expect("run id");
    {
        let mut guard = shared.lock_unpoisoned();
        guard.claims.restore_claims.insert(
            restore_id.clone(),
            RestoreClaim {
                destination_id: dest.id.clone(),
                target: std::path::PathBuf::from("/tmp/restore-target"),
            },
        );
    }
    let err = unlock_destination_async(&shared, dest.id.as_str())
        .expect_err("must refuse while restoring");
    assert!(
        matches!(err, KesticServiceErr::RestoreRunning(_)),
        "(b) expected RestoreRunning"
    );
    assert_no_claims(&shared, &dest.id, false);
    shared
        .lock_unpoisoned()
        .claims
        .restore_claims
        .remove(&restore_id);

    // (c1) kit testing -> AlreadyRunning, no exclusive claim leaked.
    shared
        .lock_unpoisoned()
        .claims
        .kit_testing_destinations
        .insert(dest.id.clone());
    let err = unlock_destination_async(&shared, dest.id.as_str())
        .expect_err("must refuse during kit test");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(_)),
        "(c1) expected AlreadyRunning during kit test"
    );
    assert_no_claims(&shared, &dest.id, false);
    shared
        .lock_unpoisoned()
        .claims
        .kit_testing_destinations
        .remove(&dest.id);

    // (c2) active claiming_destinations -> AlreadyRunning, no exclusive claim leaked.
    shared
        .lock_unpoisoned()
        .claims
        .claiming_destinations
        .insert(dest.id.clone());
    let err =
        unlock_destination_async(&shared, dest.id.as_str()).expect_err("must refuse while claimed");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(_)),
        "(c2) expected AlreadyRunning while claimed"
    );
    assert_no_claims(&shared, &dest.id, true);
    shared
        .lock_unpoisoned()
        .claims
        .claiming_destinations
        .remove(&dest.id);

    // (c3) active backup run in active_runs -> AlreadyRunning, no exclusive claim leaked.
    let run_id = insert_active_backup_run(&shared, dir.path(), &dest.id);
    let err = unlock_destination_async(&shared, dest.id.as_str())
        .expect_err("must refuse during backup run");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(_)),
        "(c3) expected AlreadyRunning during backup run"
    );
    assert_no_claims(&shared, &dest.id, false);
    shared.lock_unpoisoned().claims.active_runs.remove(&run_id);

    // (c4) mounted -> AlreadyRunning, no claims leaked.
    shared
        .lock_unpoisoned()
        .claims
        .mounted_destinations
        .insert(dest.id.clone());
    let err =
        unlock_destination_async(&shared, dest.id.as_str()).expect_err("must refuse while mounted");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(_)),
        "(c4) expected AlreadyRunning while mounted"
    );
    assert_no_claims(&shared, &dest.id, false);
    shared
        .lock_unpoisoned()
        .claims
        .mounted_destinations
        .remove(&dest.id);

    // (c5) key flow -> AlreadyRunning, no claims leaked.
    shared
        .lock_unpoisoned()
        .claims
        .key_flow_destinations
        .insert(dest.id.clone());
    let err = unlock_destination_async(&shared, dest.id.as_str())
        .expect_err("must refuse during key flow");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(_)),
        "(c5) expected AlreadyRunning during key flow"
    );
    assert_no_claims(&shared, &dest.id, false);
    shared
        .lock_unpoisoned()
        .claims
        .key_flow_destinations
        .remove(&dest.id);

    // (c6) meta dispatching -> AlreadyRunning, no claims leaked.
    shared
        .lock_unpoisoned()
        .claims
        .meta_dispatching
        .insert(dest.id.clone());
    let err =
        unlock_destination_async(&shared, dest.id.as_str()).expect_err("must refuse during meta");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(_)),
        "(c6) expected AlreadyRunning during meta"
    );
    assert_no_claims(&shared, &dest.id, false);
    shared
        .lock_unpoisoned()
        .claims
        .meta_dispatching
        .remove(&dest.id);

    // (d) read_only = true -> ReadOnlyDestination, no claims leaked.
    let (_dir_ro, shared_ro, dest_ro, _stop_ro) = setup_dest(true);
    let err = unlock_destination_async(&shared_ro, dest_ro.id.as_str())
        .expect_err("must refuse read-only");
    assert!(
        matches!(err, KesticServiceErr::ReadOnlyDestination(ref id) if id == dest_ro.id.as_str()),
        "(d) expected ReadOnlyDestination"
    );
    assert_no_claims(&shared_ro, &dest_ro.id, false);
}
