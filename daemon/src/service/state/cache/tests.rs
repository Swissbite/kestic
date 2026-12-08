// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::FakeClock;
use kestic_core::excludes::Source;
use kestic_core::model::{Backup, Destination, DestinationKind};
use std::path::PathBuf;
use time::macros::datetime;

/// AC-M7-511-7 (a): `StateCaches` performs write-through updates to SQLite and keeps sorted,
/// deduplicated run history and runtime caches synchronized.
#[test]
fn ac_511_7_state_caches_write_through_and_run_ordering() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut history = RunHistory::open(dir.path()).expect("open history");
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest = Destination::new(
        "Repo",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo"),
        },
    )
    .expect("dest");
    let backup =
        Backup::new("Docs", Source::folder(PathBuf::from("/tmp/docs")), dest.id).expect("backup");

    let mut caches = StateCaches::default();
    let mut rs = caches.load_backup_runtime_state(&history, &backup.id);
    assert!(!rs.pending_forget);

    rs.pending_forget = true;
    caches
        .store_backup_runtime_state(&history, &backup.id, &rs)
        .expect("store");
    assert!(caches.is_pending_forget(&history, &backup.id));
    assert!(history.is_pending_forget(&backup.id).expect("sql"));

    let mut r_early = Run::new_backup(&clock, &backup).expect("r1");
    r_early.status = RunStatus::Ok;
    caches
        .upsert_run(&mut history, &r_early, &[])
        .expect("upsert1");

    let clock2 = FakeClock::new(datetime!(2026-12-01 11:00 UTC));
    let mut r_late = Run::new_backup(&clock2, &backup).expect("r2");
    r_late.status = RunStatus::Pending;
    caches
        .upsert_run(&mut history, &r_late, &[])
        .expect("upsert2");

    assert_eq!(caches.runs.len(), 2);
    assert_eq!(caches.runs[0].id, r_late.id);
    assert!(caches.has_pending_backup_run(&backup.id));

    caches
        .delete_pending_runs(&history, &backup.id)
        .expect("delete pending");
    assert_eq!(caches.runs.len(), 1);
    assert_eq!(caches.runs[0].id, r_early.id);
    assert!(!caches.has_pending_backup_run(&backup.id));

    caches
        .clear_backup_state(&history, &backup.id)
        .expect("clear backup");
    assert!(!caches.is_pending_forget(&history, &backup.id));
}
