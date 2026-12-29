// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use std::sync::atomic::{AtomicBool, Ordering};

/// AC-M9-707-3: `legacy_mount_point_for` resolves the actual mountpoint from `mountinfo`
/// without truncating `/media/<user>/<label>` to `/media/<user>`, so unrelated drives under
/// `/media/<user>/*` are never treated as eject siblings.
#[test]
fn ac_m9_707_3_legacy_mount_point_does_not_merge_unrelated_drives_under_media_user() {
    let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
35 20 8:17 / /media/alice/UsbA rw,relatime - ext4 /dev/sdb1 rw\n\
36 20 8:33 / /media/alice/UsbB rw,relatime - ext4 /dev/sdc1 rw\n";
    let inspector = FakeMountInspector::new(FakeMountState {
        mountinfo: mountinfo.to_string(),
        ..Default::default()
    });

    let dest_a1 = Destination::new(
        "UsbA1",
        DestinationKind::Local {
            path: PathBuf::from("/media/alice/UsbA/repo1"),
        },
    )
    .expect("dest A1");
    let dest_a2 = Destination::new(
        "UsbA2",
        DestinationKind::Local {
            path: PathBuf::from("/media/alice/UsbA/repo2"),
        },
    )
    .expect("dest A2");
    let dest_b = Destination::new(
        "UsbB",
        DestinationKind::Local {
            path: PathBuf::from("/media/alice/UsbB/repo"),
        },
    )
    .expect("dest B");

    let mp_a = legacy_mount_point_for(&dest_a1, &inspector);
    assert_eq!(
        mp_a.as_deref(),
        Some(Path::new("/media/alice/UsbA")),
        "must resolve exact /media/<user>/<label> mountpoint, not /media/<user>"
    );

    let config = AppConfig {
        destinations: vec![dest_a1.clone(), dest_a2.clone(), dest_b.clone()],
        ..Default::default()
    };
    let (same_fs, same_drive) = collect_eject_siblings(&config, &dest_a1, None, mp_a.as_deref());
    assert!(same_fs.contains(&dest_a1.id));
    assert!(same_fs.contains(&dest_a2.id));
    assert!(
        !same_fs.contains(&dest_b.id) && !same_drive.contains(&dest_b.id),
        "unrelated drive /media/alice/UsbB must not be treated as a sibling of /media/alice/UsbA: same_fs={same_fs:?} same_drive={same_drive:?}"
    );

    // Unmounted path with no matching mountinfo entry returns None (no wildcard /media/<user>).
    let unmounted = Destination::new(
        "Unmounted",
        DestinationKind::Local {
            path: PathBuf::from("/media/alice/MissingUsb/repo"),
        },
    )
    .expect("unmounted");
    assert_eq!(legacy_mount_point_for(&unmounted, &inspector), None);
}

/// AC-M9-707-3: `verify_eject_destination_unchanged` rejects a TOCTOU destination edit
/// between Lock #1 (UDisks2 inspection) and Lock #2 (claim acquisition) with `AlreadyRunning`.
#[test]
fn ac_m9_707_3_eject_rejects_toctou_destination_change() {
    let mut initial = Destination::new(
        "UsbA",
        DestinationKind::Local {
            path: PathBuf::from("/media/alice/UsbA/repo"),
        },
    )
    .expect("initial");
    initial.is_removable = true;
    initial.fs_uuid = Some("uuid-a".to_string());

    assert!(
        verify_eject_destination_unchanged(&initial, &initial.kind, &initial.fs_uuid).is_ok(),
        "unchanged destination passes TOCTOU check"
    );

    let mut edited_kind = initial.clone();
    edited_kind.kind = DestinationKind::Local {
        path: PathBuf::from("/media/alice/UsbB/repo"),
    };
    assert!(
        matches!(
            verify_eject_destination_unchanged(&edited_kind, &initial.kind, &initial.fs_uuid),
            Err(KesticServiceErr::AlreadyRunning(_))
        ),
        "changed destination kind between Lock #1 and Lock #2 must be rejected"
    );

    let mut edited_uuid = initial.clone();
    edited_uuid.fs_uuid = Some("uuid-b".to_string());
    assert!(
        matches!(
            verify_eject_destination_unchanged(&edited_uuid, &initial.kind, &initial.fs_uuid),
            Err(KesticServiceErr::AlreadyRunning(_))
        ),
        "changed fs_uuid between Lock #1 and Lock #2 must be rejected"
    );
}

/// AC-M9-706-4 (a) & AC-M9-706-5 (c): a non-arming probe (`allow_arming == false`) seeing
/// `connected == true` when `was_connected == Some(false)` updates cached reachability without
/// consuming the `false -> true` edge, advancing `dest_availability_seq`, or clearing
/// `removable_reprobe_pending`, while startup (`was_connected == None`) still records
/// `Some(true)` so already-mounted drives do not spuriously arm.
#[test]
fn ac_m9_706_4_non_arming_probe_preserves_edge_and_seq_while_startup_preserves_5c() {
    use crate::service::state::isolated_unit_run_config;
    use kestic_core::model::Source;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("usb/repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let cfg = isolated_unit_run_config(dir.path());
    let mut core = DaemonCore::new(&cfg).expect("core");
    let mut usb = Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("dest");
    usb.is_removable = true;
    usb.fs_uuid = Some("uuid-edge".to_string());
    let mut backup = Backup::new("USB Bk", Source::folder(src_dir), usb.id.clone()).expect("b");
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 24,
    };
    core.config.destinations.push(usb.clone());
    core.config.backups.push(backup.clone());

    let now = time::macros::datetime!(2026-12-01 12:00:00 UTC);
    let mk_probe = |connected: bool| LocalDestinationProbe {
        availability: DestinationAvailabilityDto {
            destination_id: usb.id.as_str().to_string(),
            reachable: connected,
            detail: (!connected).then(|| "removable drive not connected".to_string()),
            checked_at_unix: now.unix_timestamp(),
        },
        is_removable: true,
        connected,
        uuid_mismatch: None,
        shifted_path: None,
        refreshed_label: None,
    };

    // Startup (AC-M9-706-5(c)): was_connected == None -> non-arming probe records Some(true)
    // without arming, so subsequent arming probe does not spuriously arm.
    core.probes.removable_connected.remove(&usb.id);
    let _ = apply_single_removable_probe(&mut core, &usb.id, mk_probe(true), now, false);
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(true),
        "AC-M9-706-5(c): startup non-arming probe must record Some(true)"
    );
    assert!(
        !core.ephemeral.armed_on_connect.contains_key(&backup.id),
        "AC-M9-706-5(c): startup probe must not arm"
    );
    let _ =
        apply_removable_probe_results(&mut core, vec![(usb.id.clone(), mk_probe(true))], now, true);
    assert!(
        !core.ephemeral.armed_on_connect.contains_key(&backup.id),
        "AC-M9-706-5(c): arming probe after already-mounted startup must not arm"
    );

    // Transition disconnected -> connected with racing non-arming probe before arming probe.
    let _ = apply_removable_probe_results(
        &mut core,
        vec![(usb.id.clone(), mk_probe(false))],
        now,
        true,
    );
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(false)
    );
    core.probes.removable_reprobe_pending.insert(usb.id.clone());
    let seq_before = core.probes.dest_availability_seq(&usb.id);

    let _ = apply_single_removable_probe(&mut core, &usb.id, mk_probe(true), now, false);
    assert!(
        core.probes
            .dest_availability
            .get(&usb.id)
            .is_some_and(|a| a.reachable),
        "non-arming probe still updates cached reachability"
    );
    assert_eq!(
        core.probes.dest_availability_seq(&usb.id),
        seq_before,
        "non-arming probe must not advance dest_availability_seq and invalidate in-flight arming probe"
    );
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(false),
        "non-arming probe must preserve false -> true arming edge"
    );
    assert!(
        core.probes.removable_reprobe_pending.contains(&usb.id),
        "non-arming probe must not clear removable_reprobe_pending"
    );
    assert!(!core.ephemeral.armed_on_connect.contains_key(&backup.id));

    // Now the racing arming probe applies and arms OnConnect.
    let _ =
        apply_removable_probe_results(&mut core, vec![(usb.id.clone(), mk_probe(true))], now, true);
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(true)
    );
    assert!(!core.probes.removable_reprobe_pending.contains(&usb.id));
    assert_eq!(
        core.ephemeral.armed_on_connect.get(&backup.id).copied(),
        Some(now),
        "arming probe after non-arming probe must arm OnConnect with armed_at"
    );
}

/// AC-M9-706-1: `probe_removable_for_run` gates on `is_removable_or_legacy_media()` rather than
/// `fs_uuid.is_some()`, so unmounted pre-M15 `/media` / `/run/media` configs without `fs_uuid`
/// are rejected as disconnected instead of returning `None`.
#[test]
fn ac_m9_706_1_probe_removable_for_run_rejects_unmounted_legacy_media() {
    use crate::service::DaemonRunConfig;
    use crate::service::state::isolated_unit_run_config;

    let dir = tempfile::tempdir().expect("tempdir");
    let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
25 20 0:23 / /run rw,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw,mode=755\n";
    let cfg = DaemonRunConfig {
        mount_inspector: Some(Arc::new(FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo.to_string(),
            ..Default::default()
        }))),
        ..isolated_unit_run_config(dir.path())
    };
    let core = DaemonCore::new(&cfg).expect("core");
    let shared = Arc::new(Mutex::new(core));

    let mut legacy_media = Destination::new(
        "LegacyMedia",
        DestinationKind::Local {
            path: PathBuf::from("/media/alice/LegacyUsb/repo"),
        },
    )
    .expect("dest");
    assert!(!legacy_media.is_removable);
    assert!(legacy_media.fs_uuid.is_none());

    let probe = probe_removable_for_run(&shared, &mut legacy_media, 1_700_000_000)
        .expect("probe_removable_for_run must probe legacy /media destinations without fs_uuid");
    assert!(!probe.availability.reachable);
    assert_eq!(
        probe.availability.detail.as_deref(),
        Some("removable drive not connected")
    );
}

/// AC-M9-706-4 (a): a non-arming `true -> false` probe (e.g. unplug or UUID mismatch)
/// must advance `dest_availability_seq` so an older in-flight `connected = true` arming
/// probe is discarded instead of overwriting reachability/mismatch state and spuriously
/// arming `OnConnect`.
#[test]
fn ac_m9_706_4_non_arming_disconnect_advances_seq_and_blocks_stale_arming_probe() {
    use crate::service::destination::availability::collect_eligible_local_probes;
    use crate::service::state::isolated_unit_run_config;
    use kestic_core::model::Source;
    use std::collections::HashMap;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("usb/repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let cfg = isolated_unit_run_config(dir.path());
    let mut core = DaemonCore::new(&cfg).expect("core");
    let mut usb = Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("dest");
    usb.is_removable = true;
    usb.fs_uuid = Some("uuid-expected".to_string());
    let mut backup = Backup::new("USB Bk", Source::folder(src_dir), usb.id.clone()).expect("b");
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 24,
    };
    core.config.destinations.push(usb.clone());
    core.config.backups.push(backup.clone());

    let now = time::macros::datetime!(2026-12-01 12:00:00 UTC);
    let connected_probe = LocalDestinationProbe {
        availability: DestinationAvailabilityDto {
            destination_id: usb.id.as_str().to_string(),
            reachable: true,
            detail: None,
            checked_at_unix: now.unix_timestamp(),
        },
        is_removable: true,
        connected: true,
        uuid_mismatch: None,
        shifted_path: None,
        refreshed_label: None,
    };
    let mismatch_probe = LocalDestinationProbe {
        availability: DestinationAvailabilityDto {
            destination_id: usb.id.as_str().to_string(),
            reachable: false,
            detail: Some("different drive mounted at path".to_string()),
            checked_at_unix: now.unix_timestamp() + 1,
        },
        is_removable: true,
        connected: false,
        uuid_mismatch: Some(("uuid-other".to_string(), "OtherUSB".to_string())),
        shifted_path: None,
        refreshed_label: None,
    };

    // Start in connected state and snapshot seq for an older in-flight arming probe.
    let _ = apply_removable_probe_results(
        &mut core,
        vec![(usb.id.clone(), connected_probe.clone())],
        now,
        true,
    );
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(true)
    );
    let in_flight_seq = core.probes.dest_availability_seq(&usb.id);
    let prev_checked = HashMap::from([(usb.id.clone(), in_flight_seq)]);

    // A non-arming probe observes true -> false (unplug/UUID mismatch) while the older
    // arming probe is still in flight.
    let _ = apply_single_removable_probe(&mut core, &usb.id, mismatch_probe, now, false);
    assert!(
        core.probes.dest_availability_seq(&usb.id) > in_flight_seq,
        "non-arming true -> false probe must advance dest_availability_seq"
    );
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(false)
    );
    assert!(core.probes.dest_uuid_mismatch.contains(&usb.id));
    assert!(
        core.probes
            .dest_availability
            .get(&usb.id)
            .is_some_and(|a| !a.reachable)
    );

    // The older in-flight arming probe finishes with connected = true: seq mismatch must
    // filter it out so reachability, UUID mismatch, and OnConnect arming stay intact.
    let eligible = collect_eligible_local_probes(
        &mut core,
        vec![(usb.clone(), connected_probe)],
        &prev_checked,
    );
    assert!(
        eligible.is_empty(),
        "stale in-flight connected arming probe must be rejected after non-arming disconnect"
    );
    let _ = apply_removable_probe_results(&mut core, eligible, now, true);
    assert!(
        core.probes
            .dest_availability
            .get(&usb.id)
            .is_some_and(|a| !a.reachable),
        "destination must remain unreachable after stale probe is dropped"
    );
    assert!(
        core.probes.dest_uuid_mismatch.contains(&usb.id),
        "UUID mismatch must remain set after stale probe is dropped"
    );
    assert_eq!(
        core.probes.removable_connected.get(&usb.id).copied(),
        Some(false)
    );
    assert!(
        !core.ephemeral.armed_on_connect.contains_key(&backup.id),
        "stale arming probe must not spuriously arm OnConnect on an unplugged/mismatched drive"
    );
}

struct SiblingEjectRig {
    shared: Arc<Mutex<DaemonCore>>,
    dest_a: Destination,
    dest_b: Destination,
    probe: Arc<crate::removable_drives::FakeRemovableDriveProbe>,
    clock: Arc<kestic_core::clock::FakeClock>,
    stop_signal: Arc<AtomicBool>,
}

fn setup_two_sibling_removable_dests(
    dir: &Path,
    attempt_fn: impl Fn(&Destination) -> crate::removable_drives::EjectAttempt + Send + Sync + 'static,
) -> SiblingEjectRig {
    use crate::removable_drives::{EjectTargetInfo, FakeRemovableDriveProbe};
    use crate::service::state::{DaemonRunConfig, isolated_unit_run_config as isolated_run_config};
    use kestic_core::clock::FakeClock;
    use time::macros::datetime;

    let repo_a = dir.join("media/USB/a");
    let repo_b = dir.join("media/USB/b");
    std::fs::create_dir_all(&repo_a).expect("mkdir a");
    std::fs::create_dir_all(&repo_b).expect("mkdir b");
    let clock = Arc::new(FakeClock::new(datetime!(2026-12-28 10:00:00 UTC)));
    let stop_signal = Arc::new(AtomicBool::new(false));
    let probe = Arc::new(
        FakeRemovableDriveProbe::new(true)
            .with_eject_target(EjectTargetInfo {
                fs_uuid: Some("uuid-a".to_string()),
                mount_points: vec![dir.join("media/USB-A")],
                drive_fs_uuids: vec!["uuid-a".to_string(), "uuid-b".to_string()],
                drive_mount_points: vec![dir.join("media/USB-A"), dir.join("media/USB-B")],
            })
            .with_eject_handler(attempt_fn),
    );
    let cfg = DaemonRunConfig {
        clock: Arc::clone(&clock) as Arc<dyn kestic_core::clock::Clock>,
        stop_signal: Some(Arc::clone(&stop_signal)),
        mount_inspector: Some(Arc::new(FakeMountInspector::new(FakeMountState::default()))),
        removable_drive_probe: Some(
            Arc::clone(&probe) as Arc<dyn crate::removable_drives::RemovableDriveProbe>
        ),
        ..isolated_run_config(dir)
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut dest_a = Destination::new("UsbA", DestinationKind::Local { path: repo_a }).expect("a");
    dest_a.is_removable = true;
    dest_a.fs_uuid = Some("uuid-a".to_string());
    let mut dest_b = Destination::new("UsbB", DestinationKind::Local { path: repo_b }).expect("b");
    dest_b.is_removable = true;
    dest_b.fs_uuid = Some("uuid-b".to_string());
    let mut next = core.config.clone();
    next.add_destination(dest_a.clone()).expect("add a");
    next.add_destination(dest_b.clone()).expect("add b");
    core.persist_config(next).expect("persist");
    SiblingEjectRig {
        shared: Arc::new(Mutex::new(core)),
        dest_a,
        dest_b,
        probe,
        clock,
        stop_signal,
    }
}

/// #836 Item 5 & SF-4: eject failure without unmount (`!attempt.unmounted`) routes through
/// `RemovableDriveProbe::eject_destination` and drains `removable_reprobe_pending` for all
/// siblings sharing the drive, triggering a single background availability refresh.
#[test]
fn item5_eject_failure_without_unmount_triggers_pending_removable_reprobe_for_siblings() {
    use crate::notifications::InMemoryNotificationSink;
    use crate::removable_drives::EjectAttempt;
    use kestic_core::model::{Backup, Schedule, Source, TimeOfDay};
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");
    let notif_sink = Arc::new(InMemoryNotificationSink::new());
    let SiblingEjectRig {
        shared,
        dest_a,
        dest_b,
        probe,
        clock,
        stop_signal,
    } = setup_two_sibling_removable_dests(dir.path(), |_| EjectAttempt {
        unmounted: false,
        result: Err(EjectError::Busy("device busy".to_string())),
    });

    // (a) !attempt.unmounted drains pending reprobe for both target and sibling, spawns exactly 1
    // refresh thread, and publishes/ticks the scheduler so an overdue notice fires.
    let before = {
        let mut guard = shared.lock_unpoisoned();
        guard.notification_sink = Arc::clone(&notif_sink) as Arc<dyn NotificationSink>;
        guard.enable_scheduler = true;
        let local_repo = dir.path().join("local-overdue");
        std::fs::create_dir_all(&local_repo).expect("mkdir local overdue");
        let dest_local =
            Destination::new("LocalOverdue", DestinationKind::Local { path: local_repo })
                .expect("local dest");
        let mut backup =
            Backup::new("Docs", Source::folder(&src_dir), dest_local.id.clone()).expect("backup");
        backup.schedule = Schedule::Daily {
            time: TimeOfDay::NOON,
        };
        backup.overdue_threshold = Some(1);
        let mut next = guard.config.clone();
        next.add_destination(dest_local).expect("add local dest");
        next.backups.push(backup);
        guard.persist_config(next).expect("persist backup");
        guard.ensure_baselines();
        guard
            .probes
            .removable_reprobe_pending
            .insert(dest_a.id.clone());
        guard
            .probes
            .removable_reprobe_pending
            .insert(dest_b.id.clone());
        guard.probes.last_availability_check
    };
    clock.advance(Duration::from_hours(48));
    let err = eject_destination(&shared, dest_a.id.as_str()).expect_err("expected DriveBusy");
    assert!(
        matches!(err, KesticServiceErr::DriveBusy(_)),
        "(a) expected DriveBusy"
    );
    assert_eq!(
        probe.eject_calls(),
        1,
        "SF-4: eject_destination must route through RemovableDriveProbe::eject_destination"
    );
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            !guard.probes.removable_reprobe_pending.contains(&dest_a.id),
            "(a) target pending reprobe must be drained on failed eject"
        );
        assert!(
            !guard.probes.removable_reprobe_pending.contains(&dest_b.id),
            "(a) sibling pending reprobe must be drained on failed eject"
        );
        assert_eq!(
            guard.reprobe_spawn_count.load(Ordering::SeqCst),
            1,
            "(a) draining both siblings must spawn exactly 1 refresh thread"
        );
    }
    wait_until_within(
        Duration::from_secs(5),
        "background availability refresh completes after failed eject",
        || shared.lock_unpoisoned().probes.last_availability_check != before,
    );
    wait_until_within(
        Duration::from_secs(5),
        "scheduler tick after failed eject reprobe emits overdue notice",
        || {
            notif_sink
                .snapshot()
                .iter()
                .any(|n| n.event == KesticEvent::BackupOverdue)
        },
    );

    // (b) stopping() == true refuses eject and leaves removable_reprobe_pending intact.
    stop_signal.store(true, Ordering::SeqCst);
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_reprobe_pending
            .insert(dest_b.id.clone());
    }
    let err = eject_destination(&shared, dest_a.id.as_str()).expect_err("expected STOPPING");
    assert!(
        matches!(err, KesticServiceErr::Internal(ref m) if m.contains("stopping")),
        "(b) expected Internal(STOPPING)"
    );
    assert!(
        shared
            .lock_unpoisoned()
            .probes
            .removable_reprobe_pending
            .contains(&dest_b.id),
        "(b) stopping() must preserve removable_reprobe_pending"
    );
}

/// #836 Item 5: partial unmount (`UnmountedOtherVolumesMounted`) drains `removable_reprobe_pending`
/// on non-disconnected same-drive siblings cleanly while still disconnecting only `same_fs_ids`.
#[test]
fn item5_partial_unmount_drains_sibling_reprobe_and_disconnects_only_same_fs() {
    use crate::removable_drives::EjectAttempt;
    use kestic_i18n::codes::EjectOutcome;
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let SiblingEjectRig {
        shared,
        dest_a,
        dest_b,
        probe,
        clock,
        ..
    } = setup_two_sibling_removable_dests(dir.path(), |_| EjectAttempt {
        unmounted: true,
        result: Ok(EjectOutcome::UnmountedOtherVolumesMounted),
    });

    let before = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest_a.id.clone(), true);
        guard
            .probes
            .removable_connected
            .insert(dest_b.id.clone(), true);
        guard
            .probes
            .removable_reprobe_pending
            .insert(dest_b.id.clone());
        guard.probes.last_availability_check
    };
    clock.advance(Duration::from_secs(1));
    let dto = eject_destination(&shared, dest_a.id.as_str()).expect("partial unmount ok");
    assert_eq!(dto.outcome, EjectOutcome::UnmountedOtherVolumesMounted);
    assert_eq!(probe.eject_calls(), 1);
    {
        let guard = shared.lock_unpoisoned();
        assert_eq!(
            guard.probes.removable_connected.get(&dest_a.id).copied(),
            Some(false),
            "target partition must be marked disconnected"
        );
        assert_eq!(
            guard.probes.removable_connected.get(&dest_b.id).copied(),
            Some(true),
            "non-unmounted sibling partition on the same drive must remain connected"
        );
        assert!(
            !guard.probes.dest_availability.contains_key(&dest_b.id),
            "non-unmounted sibling partition must not have disconnect availability recorded"
        );
        assert!(
            !guard.probes.removable_reprobe_pending.contains(&dest_b.id),
            "non-disconnected sibling pending reprobe must be drained after partial unmount"
        );
        assert_eq!(
            guard.reprobe_spawn_count.load(Ordering::SeqCst),
            1,
            "partial unmount must spawn exactly 1 background refresh thread"
        );
    }
    wait_until_within(
        Duration::from_secs(5),
        "single background refresh completes after partial unmount",
        || shared.lock_unpoisoned().probes.last_availability_check != before,
    );
}

/// #836 Item 5 (Pass 3 R1): `disconnect_ejected_destination` must not swallow
/// `removable_reprobe_pending` before `eject_destination` computes `had_pending_reprobe`, so a
/// full unmount with only the disconnected destination pending still publishes and ticks.
#[test]
fn item5_full_unmount_with_pending_target_publishes_and_ticks() {
    use crate::notifications::InMemoryNotificationSink;
    use crate::removable_drives::EjectAttempt;
    use kestic_core::model::{Backup, Schedule, Source, TimeOfDay};
    use kestic_i18n::codes::EjectOutcome;
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let src_dir = dir.path().join("src");
    let local_repo = dir.path().join("local-overdue");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");
    std::fs::create_dir_all(&local_repo).expect("mkdir local repo");
    let notif_sink = Arc::new(InMemoryNotificationSink::new());
    let SiblingEjectRig {
        shared,
        dest_a,
        probe,
        clock,
        ..
    } = setup_two_sibling_removable_dests(dir.path(), |_| EjectAttempt {
        unmounted: true,
        result: Ok(EjectOutcome::Ejected),
    });
    {
        let mut guard = shared.lock_unpoisoned();
        guard.notification_sink = Arc::clone(&notif_sink) as Arc<dyn NotificationSink>;
        guard.enable_scheduler = true;
        let dest_local =
            Destination::new("LocalOverdue", DestinationKind::Local { path: local_repo })
                .expect("local dest");
        let mut backup =
            Backup::new("Docs", Source::folder(&src_dir), dest_local.id.clone()).expect("backup");
        backup.schedule = Schedule::Daily {
            time: TimeOfDay::NOON,
        };
        backup.overdue_threshold = Some(1);
        let mut next = guard.config.clone();
        next.add_destination(dest_local).expect("add local dest");
        next.backups.push(backup);
        guard.persist_config(next).expect("persist backup");
        guard.ensure_baselines();
        guard
            .probes
            .removable_reprobe_pending
            .insert(dest_a.id.clone());
    }
    clock.advance(Duration::from_hours(48));
    let dto = eject_destination(&shared, dest_a.id.as_str()).expect("full unmount ok");
    assert_eq!(dto.outcome, EjectOutcome::Ejected);
    assert_eq!(probe.eject_calls(), 1);
    {
        let guard = shared.lock_unpoisoned();
        assert!(!guard.probes.removable_reprobe_pending.contains(&dest_a.id));
        assert_eq!(guard.reprobe_spawn_count.load(Ordering::SeqCst), 1);
    }
    wait_until_within(
        Duration::from_secs(5),
        "scheduler tick after full unmount emits overdue notice",
        || {
            notif_sink
                .snapshot()
                .iter()
                .any(|n| n.event == KesticEvent::BackupOverdue)
        },
    );
}

/// #836 Item 5: if `stop_signal` flips to `true` while an eject is in flight, `eject_destination`
/// leaves `removable_reprobe_pending` intact (when not unmounted) and spawns no background refresh
/// thread (both when not unmounted and when unmounted).
#[test]
fn item5_stopping_during_in_flight_eject_preserves_pending_reprobe_and_skips_refresh() {
    use crate::removable_drives::{EjectAttempt, EjectTargetInfo, FakeRemovableDriveProbe};
    use crate::service::state::{DaemonRunConfig, isolated_unit_run_config as isolated_run_config};
    use kestic_core::clock::FakeClock;
    use kestic_i18n::codes::EjectOutcome;
    use std::time::Duration;
    use time::macros::datetime;

    let run_case = |unmounted: bool| {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_a = dir.path().join("media/USB/a");
        std::fs::create_dir_all(&repo_a).expect("mkdir a");
        let stop_signal = Arc::new(AtomicBool::new(false));
        let stop_flip = Arc::clone(&stop_signal);
        let clock = Arc::new(FakeClock::new(datetime!(2026-12-28 10:00:00 UTC)));
        let probe = Arc::new(
            FakeRemovableDriveProbe::new(true)
                .with_eject_target(EjectTargetInfo {
                    fs_uuid: Some("uuid-stop".to_string()),
                    mount_points: vec![dir.path().join("media/USB")],
                    drive_fs_uuids: vec!["uuid-stop".to_string()],
                    drive_mount_points: vec![dir.path().join("media/USB")],
                })
                .with_eject_handler(move |_| {
                    stop_flip.store(true, Ordering::SeqCst);
                    if unmounted {
                        EjectAttempt {
                            unmounted: true,
                            result: Ok(EjectOutcome::Ejected),
                        }
                    } else {
                        EjectAttempt {
                            unmounted: false,
                            result: Err(EjectError::Busy("busy".to_string())),
                        }
                    }
                }),
        );
        let cfg = DaemonRunConfig {
            clock: Arc::clone(&clock) as Arc<dyn kestic_core::clock::Clock>,
            stop_signal: Some(Arc::clone(&stop_signal)),
            mount_inspector: Some(Arc::new(FakeMountInspector::new(FakeMountState::default()))),
            removable_drive_probe: Some(
                Arc::clone(&probe) as Arc<dyn crate::removable_drives::RemovableDriveProbe>
            ),
            ..isolated_run_config(dir.path())
        };
        let mut core = DaemonCore::new(&cfg).expect("daemon core");
        let mut dest_a =
            Destination::new("UsbA", DestinationKind::Local { path: repo_a }).expect("a");
        dest_a.is_removable = true;
        dest_a.fs_uuid = Some("uuid-stop".to_string());
        let mut next = core.config.clone();
        next.add_destination(dest_a.clone()).expect("add a");
        core.persist_config(next).expect("persist");
        let before = core.probes.last_availability_check;
        core.probes
            .removable_reprobe_pending
            .insert(dest_a.id.clone());
        let shared = Arc::new(Mutex::new(core));

        clock.advance(Duration::from_secs(1));
        let res = eject_destination(&shared, dest_a.id.as_str());
        assert_eq!(probe.eject_calls(), 1);
        let guard = shared.lock_unpoisoned();
        assert_eq!(
            guard.reprobe_spawn_count.load(Ordering::SeqCst),
            0,
            "stopping() during in-flight eject (unmounted={unmounted}) must not spawn a refresh thread"
        );
        assert_eq!(
            guard.probes.last_availability_check, before,
            "stopping() during in-flight eject (unmounted={unmounted}) must not update availability"
        );
        assert!(
            guard.probes.removable_reprobe_pending.contains(&dest_a.id),
            "stopping() during in-flight eject (unmounted={unmounted}) must preserve removable_reprobe_pending"
        );
        if unmounted {
            assert_eq!(res.expect("eject ok").outcome, EjectOutcome::Ejected);
        } else {
            assert!(matches!(res, Err(KesticServiceErr::DriveBusy(_))));
        }
    };

    run_case(false);
    run_case(true);
}

/// #836 SF-2: `dispatch_uuid_mismatch_notices`, `eject_destination_from_tray`, and
/// `notify_maintenance_failed` all route through `DaemonCore::notification_sink`.
#[test]
fn sf2_uuid_mismatch_and_eject_from_tray_and_maintenance_route_through_notification_sink() {
    use crate::notifications::InMemoryNotificationSink;
    use crate::removable_drives::EjectAttempt;
    use crate::service::maintenance::notify_maintenance_failed;
    use kestic_core::model::Run;
    use kestic_i18n::codes::EjectOutcome;
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let notif_sink = Arc::new(InMemoryNotificationSink::new());
    let SiblingEjectRig {
        shared,
        dest_a,
        clock,
        ..
    } = setup_two_sibling_removable_dests(dir.path(), |_| EjectAttempt {
        unmounted: false,
        result: Err(EjectError::Busy("busy".to_string())),
    });
    shared.lock_unpoisoned().notification_sink =
        Arc::clone(&notif_sink) as Arc<dyn NotificationSink>;

    // (a) dispatch_uuid_mismatch_notices -> BackupFailed.
    dispatch_uuid_mismatch_notices(
        vec![UuidMismatchNotice {
            dest_name: "UsbA".to_string(),
            found_label: "Other".to_string(),
        }],
        NotificationSettings::default(),
        Arc::clone(&notif_sink) as Arc<dyn NotificationSink>,
    );
    wait_until_within(Duration::from_secs(5), "uuid mismatch notice", || {
        notif_sink
            .snapshot()
            .iter()
            .any(|n| n.event == KesticEvent::BackupFailed)
    });

    // (b) eject_destination_from_tray (error) -> ManualRunBlocked.
    notif_sink.take();
    eject_destination_from_tray(&shared, dest_a.id.as_str().to_string());
    wait_until_within(Duration::from_secs(5), "tray eject error notice", || {
        notif_sink
            .snapshot()
            .iter()
            .any(|n| n.event == KesticEvent::ManualRunBlocked)
    });

    // (c) eject_destination_from_tray (partial unmount) -> RemovableBackupFinished.
    notif_sink.take();
    {
        use crate::removable_drives::{EjectTargetInfo, FakeRemovableDriveProbe};
        let partial_probe = Arc::new(
            FakeRemovableDriveProbe::new(true)
                .with_eject_target(EjectTargetInfo {
                    fs_uuid: Some("uuid-a".to_string()),
                    mount_points: vec![dir.path().join("media/USB-A")],
                    drive_fs_uuids: vec!["uuid-a".to_string(), "uuid-b".to_string()],
                    drive_mount_points: vec![
                        dir.path().join("media/USB-A"),
                        dir.path().join("media/USB-B"),
                    ],
                })
                .with_eject_handler(|_| EjectAttempt {
                    unmounted: true,
                    result: Ok(EjectOutcome::UnmountedOtherVolumesMounted),
                }),
        );
        shared.lock_unpoisoned().removable_drive_probe =
            partial_probe as Arc<dyn crate::removable_drives::RemovableDriveProbe>;
    }
    eject_destination_from_tray(&shared, dest_a.id.as_str().to_string());
    wait_until_within(
        Duration::from_secs(5),
        "tray partial unmount notice",
        || {
            notif_sink
                .snapshot()
                .iter()
                .any(|n| n.event == KesticEvent::RemovableBackupFinished)
        },
    );

    // (d) notify_maintenance_failed -> MaintenanceFailed.
    notif_sink.take();
    let run = Run::new_maintenance(clock.as_ref(), dest_a.id.clone()).expect("maint run");
    notify_maintenance_failed(
        notif_sink.as_ref(),
        &NotificationSettings::default(),
        &dest_a.name,
        &run,
    );
    let recorded = notif_sink.snapshot();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].event, KesticEvent::MaintenanceFailed);
}
