// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Removable/USB drive discovery, CIFS/network-path checks, and USB plug-in backup identity,
//! calm offline state, unplugged reminders, cooldowns, mountpoint shifts, and preconditions
//! (`AC-M5-05-*`, `AC-M9-706-1`, `AC-M9-706-3` … `AC-M9-706-5`).

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fakes::{
    FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes, wait_for_notifications,
};
use common::fixtures::connect_local_repo;
use common::isolation::{ResticVariant, latest_variant};
use common::restic_spy::{ResticWrapper, hold_repo_lock, restic_repo_cmd, send_signal};
use common::run_isolated_test;
use common::state_wait::{
    assert_dbus_error_name, backup_summary, dest_summary, wait_for_backoff_attempt,
    wait_for_run_finished, wait_for_state,
};
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::config::{AppConfig, parse_config_str, save_config};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunStatus, Schedule, Source,
    TimeOfDay,
};
use kestic_core::mount::{FakeMountInspector, FakeMountState, MountInspector};
use kestic_daemon::dbus_api::{BackendSecrets, RemovableDriveDto};
use kestic_i18n::codes::{
    ConnectionNoteCode, ConnectionTestCode, DestinationUpdateOutcome, ErrorKind, OverallStatusKind,
    PendingReasonCode,
};
use kestic_test_support::password::strong_password;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const T0: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

fn filesystem(
    device: &str,
    label: &str,
    mount_points: &[&str],
    removable: bool,
    connection_bus: &str,
) -> FakeUDisks2Filesystem {
    FakeUDisks2Filesystem {
        device_name: device.to_string(),
        label: label.to_string(),
        uuid: format!("uuid-{device}"),
        mount_points: mount_points.iter().map(|m| (*m).to_string()).collect(),
        drive_name: format!("drive_{device}"),
        size_bytes: 64_000_000_000,
        removable,
        connection_bus: connection_bus.to_string(),
    }
}

fn drive(label: &str, mount_point: &str, device: &str) -> RemovableDriveDto {
    RemovableDriveDto {
        label: label.to_string(),
        mount_point: mount_point.to_string(),
        fs_uuid: format!("uuid-{device}"),
        size_bytes: 64_000_000_000,
    }
}

fn usb_fs(device: &str, uuid: &str, label: &str, mount_point: &Path) -> FakeUDisks2Filesystem {
    FakeUDisks2Filesystem {
        device_name: device.to_string(),
        label: label.to_string(),
        uuid: uuid.to_string(),
        mount_points: vec![mount_point.to_string_lossy().into_owned()],
        drive_name: format!("drive_{device}"),
        size_bytes: 128 * 1024 * 1024 * 1024,
        removable: true,
        connection_bus: "usb".to_string(),
    }
}

fn unmount_and_wait(
    rig: &DaemonRig,
    udisks: &FakeUDisks2Handle,
    device: &str,
    dest_id: &DestinationId,
    label: &str,
) {
    udisks.unmount_filesystem(device);
    wait_for_state(&rig.daemon.client, Duration::from_secs(10), label, |s| {
        !dest_summary(s, dest_id).availability.reachable
    });
}

fn finished_runs_for(rig: &DaemonRig, backup_id: &BackupId) -> usize {
    rig.daemon
        .client
        .get_state()
        .expect("GetState")
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(backup_id))
        .filter(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        .count()
}

fn add_usb_destination(rig: &DaemonRig, name: &str, repo_path: &Path) -> DestinationId {
    fs::create_dir_all(repo_path).expect("mkdir repo");
    let dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo_path.to_path_buf(),
        },
    )
    .expect("valid dest");
    connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
    dest.id
}

fn add_backup_for(
    rig: &DaemonRig,
    name: &str,
    src_dir: &Path,
    dest_id: &DestinationId,
    schedule: Schedule,
) -> BackupId {
    fs::create_dir_all(src_dir).expect("mkdir src");
    fs::write(src_dir.join("data.txt"), b"hello usb").expect("write data");
    let mut backup =
        Backup::new(name, Source::folder(src_dir), dest_id.clone()).expect("valid backup");
    backup.schedule = schedule;
    let id = rig.daemon.client.add_backup(&backup).expect("AddBackup");
    BackupId::parse(id).expect("backup id")
}

/// AC-M5-05-1 (§9.1): `ListRemovableDrives` offers mounted USB drives (stick and USB disk)
/// with name and mount point, and excludes internal/unmounted drives.
#[test]
fn ac_m5_05_1_mounted_removable_drive_is_offered_with_name_and_mount_point() {
    run_isolated_test(
        "ac_m5_05_1_mounted_removable_drive_is_offered_with_name_and_mount_point",
        "KESTIC_M5_05_1_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            for fs in [
                filesystem("sdb1", "USB-Disk", &["/media/user/USB-Disk"], false, "usb"),
                filesystem("sdc1", "Stick", &["/media/user/Stick"], true, "usb"),
                filesystem("nvme0n1p2", "System", &["/"], false, ""),
                filesystem("sda1", "Data", &["/data"], false, ""),
                filesystem("sdd1", "Unplugged", &[], true, "usb"),
            ] {
                udisks.add_filesystem(fs);
            }
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M505D",
                datetime!(2026-12-01 10:00:00 UTC),
                |_| {},
            );

            let drives = rig
                .daemon
                .client
                .list_removable_drives()
                .expect("ListRemovableDrives");
            assert_eq!(
                drives,
                vec![
                    drive("Stick", "/media/user/Stick", "sdc1"),
                    drive("USB-Disk", "/media/user/USB-Disk", "sdb1"),
                ],
                "(a) the mounted USB drives with name and mount point"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M5-05-3 (D-Bus part): `TestDestinationConnection` with a network address as local path
/// answers `not_a_local_path` with the address (without password) as detail.
#[test]
fn m5_05_3_connection_test_reports_network_address() {
    run_isolated_test(
        "m5_05_3_connection_test_reports_network_address",
        "KESTIC_M5_05_3_INNER",
        |root| {
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M505K",
                datetime!(2026-12-01 10:00:00 UTC),
                |_| {},
            );
            let mut dest = Destination::new(
                "NAS",
                DestinationKind::Local {
                    path: root.to_path_buf(),
                },
            )
            .expect("destination");
            dest.kind = DestinationKind::Local {
                path: PathBuf::from("smb://david:secret@nas/backups"),
            };
            let tested = rig
                .daemon
                .client
                .test_destination_connection(&dest, "init", "", &BackendSecrets::default())
                .expect("TestDestinationConnection");
            assert!(!tested.ok, "network address accepted: {tested:?}");
            assert_eq!(
                tested.error_kind,
                Some(ConnectionTestCode::NotALocalPath),
                "code"
            );
            assert_eq!(
                tested.detail, "smb://nas/backups",
                "address without password"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M5-05-2 (§9.1, D-Bus part): a folder on a CIFS mount succeeds with note `cifs_share`,
/// and `AddDestination` still creates the destination.
#[test]
fn ac_m5_05_2_cifs_folder_gets_note_and_can_be_added() {
    run_isolated_test(
        "ac_m5_05_2_cifs_folder_gets_note_and_can_be_added",
        "KESTIC_M5_05_2_INNER",
        |root| {
            let share = root.join("mnt").join("nas");
            let repo = share.join("backups");
            fs::create_dir_all(&repo).expect("mkdir repo");
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: format!(
                    "110 25 0:45 / {} rw,relatime - cifs //nas/backups rw\n",
                    share.display()
                ),
                ..FakeMountState::default()
            }));
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M505C",
                datetime!(2026-12-01 10:00:00 UTC),
                |opts| opts.mount_inspector = Some(Arc::clone(&mounts) as Arc<dyn MountInspector>),
            );
            let client = &rig.daemon.client;
            let dest = Destination::new("NAS share", DestinationKind::Local { path: repo })
                .expect("destination");

            let tested = client
                .test_destination_connection(&dest, "init", "", &BackendSecrets::default())
                .expect("TestDestinationConnection");
            assert!(tested.ok, "connection test failed: {tested:?}");
            assert_eq!(
                tested.notes,
                vec![ConnectionNoteCode::CifsShare],
                "(a) note for the CIFS share"
            );

            let id = client
                .add_destination(
                    &dest,
                    "init",
                    &strong_password(),
                    &BackendSecrets::default(),
                )
                .expect("(b) AddDestination despite the note");
            let state = client.get_state().expect("GetState");
            assert!(
                state
                    .destinations
                    .iter()
                    .any(|d| d.destination.id.as_str() == id),
                "(b) destination saved: {:?}",
                state.destinations
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-1 (a): `AddDestination` on a mounted UDisks2 removable drive persists `is_removable`,
/// `fs_uuid`, `drive_label`, and `mount_relative_path`, and clears them when edited to a
/// non-removable path.
#[test]
fn ac_m9_706_1_persists_removable_metadata_and_clears_on_edit() {
    run_isolated_test(
        "ac_m9_706_1_persists_removable_metadata_and_clears_on_edit",
        "KESTIC_M9_706_1_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706A", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Drive");
            let repo_dir = mount_dir.join("kestic-repo");
            let fixed_dir = root.join(&rig.sub).join("fixed-repo");
            fs::create_dir_all(&fixed_dir).expect("mkdir fixed");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-706", "BackupUSB", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let state = rig.daemon.client.get_state().expect("GetState");
            let summary = dest_summary(&state, &dest_id);
            assert!(
                summary.destination.is_removable,
                "(a) is_removable persisted"
            );
            assert_eq!(
                summary.destination.fs_uuid.as_deref(),
                Some("uuid-usb-706"),
                "(a) fs_uuid persisted"
            );
            assert_eq!(
                summary.destination.drive_label.as_deref(),
                Some("BackupUSB"),
                "(a) drive_label persisted"
            );
            assert_eq!(
                summary.destination.mount_relative_path.as_deref(),
                Some(Path::new("kestic-repo")),
                "(a) mount_relative_path persisted"
            );
            assert_eq!(
                summary.last_connected_at_unix,
                Some(T0.unix_timestamp()),
                "(a) last_connected_at_unix initialized"
            );

            let (cfg_path, _) = daemon_paths(root, &rig.sub);
            let cfg_text = fs::read_to_string(&cfg_path).expect("read config");
            let cfg = parse_config_str(&cfg_text).expect("parse config");
            assert_eq!(cfg.config_version, 4, "(a) config_version stays 4");
            let cfg_dest = &cfg.destinations[0];
            assert!(
                cfg_dest.is_removable,
                "(a) config.toml persists is_removable"
            );
            assert_eq!(cfg_dest.fs_uuid.as_deref(), Some("uuid-usb-706"));
            assert_eq!(cfg_dest.drive_label.as_deref(), Some("BackupUSB"));
            assert_eq!(
                cfg_dest.mount_relative_path.as_deref(),
                Some(Path::new("kestic-repo"))
            );

            fs::remove_dir_all(&fixed_dir).expect("rm empty fixed");
            fs::rename(&repo_dir, &fixed_dir).expect("move repo to fixed path");
            let edited_dest = Destination::with_id(
                dest_id.clone(),
                "FixedDest",
                DestinationKind::Local { path: fixed_dir },
            )
            .expect("valid edited dest");
            let update_res = rig
                .daemon
                .client
                .update_destination(
                    &edited_dest,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &summary.revision,
                )
                .expect("UpdateDestination");
            assert_eq!(
                update_res.outcome,
                DestinationUpdateOutcome::Saved,
                "(a) edit to non-removable path saved"
            );
            let state_after = rig.daemon.client.get_state().expect("GetState after edit");
            let edited = dest_summary(&state_after, &dest_id);
            assert!(!edited.destination.is_removable, "(a) is_removable cleared");
            assert_eq!(edited.destination.fs_uuid, None, "(a) fs_uuid cleared");
            assert_eq!(
                edited.destination.drive_label, None,
                "(a) drive_label cleared"
            );
            assert_eq!(
                edited.destination.mount_relative_path, None,
                "(a) mount_relative_path cleared"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-1 (a): changing a removable destination's local path while UDisks2 is unavailable
/// clears the previous removable metadata instead of reverting when UDisks2 returns.
#[test]
fn ac_m9_706_1_path_change_without_udisks2_clears_metadata() {
    run_isolated_test(
        "ac_m9_706_1_path_change_without_udisks2_clears_metadata",
        "KESTIC_M9_706_1_OFFLINE_EDIT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706H", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Drive");
            let old_repo = mount_dir.join("old");
            let new_repo = mount_dir.join("new");
            udisks.add_filesystem(usb_fs("sdi1", "uuid-edit-offline-1", "Drive", &mount_dir));

            let dest_id = add_usb_destination(&rig, "OfflineEditUsb", &old_repo);
            let before = rig.daemon.client.get_state().expect("GetState before");
            let before_dest = dest_summary(&before, &dest_id);
            assert_eq!(
                before_dest.destination.fs_uuid.as_deref(),
                Some("uuid-edit-offline-1")
            );
            assert_eq!(
                before_dest.destination.mount_relative_path.as_deref(),
                Some(Path::new("old"))
            );

            drop(udisks);
            fs::rename(&old_repo, &new_repo).expect("move repo to new path");
            let edited_dest = Destination::with_id(
                dest_id.clone(),
                "OfflineEditUsb",
                DestinationKind::Local {
                    path: new_repo.clone(),
                },
            )
            .expect("valid edited dest");
            let update_res = rig
                .daemon
                .client
                .update_destination(
                    &edited_dest,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &before_dest.revision,
                )
                .expect("UpdateDestination");
            assert_eq!(
                update_res.outcome,
                DestinationUpdateOutcome::Saved,
                "(a) path edit saved while UDisks2 unavailable"
            );

            let after_edit = rig.daemon.client.get_state().expect("GetState after edit");
            let edited = dest_summary(&after_edit, &dest_id);
            assert!(
                !edited.destination.is_removable,
                "(a) is_removable cleared on path change when UDisks2 unavailable"
            );
            assert_eq!(edited.destination.fs_uuid, None, "(a) fs_uuid cleared");
            assert_eq!(
                edited.destination.mount_relative_path, None,
                "(a) mount_relative_path cleared"
            );

            let udisks2 = FakeUDisks2Handle::start();
            udisks2.add_filesystem(usb_fs("sdi1", "uuid-edit-offline-1", "Drive", &mount_dir));
            udisks2.emit_mount_added("sdi1", "uuid-edit-offline-1", &mount_dir.to_string_lossy());
            rig.clock.wait_ticks(2);
            let after_remount = rig.daemon.client.get_state().expect("GetState remount");
            assert_eq!(
                dest_summary(&after_remount, &dest_id).destination.kind,
                DestinationKind::Local { path: new_repo },
                "(a) path did not revert to /old when UDisks2 returned"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-3 (a), (b), (c): disconnected removable destination stays calm, persists
/// `last_connected_at_unix`, and sends a calm reminder after 14 days at most once per 7 days.
#[test]
fn ac_m9_706_3_calm_offline_drive_and_14d_7d_unplugged_reminder() {
    run_isolated_test(
        "ac_m9_706_3_calm_offline_drive_and_14d_7d_unplugged_reminder",
        "KESTIC_M9_706_3_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706C", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Vault");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdc1", "uuid-calm-1", "Vault", &mount_dir));

            let dest_id = add_usb_destination(&rig, "Vault", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "DailyVault",
                &src_dir,
                &dest_id,
                Schedule::Daily {
                    time: TimeOfDay::NOON,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdc1", &dest_id, "unplugged");

            rig.clock.set(T0 + time::Duration::days(5));
            rig.clock.wait_ticks(2);
            let state_5d = rig.daemon.client.get_state().expect("GetState 5d");
            let d5 = dest_summary(&state_5d, &dest_id);
            let b5 = backup_summary(&state_5d, &backup_id);
            assert!(
                !d5.has_problem,
                "(a) disconnected removable drive stays calm"
            );
            assert!(
                !state_5d.overall.destinations_have_attention,
                "(a) no attention badge for disconnected removable drive"
            );
            assert!(
                !b5.is_overdue,
                "(a) never marked red overdue while unplugged"
            );
            assert_eq!(
                d5.last_connected_at_unix,
                Some(T0.unix_timestamp()),
                "(b) persisted"
            );
            assert_eq!(
                fakes.notif.snapshot().len(),
                0,
                "(a) no overdue/reminder notification at 5d: {:?}",
                fakes.notif.snapshot()
            );

            rig.clock.set(T0 + time::Duration::days(14));
            wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(10));
            let n1 = fakes.notif.snapshot();
            assert!(
                n1[0].summary.contains("Drive not connected"),
                "(c) reminder summary: {}",
                n1[0].summary
            );
            assert_ne!(
                n1[0].resident,
                Some(true),
                "(c) unplugged reminder must be transient, not resident"
            );

            let sub = rig.sub.clone();
            let bus_name = rig.daemon.bus_name.clone();
            let restart_at = rig.clock.now_utc();
            rig.daemon.stop();
            let restarted = DaemonRig::start_on(
                root,
                &latest_variant(),
                &sub,
                &bus_name,
                restart_at,
                |opts| {
                    opts.set_restic_provider = false;
                },
            );

            restarted.clock.set(T0 + time::Duration::days(20));
            restarted.clock.wait_ticks(2);
            assert_eq!(
                fakes.notif.snapshot().len(),
                1,
                "(c) suppressed within 7d across daemon restart"
            );

            restarted.clock.set(T0 + time::Duration::days(21));
            wait_for_notifications(&fakes.notif, "BackupOverdue", 2, Duration::from_secs(10));
            assert_eq!(fakes.notif.snapshot().len(), 2, "(c) repeated after 7d");

            restarted.daemon.stop();
        },
    );
}

fn assert_restart_clears_pending_backoff(
    root: &Path,
    variant: &ResticVariant,
    rig: DaemonRig,
    udisks: &FakeUDisks2Handle,
    fs_info: FakeUDisks2Filesystem,
    dest_id: &DestinationId,
    backup_id: &BackupId,
) {
    let sub = rig.sub.clone();
    let wrapper_path = rig.wrapper.path.clone();
    let clock = Arc::clone(&rig.clock);
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "disconnected",
        |s| !dest_summary(s, dest_id).availability.reachable,
    );
    rig.wrapper.fail(
        "backup",
        11,
        "unable to create lock in backend: repository is already locked exclusively",
    );
    udisks.mount_filesystem(fs_info);
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(20),
        "re-entered Pending(Backoff) before restart",
        |s| {
            let b = backup_summary(s, backup_id);
            b.active_run.is_none() && b.pending_primary_code == Some(PendingReasonCode::Backoff)
        },
    );
    rig.daemon.stop();

    let restarted = spawn_test_daemon(
        root,
        TestDaemonOpts {
            set_restic_provider: false,
            scheduler_tick_counter: Some(clock.tick_counter()),
            ..TestDaemonOpts::new(
                &sub,
                &variant.bus_name("M15ExhaustRestart"),
                &wrapper_path,
                Arc::clone(&clock) as _,
            )
        },
    );
    clock.wait_ticks(2);
    let post_restart = restarted
        .client
        .get_state()
        .expect("GetState after restart");
    let post_sum = backup_summary(&post_restart, backup_id);
    assert!(
        post_sum
            .last_run
            .as_ref()
            .is_none_or(|r| r.status() != RunStatus::Pending)
    );
    assert_ne!(post_restart.overall.kind, OverallStatusKind::Pending);
    assert_eq!(post_sum.pending_primary_code, None);
    restarted.stop();
}

/// AC-M9-706-4, AC-M3-04-4, AC-M9-706-5 (c): scheduled `OnConnect` backoff exhaustion disarms
/// cleanly and surfaces `RunStatus::Error` + `BackupFailed`, restart clears stale
/// `Pending(Backoff)`, and mid-run disconnect surfaces `RunStatus::Error`.
#[test]
fn ac_m9_706_4_and_m3_04_4_on_connect_exhaustion_restart_and_disconnect() {
    run_isolated_test(
        "ac_m9_706_4_and_m3_04_4_on_connect_exhaustion_restart_and_disconnect",
        "KESTIC_M15_783_EXHAUST_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _logind = FakeLogindHandle::start();
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "M15Exhaust", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("ExhaustDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-exhaust", "ExhaustDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            let exhaust_dest = Destination::new(
                "ExhaustUsb",
                DestinationKind::Local {
                    path: repo_dir.clone(),
                },
            )
            .expect("dest");
            let repo_pw = connect_local_repo(&rig.daemon.client, &rig.variant.bin, &exhaust_dest);
            let dest_id = exhaust_dest.id;
            let backup_id = add_backup_for(
                &rig,
                "ExhaustBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );
            let seed_run = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("seed run");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &seed_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            rig.clock.advance(Duration::from_hours(2));
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted");

            rig.wrapper.fail(
                "backup",
                11,
                "unable to create lock in backend: repository is already locked exclusively",
            );
            fakes.notif.clear();
            udisks.mount_filesystem(fs_info.clone());

            wait_for_backoff_attempt(
                &rig.daemon.state_dir,
                &backup_id,
                1,
                Duration::from_secs(20),
            );
            rig.clock.advance(Duration::from_mins(5));
            wait_for_backoff_attempt(
                &rig.daemon.state_dir,
                &backup_id,
                2,
                Duration::from_secs(20),
            );
            rig.clock.advance(Duration::from_mins(15));
            wait_for_backoff_attempt(
                &rig.daemon.state_dir,
                &backup_id,
                3,
                Duration::from_secs(20),
            );
            rig.clock.advance(Duration::from_hours(1));
            wait_for_backoff_attempt(
                &rig.daemon.state_dir,
                &backup_id,
                4,
                Duration::from_secs(20),
            );

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "exhausted run surfaced as visible Error",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                },
            );
            let exhausted_state = rig.daemon.client.get_state().expect("GetState");
            let exhausted_sum = backup_summary(&exhausted_state, &backup_id);
            assert!(exhausted_sum.has_error);
            assert_eq!(exhausted_sum.pending_primary_code, None);
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));

            rig.clock.advance(Duration::from_hours(2));
            rig.clock.wait_ticks(2);
            assert_eq!(rig.wrapper.of('S', "backup").len(), 5);

            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before midrun");
            rig.wrapper.clear_fail("backup");
            rig.wrapper.hold("backup");
            fakes.notif.clear();
            udisks.mount_filesystem(fs_info.clone());
            rig.wrapper
                .wait_for('S', "backup", 6, Duration::from_secs(20));
            let cache_dir = root.join(&rig.sub).join("restic-cache");
            let mut lock_cmd = restic_repo_cmd(&variant.bin, &repo_dir, &repo_pw, &cache_dir);
            lock_cmd.args(["check", "--read-data"]);
            let lock_guard = hold_repo_lock(lock_cmd, &repo_dir);
            send_signal(lock_guard.id(), "STOP");
            udisks.unmount_filesystem("sdb1");
            rig.clock.wait_ticks(2);
            rig.wrapper.release("backup");
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(15));
            drop(lock_guard);
            let midrun_state = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&midrun_state, &backup_id)
                    .last_run
                    .as_ref()
                    .map(kestic_core::model::Run::status),
                Some(RunStatus::Error)
            );

            assert_restart_clears_pending_backoff(
                root, &variant, rig, &udisks, fs_info, &dest_id, &backup_id,
            );
        },
    );
}

/// AC-M9-706-1: legacy `/media` and UUID-less removable preflight reject unmounted drives.
#[test]
fn ac_m9_706_1_legacy_media_and_uuidless_removable_preflight_rejects_unmounted() {
    run_isolated_test(
        "ac_m9_706_1_legacy_media_and_uuidless_removable_preflight_rejects_unmounted",
        "KESTIC_M15_783_LEGACY_PREFLIGHT_INNER",
        |root| {
            let _udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let sub = variant.sub("M15Legacy");
            let wrapper = ResticWrapper::create(&root.join(&sub).join("wrapper"), &variant.bin);
            let clock = Arc::new(FakeClock::new(T0));

            let src_dir = root.join(&sub).join("src");
            let leftover_dir = root.join(&sub).join("leftover-empty-usb");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), b"data").expect("write src");
            fs::create_dir_all(&leftover_dir).expect("mkdir leftover empty dir on /");

            let legacy_dest = Destination::new(
                "LegacyMediaUsb",
                DestinationKind::Local {
                    path: PathBuf::from("/media/alice/LegacyUsb/repo"),
                },
            )
            .expect("legacy dest");
            let legacy_backup =
                Backup::new("LegacyBk", Source::folder(&src_dir), legacy_dest.id.clone())
                    .expect("legacy bk");

            let mut uuidless_dest =
                Destination::new("UuidlessUsb", DestinationKind::Local { path: leftover_dir })
                    .expect("uuidless dest");
            uuidless_dest.is_removable = true;
            uuidless_dest.fs_uuid = None;
            let uuidless_backup = Backup::new(
                "UuidlessBk",
                Source::folder(&src_dir),
                uuidless_dest.id.clone(),
            )
            .expect("uuidless bk");

            let (cfg_path, _) = daemon_paths(root, &sub);
            let cfg = AppConfig {
                destinations: vec![legacy_dest, uuidless_dest.clone()],
                backups: vec![legacy_backup.clone(), uuidless_backup.clone()],
                ..Default::default()
            };
            save_config(&cfg_path, &cfg).expect("save config");

            let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
25 20 0:23 / /run rw,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw,mode=755\n";
            let inspector = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: mountinfo.to_string(),
                ..Default::default()
            }));

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    mount_inspector: Some(inspector),
                    ..TestDaemonOpts::new(
                        &sub,
                        &variant.bus_name("M15Legacy"),
                        &wrapper.path,
                        clock,
                    )
                },
            );

            let legacy_err = daemon
                .client
                .start_backup(legacy_backup.id.as_str())
                .expect_err("unmounted legacy /media backup must be rejected");
            assert_dbus_error_name(&legacy_err, "net.daester.Kestic.Error.ManualRunBlocked");

            let uuidless_err = daemon
                .client
                .start_backup(uuidless_backup.id.as_str())
                .expect_err("unmounted UUID-less removable backup must be rejected");
            assert_dbus_error_name(&uuidless_err, "net.daester.Kestic.Error.ManualRunBlocked");

            let list_dto = daemon
                .client
                .list_destination_snapshots(uuidless_dest.id.as_str())
                .expect("ListDestinationSnapshots DTO");
            assert_eq!(list_dto.error_kind, Some(ErrorKind::DestinationUnreachable));
            assert_eq!(
                list_dto.error_detail.as_deref(),
                Some("removable drive not connected")
            );
            assert!(wrapper.of('S', "backup").is_empty());
            assert!(wrapper.of('S', "snapshots").is_empty());
            daemon.stop();
        },
    );
}

/// AC-M9-706-4 (a), (b): `OnConnect` triggers strictly on `disconnected -> connected` transitions
/// without double-triggering on signal bursts, respects cooldown, follows shifted mountpoints,
/// and refuses UUID mismatches with `has_problem=true`.
#[test]
fn ac_m9_706_4_trigger_cooldown_shift_and_uuid_mismatch() {
    run_isolated_test(
        "ac_m9_706_4_trigger_cooldown_shift_and_uuid_mismatch",
        "KESTIC_M9_706_4_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706D", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Drive");
            let shifted_dir = root.join(&rig.sub).join("media").join("Drive1");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &mount_dir));

            let dest_id = add_usb_destination(&rig, "ShiftUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "OnPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
            );

            rig.clock.wait_ticks(2);
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                0,
                "no trigger while already mounted"
            );
            assert_eq!(rig.wrapper.of('S', "backup").len(), 0);

            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted");

            udisks.mount_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &mount_dir));
            udisks.emit_mount_burst("sdd1", "uuid-shift-1", &mount_dir.to_string_lossy(), 4);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "first run ok",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            rig.clock.wait_ticks(2);
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                1,
                "(a) burst triggers exactly one run"
            );
            assert_eq!(rig.wrapper.of('S', "backup").len(), 1);

            rig.clock.set(T0 + time::Duration::hours(1));
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted 2");
            udisks.mount_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "remounted 2",
                |s| dest_summary(s, &dest_id).availability.reachable,
            );
            rig.clock.wait_ticks(2);
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                1,
                "(b) cooldown suppresses immediate re-run"
            );
            assert_eq!(rig.wrapper.of('S', "backup").len(), 1);

            rig.clock.set(T0 + time::Duration::hours(25));
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted 3");
            fs::rename(&mount_dir, &shifted_dir).expect("shift mountpoint dir");
            udisks.mount_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &shifted_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "shifted run ok",
                |s| {
                    s.recent_runs
                        .iter()
                        .filter(|r| {
                            r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok
                        })
                        .count()
                        >= 2
                },
            );
            let shifted_state = rig.daemon.client.get_state().expect("GetState shifted");
            let shifted_dest = dest_summary(&shifted_state, &dest_id);
            assert_eq!(
                shifted_dest.destination.kind,
                DestinationKind::Local {
                    path: shifted_dir.join("repo"),
                },
                "(a) persisted path followed shifted mountpoint"
            );
            assert!(
                !shifted_dest.uuid_mismatch,
                "AC-M19-876-3: matching drive does not report uuid_mismatch"
            );

            rig.clock.set(T0 + time::Duration::hours(50));
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted 4");
            udisks.mount_filesystem(usb_fs(
                "sde1",
                "uuid-replaced-999",
                "WrongDrive",
                &shifted_dir,
            ));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "uuid mismatch",
                |s| dest_summary(s, &dest_id).has_problem,
            );
            let mismatch_state = rig.daemon.client.get_state().expect("GetState mismatch");
            assert!(
                dest_summary(&mismatch_state, &dest_id).uuid_mismatch,
                "AC-M19-876-3: daemon reports uuid_mismatch in DestinationSummaryDto"
            );
            assert!(
                mismatch_state.overall.destinations_have_attention,
                "(b) mismatch raises destinations_have_attention"
            );
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                2,
                "(b) UUID mismatch does not back up"
            );
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));
            assert!(
                fakes
                    .notif
                    .snapshot()
                    .iter()
                    .any(|n| n.summary.contains("Different drive connected")),
                "(b) mismatch notification sent: {:?}",
                fakes.notif.snapshot()
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-5 (a), (c): unmet precondition keeps armed `OnConnect` `Pending` while connected and
/// clears on unmount; starts when condition clears; restart preserves `last_connected_at_unix`
/// without spuriously arming an already-mounted drive.
#[test]
fn ac_m9_706_5_preconditions_unmount_clears_pending_and_restart() {
    run_isolated_test(
        "ac_m9_706_5_preconditions_unmount_clears_pending_and_restart",
        "KESTIC_M9_706_5_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            fakes.upower.set_on_battery(true, 55.0);
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "M9S706E", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("BattUsb");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdf1", "uuid-batt-1", "BattUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "BattUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "BattPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdf1", &dest_id, "unmounted");
            udisks.mount_filesystem(usb_fs("sdf1", "uuid-batt-1", "BattUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "pending battery",
                |s| {
                    backup_summary(s, &backup_id).pending_primary_code
                        == Some(PendingReasonCode::OnBattery)
                },
            );

            udisks.unmount_filesystem("sdf1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "pending cleared",
                |s| backup_summary(s, &backup_id).pending_primary_code.is_none(),
            );

            udisks.mount_filesystem(usb_fs("sdf1", "uuid-batt-1", "BattUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "pending battery 2",
                |s| {
                    backup_summary(s, &backup_id).pending_primary_code
                        == Some(PendingReasonCode::OnBattery)
                },
            );
            fakes.upower.set_on_battery(false, 100.0);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "runs on AC",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            let saved_last_connected =
                dest_summary(&rig.daemon.client.get_state().expect("GetState"), &dest_id)
                    .last_connected_at_unix;
            assert!(saved_last_connected.is_some());
            let sub = rig.sub.clone();
            let bus_name = rig.daemon.bus_name.clone();
            let clock = rig.clock.clone();
            rig.daemon.stop();

            let restarted =
                DaemonRig::start_on(root, &variant, &sub, &bus_name, clock.now_utc(), |opts| {
                    opts.set_restic_provider = false;
                });
            let r_state = restarted
                .daemon
                .client
                .get_state()
                .expect("GetState restarted");
            assert_eq!(
                dest_summary(&r_state, &dest_id).last_connected_at_unix,
                saved_last_connected,
                "(c) last_connected_at_unix preserved across restart"
            );
            restarted.clock.wait_ticks(2);
            assert_eq!(
                finished_runs_for(&restarted, &backup_id),
                1,
                "(c) restart does not spuriously arm already-mounted drive"
            );

            restarted.daemon.stop();
        },
    );
}
