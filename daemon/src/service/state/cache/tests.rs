// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::FakeClock;
use kestic_core::model::{Backup, Destination, DestinationKind, Source};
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
    r_early.finish_ok(&clock, Some(0)).expect("finish ok");
    caches
        .upsert_run(&mut history, &r_early, &[])
        .expect("upsert1");

    let clock2 = FakeClock::new(datetime!(2026-12-01 11:00 UTC));
    let r_late =
        Run::new_pending_backup(&clock2, &backup, kestic_core::model::PendingReason::Queued)
            .expect("r2");
    caches
        .upsert_run(&mut history, &r_late, &[])
        .expect("upsert2");

    assert_eq!(caches.runs.len(), 2);
    assert_eq!(caches.runs[0].id(), r_late.id());
    assert!(caches.has_pending_backup_run(&backup.id));

    caches
        .delete_pending_runs(&history, &backup.id)
        .expect("delete pending");
    assert_eq!(caches.runs.len(), 1);
    assert_eq!(caches.runs[0].id(), r_early.id());
    assert!(!caches.has_pending_backup_run(&backup.id));

    caches
        .clear_backup_state(&history, &backup.id)
        .expect("clear backup");
    assert!(!caches.is_pending_forget(&history, &backup.id));
}

/// AC-M7-511-7 (a): `ProbeCache::record_probe` sets and clears the blocking retry cooldown across
/// `BLOCKING_PROBE_RETRY_SECS`.
#[test]
fn ac_511_7_probe_cache_blocking_cooldown_and_expiry() {
    use crate::dbus_api::{BlockingStateDto, ResticStatusDto, SecretStoreStatusDto};
    use kestic_i18n::codes::{BlockingKind, ResticSourceCode};

    let t0 = datetime!(2026-12-01 10:00 UTC);
    let restic_ok = ResticStatusDto {
        valid: true,
        binary_path: Some("/usr/bin/restic".to_string()),
        version: Some("0.18.0".to_string()),
        error_kind: None,
        found_version: None,
        detail: None,
        path_problem: None,
        source: ResticSourceCode::Automatic,
        system: None,
        app_managed: None,
        offer_switch_to_system: false,
        install_id: None,
    };
    let secret_ok = SecretStoreStatusDto {
        available: true,
        locked: false,
        detail: None,
    };
    let mut probes = ProbeCache::new((restic_ok.clone(), secret_ok.clone(), None));
    assert!(!probes.scheduled_probe_blocked(t0));

    let secret_locked = SecretStoreStatusDto {
        available: true,
        locked: true,
        detail: Some("locked".to_string()),
    };
    let blocked = BlockingStateDto {
        kind: BlockingKind::SecretStoreLocked,
    };
    probes.record_probe((restic_ok.clone(), secret_locked, Some(blocked)), t0);
    assert!(probes.scheduled_probe_blocked(t0 + time::Duration::seconds(30)));
    assert!(!probes.scheduled_probe_blocked(t0 + time::Duration::seconds(60)));

    probes.record_probe(
        (restic_ok, secret_ok, None),
        t0 + time::Duration::seconds(61),
    );
    assert!(!probes.scheduled_probe_blocked(t0 + time::Duration::seconds(62)));
}

/// AC-M1-23-3: availability cache reuses results within the 60 s TTL and refreshes strictly
/// after 60 s (or when `force` is set).
#[test]
fn ac_m1_23_3_probe_cache_availability_ttl() {
    use crate::dbus_api::{ResticStatusDto, SecretStoreStatusDto};
    use kestic_i18n::codes::ResticSourceCode;

    let t0 = datetime!(2026-12-01 12:00 UTC);
    let restic_ok = ResticStatusDto {
        valid: true,
        binary_path: Some("/usr/bin/restic".to_string()),
        version: Some("0.18.0".to_string()),
        error_kind: None,
        found_version: None,
        detail: None,
        path_problem: None,
        source: ResticSourceCode::Automatic,
        system: None,
        app_managed: None,
        offer_switch_to_system: false,
        install_id: None,
    };
    let secret_ok = SecretStoreStatusDto {
        available: true,
        locked: false,
        detail: None,
    };
    let mut probes = ProbeCache::new((restic_ok, secret_ok, None));
    assert!(probes.availability_refresh_due(t0, false));

    probes.last_availability_check = Some(t0);
    assert!(!probes.availability_refresh_due(t0, false));
    assert!(!probes.availability_refresh_due(t0 + time::Duration::seconds(30), false));
    assert!(!probes.availability_refresh_due(t0 + time::Duration::seconds(60), false));
    assert!(probes.availability_refresh_due(t0 + time::Duration::seconds(30), true));
    assert!(probes.availability_refresh_due(t0 + time::Duration::seconds(61), false));
}
