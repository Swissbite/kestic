// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::removable_drives::LocalDestinationProbe;
use crate::service::state::DaemonRunConfig;

fn colliding_fixture() -> (
    tempfile::TempDir,
    Arc<Mutex<DaemonCore>>,
    Destination,
    std::path::PathBuf,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let old_path = dir.path().join("media/Drive/repo");
    let shifted_path = dir.path().join("media/Drive1/repo");
    std::fs::create_dir_all(&old_path).expect("mkdir old");
    std::fs::create_dir_all(&shifted_path).expect("mkdir shifted");

    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut usb = Destination::new("USB", DestinationKind::Local { path: old_path }).expect("usb");
    usb.is_removable = true;
    usb.fs_uuid = Some("uuid-collide".to_string());
    let other = Destination::new(
        "Other",
        DestinationKind::Local {
            path: shifted_path.clone(),
        },
    )
    .expect("other");
    core.config.destinations.push(usb.clone());
    core.config.destinations.push(other);
    (dir, Arc::new(Mutex::new(core)), usb, shifted_path)
}

fn colliding_probe(
    dest_id: &DestinationId,
    shifted_path: std::path::PathBuf,
) -> LocalDestinationProbe {
    LocalDestinationProbe {
        availability: DestinationAvailabilityDto {
            destination_id: dest_id.as_str().to_string(),
            reachable: true,
            detail: None,
            checked_at_unix: 1,
        },
        is_removable: true,
        connected: true,
        uuid_mismatch: None,
        shifted_path: Some(shifted_path),
        refreshed_label: None,
    }
}

/// AC-M1-12-3: once `shutdown_flag` is set, background probe helpers and
/// `refresh_availability_unlocked` bail early without mutating availability or setting
/// `*_in_flight`.
#[test]
fn ac_m1_12_3_probes_bail_early_when_stopping() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    core.config.destinations.push(dest.clone());
    core.shutdown_flag.store(true, Ordering::SeqCst);
    let shared = Arc::new(Mutex::new(core));
    let (before_snap, before_last_check, before_dest_avail) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.current_availability_snapshot(),
            guard.probes.last_availability_check,
            guard.probes.dest_availability.get(&dest.id).cloned(),
        )
    };

    let snap = refresh_availability_unlocked(&shared, true);
    assert_eq!(snap, before_snap);
    trigger_background_availability_probe(Arc::clone(&shared));
    trigger_background_source_probe(Arc::clone(&shared));

    let guard = shared.lock_unpoisoned();
    assert!(!guard.probes.availability_probe_in_flight);
    assert!(!guard.probes.source_probe_in_flight);
    assert!(!guard.probes.restic_availability_in_flight);
    assert_eq!(guard.probes.last_availability_check, before_last_check);
    assert_eq!(
        guard.probes.dest_availability.get(&dest.id).cloned(),
        before_dest_avail
    );
}

/// AC-M9-706-3: when a removable destination shifts to a path already claimed by another
/// configured destination, `apply_shift_collision_check` marks it unreachable/disconnected instead
/// of reporting `reachable == true` on the stale path.
#[test]
fn ac_m9_706_3_probe_removable_for_run_refuses_duplicate_shift_collision() {
    let (_dir, shared, mut usb, shifted_path) = colliding_fixture();
    let old_kind = usb.kind.clone();
    let probe = colliding_probe(&usb.id, shifted_path);
    let out = apply_shift_collision_check(&shared, &mut usb, probe);
    assert!(!out.availability.reachable);
    assert!(!out.connected);
    assert!(out.shifted_path.is_none());
    assert_eq!(usb.kind, old_kind);
    assert!(
        out.availability
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("conflicts with another destination"))
    );
}

/// AC-M9-706-4: `apply_removable_probe_results` refuses a shifted mountpoint that collides with
/// another configured destination even when called directly from background/monitor refresh paths:
/// marks unreachable/disconnected, keeps `dest.kind` unchanged, and does not arm `OnConnect`.
#[test]
fn ac_m9_706_4_apply_removable_probe_results_refuses_shift_collision() {
    use kestic_core::model::{Schedule, Source};
    use kestic_core::mount::SourceCheckResult;

    let (dir, shared, usb, shifted_path) = colliding_fixture();
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");
    let mut backup = Backup::new("Photos", Source::folder(&src_dir), usb.id.clone()).expect("bk");
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 1,
    };
    let old_kind = usb.kind.clone();
    let now = time::macros::datetime!(2026-12-22 10:00:00 UTC);

    {
        let mut guard = shared.lock_unpoisoned();
        guard.config.backups.push(backup.clone());
        guard
            .probes
            .removable_connected
            .insert(usb.id.clone(), false);
        guard
            .probes
            .source_availability
            .insert(backup.id.clone(), SourceCheckResult::Available);
        let probe = colliding_probe(&usb.id, shifted_path.clone());
        let applied =
            apply_removable_probe_results(&mut guard, vec![(usb.id.clone(), probe)], now, true);
        assert!(
            applied
                .collision_for(&usb.id)
                .is_some_and(|d| d.contains("conflicts with another destination")),
            "colliding shift must be reported back to caller"
        );
        let probe_single = colliding_probe(&usb.id, shifted_path);
        let (_notices, single_unreachable) =
            apply_single_removable_probe(&mut guard, &usb.id, probe_single, now, false);
        assert!(
            single_unreachable
                .as_deref()
                .is_some_and(|d| d.contains("conflicts with another destination")),
            "apply_single_removable_probe must surface under-lock shift collision even when input probe was reachable"
        );
    }

    let guard = shared.lock_unpoisoned();
    let avail = guard
        .probes
        .dest_availability
        .get(&usb.id)
        .expect("availability recorded");
    assert!(!avail.reachable, "colliding shift must not be reachable");
    assert!(
        avail
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("conflicts with another destination"))
    );
    assert_eq!(
        guard.probes.removable_connected.get(&usb.id).copied(),
        Some(false)
    );
    assert_eq!(
        guard.config.destination(&usb.id).expect("usb").kind,
        old_kind
    );
    assert!(
        !guard.ephemeral.armed_on_connect.contains_key(&backup.id),
        "colliding shift must not arm OnConnect backup"
    );
}

/// AC-M9-707-2 (#771-1.2a): checking whether maintenance is due on a removable destination must
/// not mutate SQLite maintenance backoff state, and when `enable_scheduler == false`,
/// `maybe_emit_removable_safe_notice` must not defer waiting for scheduled backups/maintenance.
#[test]
fn ac_m9_707_2_maintenance_due_check_is_read_only_and_respects_scheduler_disabled() {
    use crate::notifications::{InMemoryNotificationSink, KesticEvent};
    use crate::removable_drives::FakeRemovableDriveProbe;
    use crate::service::schedule::is_destination_maintenance_due;
    use kestic_core::clock::FakeClock;
    use kestic_core::model::{
        MaintenanceEntrySchedule, MaintenanceSchedule, Schedule, Source, TimeOfDay,
    };
    use time::macros::datetime;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("media/USB/repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let failed_at = datetime!(2026-12-01 02:00:00 UTC);
    let now = datetime!(2026-12-20 12:00:00 UTC);
    let notif_sink = Arc::new(InMemoryNotificationSink::new());
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        secret_store: Some(Arc::new(kestic_core::secrets::InMemorySecretStore::new())),
        clock: Arc::new(FakeClock::new(now)),
        enable_scheduler: false,
        monitor_bus: crate::monitors::MonitorBusConfig {
            use_session_bus: true,
            enable_watcher: false,
            ..Default::default()
        },
        notification_sink: Some(notif_sink.clone()),
        removable_drive_probe: Some(Arc::new(FakeRemovableDriveProbe::new(false))),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut usb = Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("usb");
    usb.is_removable = true;
    usb.fs_uuid = Some("uuid-ro-check".to_owned());
    usb.maintenance = MaintenanceSchedule {
        prune: MaintenanceEntrySchedule::Weekly {
            weekday: kestic_core::model::Weekday::Sunday,
            time: TimeOfDay::new(3, 0).expect("time"),
        },
        check: MaintenanceEntrySchedule::ManualOnly,
    };
    let mut backup = Backup::new("Docs", Source::folder(&src_dir), usb.id.clone()).expect("bk");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    core.config.destinations.push(usb.clone());
    core.config.backups.push(backup);

    // Seed maintenance failure backoff from an earlier slot so a mutating tick would clear it.
    let mut ds = core.load_destination_maintenance_state(&usb.id);
    ds.baseline_at = Some(failed_at - time::Duration::days(1));
    ds.last_maintenance_failure_at = Some(failed_at);
    ds.maintenance_backoff_attempt = 2;
    ds.maintenance_backoff_until = Some(now + time::Duration::hours(1));
    core.store_destination_maintenance_state(&usb.id, &ds)
        .expect("store maint state");

    let due = is_destination_maintenance_due(&core, &usb, now);
    assert!(
        due,
        "newer weekly slot arrived after failure, so prune is due"
    );
    let persisted = core.load_destination_maintenance_state(&usb.id);
    assert_eq!(
        persisted.maintenance_backoff_attempt, 2,
        "read-only maintenance due check must not clear persisted SQLite backoff attempt"
    );
    assert!(
        persisted.maintenance_backoff_until.is_some(),
        "read-only maintenance due check must not clear persisted SQLite backoff_until"
    );

    // With enable_scheduler == false, maybe_emit_removable_safe_notice must not defer for due
    // maintenance or due backups (so it consumes pending_removable_safe_notice immediately).
    core.ephemeral
        .pending_removable_safe_notice
        .insert(usb.id.clone());
    let shared = Arc::new(Mutex::new(core));
    maybe_emit_removable_safe_notice(&shared, &usb.id);
    assert!(
        !shared
            .lock_unpoisoned()
            .ephemeral
            .pending_removable_safe_notice
            .contains(&usb.id),
        "maybe_emit_removable_safe_notice must not defer when scheduler is disabled"
    );
    let notices = notif_sink.take();
    assert_eq!(notices.len(), 1, "expected 1 safe-removal notification");
    assert_eq!(notices[0].event, KesticEvent::RemovableBackupFinished);
    assert!(
        notices[0].actions.is_empty(),
        "unmounted removable drive must not include EjectDestination action"
    );
}

/// #835: `release_claim_and_drain` releases the destination claim, disarms the guard, and drains
/// `removable_reprobe_pending` (spawning a background refresh unless `stopping()` is true).
#[test]
fn release_claim_and_drain_triggers_pending_removable_reprobe() {
    use kestic_core::clock::{Clock, FakeClock};
    use kestic_core::model::ResticProvider;
    use kestic_core::mount::{FakeMountInspector, FakeMountState};
    use kestic_core::secrets::InMemorySecretStore;
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;
    use time::macros::datetime;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("media/USB/repo");
    let empty_bin = dir.path().join("empty-bin");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&empty_bin).expect("mkdir empty-bin");
    let t0 = datetime!(2026-12-26 09:00:00 UTC);
    let clock = Arc::new(FakeClock::new(t0));
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        clock: Arc::clone(&clock) as Arc<dyn Clock>,
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        mount_inspector: Some(Arc::new(FakeMountInspector::new(FakeMountState::default()))),
        program_search_path: Some(empty_bin.into_os_string()),
        enable_system_monitors: false,
        enable_scheduler: false,
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    core.config.restic_provider = ResticProvider::Custom {
        path: dir.path().join("no-restic"),
    };
    let mut usb = Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("usb");
    usb.is_removable = true;
    usb.fs_uuid = Some("uuid-reprobe-drain".to_owned());
    let shared = Arc::new(Mutex::new(core));

    // (a) Active claim + removable_reprobe_pending (not stopping) drains and triggers refresh.
    let (mut claim_guard, before_check) = {
        let mut guard = shared.lock_unpoisoned();
        let cg = guard
            .claim_exclusive_destination(&shared, &usb, false)
            .expect("claim");
        guard
            .probes
            .removable_reprobe_pending
            .insert(usb.id.clone());
        (cg, guard.probes.last_availability_check)
    };
    clock.advance(Duration::from_secs(1));
    release_claim_and_drain(&shared, &usb.id, &mut claim_guard);
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            !guard.claims.claiming_destinations.contains(&usb.id),
            "(a) claiming_destinations must be released"
        );
        assert!(
            !guard
                .claims
                .exclusive_claiming_destinations
                .contains(&usb.id),
            "(a) exclusive_claiming_destinations must be released"
        );
        assert!(
            !guard.probes.removable_reprobe_pending.contains(&usb.id),
            "(a) removable_reprobe_pending must be drained"
        );
    }
    wait_until_within(
        Duration::from_secs(5),
        "background availability refresh completes",
        || shared.lock_unpoisoned().probes.last_availability_check != before_check,
    );

    // (b) claim_guard was disarmed: re-populating claim & pending sets then dropping is a no-op.
    {
        let mut guard = shared.lock_unpoisoned();
        guard.claims.claiming_destinations.insert(usb.id.clone());
        guard
            .probes
            .removable_reprobe_pending
            .insert(usb.id.clone());
    }
    drop(claim_guard);
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            guard.claims.claiming_destinations.contains(&usb.id),
            "(b) dropping disarmed claim_guard must not remove claiming_destinations"
        );
        assert!(
            guard.probes.removable_reprobe_pending.contains(&usb.id),
            "(b) dropping disarmed claim_guard must not remove removable_reprobe_pending"
        );
        let mut guard = guard;
        guard.claims.claiming_destinations.remove(&usb.id);
        guard.probes.removable_reprobe_pending.remove(&usb.id);
    }

    // (c) While stopping, claim is released, pending flag stays intact, and no refresh spawns.
    let (mut stop_guard, stop_before_check) = {
        let mut guard = shared.lock_unpoisoned();
        let cg = guard
            .claim_exclusive_destination(&shared, &usb, false)
            .expect("claim before stop");
        guard
            .probes
            .removable_reprobe_pending
            .insert(usb.id.clone());
        guard.shutdown_flag.store(true, Ordering::SeqCst);
        (cg, guard.probes.last_availability_check)
    };
    clock.advance(Duration::from_secs(1));
    release_claim_and_drain(&shared, &usb.id, &mut stop_guard);
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            !guard.claims.claiming_destinations.contains(&usb.id),
            "(c) claiming_destinations must be released while stopping"
        );
        assert!(
            guard.probes.removable_reprobe_pending.contains(&usb.id),
            "(c) removable_reprobe_pending stays set while stopping"
        );
        assert_eq!(
            guard.probes.last_availability_check, stop_before_check,
            "(c) no refresh spawned while stopping"
        );
    }
}
