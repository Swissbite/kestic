// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::mount::{FakeMountInspector, FakeMountState};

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
    use crate::service::DaemonRunConfig;
    use kestic_core::model::Source;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("usb/repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        enable_scheduler: false,
        enable_system_monitors: false,
        ..Default::default()
    };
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

    let dir = tempfile::tempdir().expect("tempdir");
    let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
25 20 0:23 / /run rw,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw,mode=755\n";
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        enable_scheduler: false,
        enable_system_monitors: false,
        mount_inspector: Some(Arc::new(FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo.to_string(),
            ..Default::default()
        }))),
        ..Default::default()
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
    use crate::service::DaemonRunConfig;
    use crate::service::destination::availability::collect_eligible_local_probes;
    use kestic_core::model::Source;
    use std::collections::HashMap;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("usb/repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        enable_scheduler: false,
        enable_system_monitors: false,
        ..Default::default()
    };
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
