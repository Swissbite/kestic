// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! USB safe-removal, open directory handles, calm completion notices, UDisks2 `EjectDestination`,
//! backoff exhaustion, legacy `/media` preflight, and claim-release reprobe drain
//! (`AC-M9-707-1` … `AC-M9-707-4`, `AC-M9-706-1`, `AC-M9-706-4`, `AC-M3-04-4`).

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::{
    FakeJobViewHandle, FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes,
    invoke_notification_action, notifications_for, wait_for_notifications,
};
use common::fixtures::connect_local_repo;
use common::isolation::latest_variant;
use common::run_isolated_test;
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, assert_dbus_error_name, backup_summary,
    dest_summary, has_open_fd_for, wait_for_backoff_attempt, wait_for_run_finished, wait_for_state,
};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, KeepCount, PendingReason,
    RetentionPolicy, Run, RunKind, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::restore::RestoreTarget;
use kestic_daemon::dbus_api::{
    KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient, RestoreOverwrite, RestoreRequest,
    SnapshotQueryRequest,
};
use kestic_i18n::codes::{
    EjectOutcome, OverallStatusKind, PendingReasonCode, ServiceErrorCode, TestRecoveryKitStatus,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const T0: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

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

fn add_usb_destination(rig: &DaemonRig, name: &str, repo_path: &Path) -> (DestinationId, String) {
    fs::create_dir_all(repo_path).expect("mkdir repo");
    let dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo_path.to_path_buf(),
        },
    )
    .expect("valid dest");
    let pw = connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
    (dest.id, pw)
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

fn finished_ok_count(rig: &DaemonRig, backup_id: &BackupId) -> usize {
    rig.daemon
        .client
        .get_state()
        .expect("GetState")
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(backup_id) && r.status() == RunStatus::Ok)
        .count()
}

/// AC-M9-707-1: While a run on a removable destination is active, Plasma `JobView` and System
/// Tray stay active and the daemon holds an open directory handle; it is dropped before releasing
/// the claim and before sending the completion notice (and on cancel).
#[test]
fn ac_m9_707_1_open_handle_and_progress_while_running() {
    run_isolated_test(
        "ac_m9_707_1_open_handle_and_progress_while_running",
        "KESTIC_M9_707_1_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let job_view = FakeJobViewHandle::start("org.kde.JobViewServer");
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707A", T0, |o| {
                o.enable_job_view = true;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("Drive707");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-707-1", "BackupUSB", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "UsbBackup", &src_dir, &dest_id, Schedule::ManualOnly);

            rig.wrapper.hold("backup");
            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");

            let state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "running",
                |s| s.backups.iter().any(|b| b.active_run.is_some()) && has_open_fd_for(&repo_dir),
            );
            assert!(has_open_fd_for(&repo_dir), "(a) open dir handle held");
            assert_eq!(state.overall.kind, OverallStatusKind::Running);
            assert!(job_view.recorder.request_count.load(Ordering::SeqCst) > 0);

            rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
            rig.wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "cancelled",
                |s| {
                    s.backups.iter().all(|b| b.active_run.is_none())
                        && !dest_summary(s, &dest_id).busy
                },
            );
            assert!(!has_open_fd_for(&repo_dir), "(b) handle dropped on cancel");
            rig.clock.wait_ticks(2);
            assert!(fakes.notif.snapshot().is_empty(), "(b) no notice on cancel");

            rig.wrapper.hold("check");
            let maint_run_id = rig
                .daemon
                .client
                .run_destination_maintenance(dest_id.as_str())
                .expect("RunDestinationMaintenance");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "maintenance running",
                |s| dest_summary(s, &dest_id).maintenance_running && has_open_fd_for(&repo_dir),
            );
            assert!(
                has_open_fd_for(&repo_dir),
                "(a) handle held during Maintenance"
            );
            rig.wrapper.release("check");
            let maint_run =
                wait_for_run_finished(&rig.daemon.client, &maint_run_id, Duration::from_secs(20));
            assert_eq!(maint_run.status(), RunStatus::Ok);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "maint idle",
                |s| !dest_summary(s, &dest_id).busy,
            );
            assert!(
                !has_open_fd_for(&repo_dir),
                "(b) handle dropped after Maintenance"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: Removable destination finishing `Ok` sends a calm transient notice; non-removable
/// sends none (F3); `Warning`/`Error`/`Cancelled` send none; multi-backup batches notify once.
#[test]
fn ac_m9_707_2_completion_notice_f3_exception_and_batching() {
    run_isolated_test(
        "ac_m9_707_2_completion_notice_f3_exception_and_batching",
        "KESTIC_M9_707_2_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707B", T0, |_| {});

            let fixed_repo = root.join(&rig.sub).join("fixed-repo");
            let fixed_src = root.join(&rig.sub).join("fixed-src");
            let (fixed_dest, _) = add_usb_destination(&rig, "FixedDest", &fixed_repo);
            let fixed_backup = add_backup_for(
                &rig,
                "FixedBackup",
                &fixed_src,
                &fixed_dest,
                Schedule::ManualOnly,
            );
            rig.daemon
                .client
                .start_backup(fixed_backup.as_str())
                .expect("StartBackup fixed");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "fixed done",
                |s| {
                    s.recent_runs.iter().any(|r| {
                        r.backup_id() == Some(&fixed_backup) && r.status() == RunStatus::Ok
                    }) && !dest_summary(s, &fixed_dest).busy
                },
            );
            rig.clock.wait_ticks(2);
            assert!(fakes.notif.snapshot().is_empty(), "(b) F3 preserved");

            let mount_dir = root.join(&rig.sub).join("media").join("DriveBatch");
            let repo_dir = mount_dir.join("kestic-repo");
            let src1 = root.join(&rig.sub).join("src1");
            let src2 = root.join(&rig.sub).join("src2");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-707-2", "TravelDrive", &mount_dir));

            let (usb_dest, _) = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let b1 = add_backup_for(&rig, "UsbBackup1", &src1, &usb_dest, Schedule::ManualOnly);
            let b2 = add_backup_for(&rig, "UsbBackup2", &src2, &usb_dest, Schedule::ManualOnly);

            rig.daemon.client.start_all_backups().expect("StartAll");
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(30),
            );
            let notices = notifications_for(&fakes.notif, "RemovableBackupFinished");
            assert_eq!(notices.len(), 1, "(d) batch emits exactly one notice");
            let notice = &notices[0];
            assert!(notice.summary.contains("TravelDrive"));
            assert_eq!(notice.urgency, Some(1));
            assert_ne!(notice.resident, Some(true));
            assert!(!has_open_fd_for(&repo_dir));

            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b1) && r.status() == RunStatus::Ok)
            );
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b2) && r.status() == RunStatus::Ok)
            );

            assert_no_safe_notice_on_non_ok_runs(
                &rig, &fakes, &logind, &usb_dest, &b1, &src1, &repo_dir,
            );
            rig.daemon.stop();
        },
    );
}

fn assert_no_safe_notice_on_non_ok_runs(
    rig: &DaemonRig,
    fakes: &StdFakes,
    logind: &FakeLogindHandle,
    dest_id: &DestinationId,
    b1: &BackupId,
    src1: &Path,
    repo_dir: &Path,
) {
    fakes.notif.clear();
    let secret_file = src1.join("unreadable.txt");
    fs::write(&secret_file, b"secret").expect("write unreadable");
    fs::set_permissions(&secret_file, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    let warn_run_id = rig
        .daemon
        .client
        .start_backup(b1.as_str())
        .expect("StartBackup warning");
    let warn_run = wait_for_run_finished(&rig.daemon.client, &warn_run_id, Duration::from_secs(20));
    let _ = fs::set_permissions(&secret_file, fs::Permissions::from_mode(0o644));
    assert_eq!(warn_run.status(), RunStatus::Warning);
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "warn idle",
        |s| !dest_summary(s, dest_id).busy,
    );
    rig.clock.wait_ticks(2);
    assert!(notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty());

    fakes.notif.clear();
    let repo_config = repo_dir.join("config");
    let saved_cfg = fs::read(&repo_config).expect("read repo config");
    fs::remove_file(&repo_config).expect("remove repo config");
    let err_run_id = rig
        .daemon
        .client
        .start_backup(b1.as_str())
        .expect("StartBackup error");
    let err_run = wait_for_run_finished(&rig.daemon.client, &err_run_id, Duration::from_secs(20));
    fs::write(&repo_config, saved_cfg).expect("restore repo config");
    assert_eq!(err_run.status(), RunStatus::Error);
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "err idle",
        |s| !dest_summary(s, dest_id).busy,
    );
    rig.clock.wait_ticks(2);
    assert!(notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty());

    fakes.notif.clear();
    rig.wrapper.hold("backup");
    let int_run_id = rig
        .daemon
        .client
        .start_backup(b1.as_str())
        .expect("StartBackup sleep");
    wait_for_state(&rig.daemon.client, Duration::from_secs(10), "held", |s| {
        s.backups.iter().any(|b| b.active_run.is_some())
    });
    logind.emit_prepare_for_sleep(true);
    rig.wrapper.release("backup");
    let int_run = wait_for_run_finished(&rig.daemon.client, &int_run_id, Duration::from_secs(20));
    assert_eq!(int_run.status(), RunStatus::Interrupted);
    rig.clock.wait_ticks(2);
    assert!(notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty());
}

/// AC-M9-707-3 (a), (d): Completion notification offers «Safely Remove» when mounted in UDisks2;
/// clicking it unmounts + powers off, and `EjectDestination` returns `EjectOutcome::Ejected`.
#[test]
fn ac_m9_707_3_udisks2_eject_dbus_and_notification_action() {
    run_isolated_test(
        "ac_m9_707_3_udisks2_eject_dbus_and_notification_action",
        "KESTIC_M9_707_3A_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707C", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("DriveEject");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-707-3a", "EjectDrive", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "UsbBackup", &src_dir, &dest_id, Schedule::ManualOnly);

            rig.daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(20),
            );
            let notice = notifications_for(&fakes.notif, "RemovableBackupFinished")
                .into_iter()
                .next()
                .expect("notice");
            assert!(notice.actions.windows(2).any(|w| w[0] == "eject"));

            invoke_notification_action(&fakes.notif_conn, &notice, "eject");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "ejected",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            assert_eq!(
                udisks.recorded_calls(),
                vec![
                    "Unmount:sdb1".to_string(),
                    "PowerOff:drive_sdb1".to_string()
                ]
            );
            assert!(!udisks.force_seen());

            udisks.mount_filesystem(usb_fs("sdb1", "uuid-usb-707-3a", "EjectDrive", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "reconnected",
                |s| dest_summary(s, &dest_id).availability.reachable,
            );
            let res = rig
                .daemon
                .client
                .eject_destination(dest_id.as_str())
                .expect("EjectDestination");
            assert_eq!(res.outcome, EjectOutcome::Ejected);
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(!dest_summary(&state, &dest_id).availability.reachable);
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-3 (b), (c): Eject guards for non-removable, busy, LUKS, multi-partition, and
/// `DeviceBusy` -> `DriveBusy` (including notification action failure notice).
#[test]
fn ac_m9_707_3_eject_guards_busy_luks_and_multipartition() {
    run_isolated_test(
        "ac_m9_707_3_eject_guards_busy_luks_and_multipartition",
        "KESTIC_M9_707_3B_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707D", T0, |_| {});

            let fixed_repo = root.join(&rig.sub).join("fixed-repo");
            let (fixed_dest, _) = add_usb_destination(&rig, "FixedDest", &fixed_repo);
            let err = rig
                .daemon
                .client
                .eject_destination(fixed_dest.as_str())
                .expect_err("non-removable refused");
            assert_eq!(err.code(), ServiceErrorCode::InvalidInput);

            let mount1 = root.join(&rig.sub).join("media").join("Part1");
            let mount2 = root.join(&rig.sub).join("media").join("Part2");
            let repo1 = mount1.join("kestic-repo");
            let src1 = root.join(&rig.sub).join("src1");
            let mut fs1 = usb_fs("sdb1", "uuid-part1", "Part1", &mount1);
            fs1.drive_name = "shared_drive".to_string();
            let mut fs2 = usb_fs("sdb2", "uuid-part2", "Part2", &mount2);
            fs2.drive_name = "shared_drive".to_string();
            udisks.add_filesystem(fs1);
            udisks.add_filesystem(fs2);

            let (dest1, _) = add_usb_destination(&rig, "UsbPart1", &repo1);
            let b1 = add_backup_for(&rig, "UsbPart1B", &src1, &dest1, Schedule::ManualOnly);

            rig.wrapper.hold("backup");
            let run_id = rig
                .daemon
                .client
                .start_backup(b1.as_str())
                .expect("StartBackup busy");
            wait_for_state(&rig.daemon.client, Duration::from_secs(10), "busy", |s| {
                dest_summary(s, &dest1).busy
            });
            let busy_run_err = rig
                .daemon
                .client
                .eject_destination(dest1.as_str())
                .expect_err("busy destination refused");
            assert_eq!(busy_run_err.code(), ServiceErrorCode::AlreadyRunning);
            rig.wrapper.release("backup");
            let run = wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            assert_eq!(run.status(), RunStatus::Ok);
            wait_for_state(&rig.daemon.client, Duration::from_secs(10), "idle", |s| {
                !dest_summary(s, &dest1).busy
            });

            let res = rig
                .daemon
                .client
                .eject_destination(dest1.as_str())
                .expect("EjectDestination multi-partition");
            assert_eq!(res.outcome, EjectOutcome::UnmountedOtherVolumesMounted);
            assert_eq!(udisks.recorded_calls(), vec!["Unmount:sdb1".to_string()]);

            let mount3 = root.join(&rig.sub).join("media").join("BusyDrive");
            let repo3 = mount3.join("kestic-repo");
            let src3 = root.join(&rig.sub).join("src3");
            udisks.add_filesystem(usb_fs("sdc1", "uuid-busy", "BusyDrive", &mount3));
            let (dest3, _) = add_usb_destination(&rig, "UsbBusy", &repo3);
            let b3 = add_backup_for(&rig, "UsbBusyB", &src3, &dest3, Schedule::ManualOnly);
            fakes.notif.clear();
            rig.daemon
                .client
                .start_backup(b3.as_str())
                .expect("StartBackup busy drive");
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(20),
            );
            let busy_notice = notifications_for(&fakes.notif, "RemovableBackupFinished")
                .into_iter()
                .next()
                .expect("RemovableBackupFinished notice");
            udisks.set_unmount_error("sdc1", Some("org.freedesktop.UDisks2.Error.DeviceBusy"));
            let busy_err = rig
                .daemon
                .client
                .eject_destination(dest3.as_str())
                .expect_err("DeviceBusy maps to DriveBusy");
            assert_eq!(busy_err.code(), ServiceErrorCode::DriveBusy);
            fakes.notif.clear();
            invoke_notification_action(&fakes.notif_conn, &busy_notice, "eject");
            wait_for_notifications(&fakes.notif, "ManualRunBlocked", 1, Duration::from_secs(10));
            let fail_notice = notifications_for(&fakes.notif, "ManualRunBlocked")
                .into_iter()
                .next()
                .expect("calm eject failure notice");
            assert!(
                fail_notice.summary.contains("BusyDrive")
                    && fail_notice.body.contains("still in use")
            );

            assert_luks_and_sd_eject(&rig, &udisks, root);
            rig.daemon.stop();
        },
    );
}

fn assert_luks_and_sd_eject(rig: &DaemonRig, udisks: &FakeUDisks2Handle, root: &Path) {
    let mount4 = root.join(&rig.sub).join("media").join("LuksDrive");
    let repo4 = mount4.join("kestic-repo");
    let mut backing = usb_fs("sdd1", "uuid-luks-raw", "LuksRaw", &mount4);
    backing.mount_points.clear();
    backing.drive_name = "luks_drive".to_string();
    let mut cleartext = usb_fs("dm_0", "uuid-luks-clear", "LuksClear", &mount4);
    cleartext.drive_name = "luks_drive".to_string();
    udisks.add_filesystem(backing);
    udisks.add_filesystem(cleartext);
    udisks.set_crypto_backing("dm_0", "sdd1");
    let (dest4, _) = add_usb_destination(rig, "UsbLuks", &repo4);
    let luks_res = rig
        .daemon
        .client
        .eject_destination(dest4.as_str())
        .expect("EjectDestination LUKS");
    assert_eq!(luks_res.outcome, EjectOutcome::Ejected);
    let calls = udisks.recorded_calls();
    assert!(calls.ends_with(&[
        "Unmount:dm_0".to_string(),
        "Lock:sdd1".to_string(),
        "PowerOff:luks_drive".to_string(),
    ]));
    assert!(!udisks.force_seen());

    let mount5 = root.join(&rig.sub).join("media").join("SdCard");
    let repo5 = mount5.join("kestic-repo");
    udisks.add_filesystem(usb_fs("mmcblk0p1", "uuid-sd", "SdCard", &mount5));
    udisks.set_drive_capabilities("drive_mmcblk0p1", false, false);
    let (dest5, _) = add_usb_destination(rig, "UsbSd", &repo5);
    let sd_res = rig
        .daemon
        .client
        .eject_destination(dest5.as_str())
        .expect("EjectDestination SD");
    assert_eq!(sd_res.outcome, EjectOutcome::Ejected);
}

/// AC-M9-707-2: two due backups on the same removable destination notify once after both finish.
#[test]
fn ac_m9_707_2_two_due_backups_notify_once_after_both_finish() {
    run_isolated_test(
        "ac_m9_707_2_two_due_backups_notify_once_after_both_finish",
        "KESTIC_M9_707_2_TWO_DUE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707E", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("DriveTwoDue");
            let repo_dir = mount_dir.join("kestic-repo");
            let src1 = root.join(&rig.sub).join("src1");
            let src2 = root.join(&rig.sub).join("src2");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-two-due", "TwoDueUSB", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "UsbTwoDue", &repo_dir);
            let sched = Schedule::Daily {
                time: TimeOfDay::NOON,
            };
            let b1 = add_backup_for(&rig, "DueBk1", &src1, &dest_id, sched.clone());
            let b2 = add_backup_for(&rig, "DueBk2", &src2, &dest_id, sched);

            rig.clock.advance(Duration::from_hours(24));

            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(30),
            );
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b1) && r.status() == RunStatus::Ok)
            );
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b2) && r.status() == RunStatus::Ok)
            );
            rig.clock.wait_ticks(2);
            assert_eq!(
                notifications_for(&fakes.notif, "RemovableBackupFinished").len(),
                1
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: `MetaWork::Write` error after an `Ok` backup suppresses `RemovableBackupFinished`.
#[test]
fn ac_m9_707_2_meta_write_error_suppresses_safe_notice() {
    run_isolated_test(
        "ac_m9_707_2_meta_write_error_suppresses_safe_notice",
        "KESTIC_M9_707_2_META_ERR_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707F", T0, |o| {
                o.enable_meta_snapshots = true;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("DriveMetaErr");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs(
                "sdb1",
                "uuid-usb-meta-err",
                "MetaErrUSB",
                &mount_dir,
            ));

            let (dest_id, _) = add_usb_destination(&rig, "UsbMetaErr", &repo_dir);
            rig.wrapper.fail("backup", 1, "initial meta write failed");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("data.txt"), b"hello meta").expect("write data");
            let mut backup = Backup::new("MetaBk", Source::folder(&src_dir), dest_id.clone())
                .expect("valid backup");
            backup.schedule = Schedule::ManualOnly;
            backup.retention = RetentionPolicy {
                keep_last: Some(KeepCount::Count(5)),
                ..RetentionPolicy::default()
            };
            let backup_id =
                BackupId::parse(rig.daemon.client.add_backup(&backup).expect("AddBackup"))
                    .expect("backup id");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "initial meta error",
                |s| {
                    s.recent_runs.iter().any(|r| {
                        matches!(r.kind(), RunKind::Meta { .. }) && r.status() == RunStatus::Error
                    }) && !dest_summary(s, &dest_id).busy
                },
            );
            let initial_meta_errors = rig
                .daemon
                .client
                .get_state()
                .expect("GetState")
                .recent_runs
                .iter()
                .filter(|r| {
                    matches!(r.kind(), RunKind::Meta { .. }) && r.status() == RunStatus::Error
                })
                .count();

            rig.wrapper.clear_fail("backup");
            rig.wrapper.hold("forget");
            fakes.notif.clear();
            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            rig.wrapper
                .wait_for('S', "forget", 1, Duration::from_secs(15));
            rig.wrapper.fail("backup", 1, "provoked meta write error");
            rig.wrapper.release("forget");

            let run = wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            assert_eq!(run.status(), RunStatus::Ok);

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "follow-up meta write failed",
                |s| {
                    let meta_errs = s
                        .recent_runs
                        .iter()
                        .filter(|r| {
                            matches!(r.kind(), RunKind::Meta { .. })
                                && r.status() == RunStatus::Error
                        })
                        .count();
                    meta_errs > initial_meta_errors && !dest_summary(s, &dest_id).busy
                },
            );
            rig.clock.wait_ticks(2);
            assert!(notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty());
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: `RemovableBackupFinished` is deferred while `TestRecoveryKit` is active.
#[test]
fn ac_m9_707_2_ok_backup_during_kit_test_notifies_after_kit_test() {
    run_isolated_test(
        "ac_m9_707_2_ok_backup_during_kit_test_notifies_after_kit_test",
        "KESTIC_M9_707_2_KIT_DEFER_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707G", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("DriveKitDefer");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs(
                "sdb1",
                "uuid-usb-kit-defer",
                "KitDeferUSB",
                &mount_dir,
            ));

            let (dest_id, _) = add_usb_destination(&rig, "UsbKitDefer", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "KitDeferBk", &src_dir, &dest_id, Schedule::ManualOnly);
            let kit_pw = new_kit_passphrase().expect("kit pw");
            rig.daemon
                .client
                .activate_recovery_kit(dest_id.as_str(), &kit_pw, true, "")
                .expect("ActivateRecoveryKit");

            rig.wrapper.hold("key");
            let bus = rig.daemon.bus_name.clone();
            let dest_id_str = dest_id.as_str().to_string();
            let kit_thread = std::thread::spawn(move || {
                let c = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("connect");
                c.test_recovery_kit(&dest_id_str, "wrong-kit-pass-defer")
                    .expect("TestRecoveryKit")
            });
            rig.wrapper.wait_for('S', "key", 1, Duration::from_secs(15));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "kit test active",
                |s| dest_summary(s, &dest_id).busy,
            );

            fakes.notif.clear();
            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup during kit test");
            let run = wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            assert_eq!(run.status(), RunStatus::Ok);
            rig.clock.wait_ticks(2);
            assert!(notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty());

            rig.wrapper.release("key");
            let kit_res = kit_thread.join().expect("join kit thread");
            assert_eq!(kit_res.status, TestRecoveryKitStatus::WrongPassword);
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(15),
            );
            assert!(!has_open_fd_for(&repo_dir));
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(!dest_summary(&state, &dest_id).busy);
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-3: sibling destination on same partition busy refuses `EjectDestination(A)`.
#[test]
fn ac_m9_707_3_eject_refuses_when_sibling_on_same_partition_is_busy_or_queued() {
    run_isolated_test(
        "ac_m9_707_3_eject_refuses_when_sibling_on_same_partition_is_busy_or_queued",
        "KESTIC_M9_707_3_SIBLING_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707H", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("SharedPart");
            let repo_a = mount_dir.join("repo-a");
            let repo_b = mount_dir.join("repo-b");
            let src_b = root.join(&rig.sub).join("src-b");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-shared-part", "SharedPart", &mount_dir));

            let (dest_a, _) = add_usb_destination(&rig, "UsbA", &repo_a);
            let (dest_b, _) = add_usb_destination(&rig, "UsbB", &repo_b);
            let bk_b = add_backup_for(&rig, "BkOnB", &src_b, &dest_b, Schedule::ManualOnly);

            rig.wrapper.hold("backup");
            let run_id = rig
                .daemon
                .client
                .start_backup(bk_b.as_str())
                .expect("StartBackup on B");
            wait_for_state(&rig.daemon.client, Duration::from_secs(10), "B busy", |s| {
                dest_summary(s, &dest_b).busy
            });
            let err = rig
                .daemon
                .client
                .eject_destination(dest_a.as_str())
                .expect_err("EjectDestination(A) must refuse while sibling B is busy");
            assert_eq!(err.code(), ServiceErrorCode::AlreadyRunning);
            assert!(udisks.recorded_calls().is_empty());

            rig.wrapper.release("backup");
            let run = wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            assert_eq!(run.status(), RunStatus::Ok);
            wait_for_state(&rig.daemon.client, Duration::from_secs(10), "B idle", |s| {
                !dest_summary(s, &dest_b).busy
            });

            let res = rig
                .daemon
                .client
                .eject_destination(dest_a.as_str())
                .expect("EjectDestination(A) after sibling idle");
            assert_eq!(res.outcome, EjectOutcome::Ejected);
            let state = rig.daemon.client.get_state().expect("GetState after eject");
            assert!(!dest_summary(&state, &dest_a).availability.reachable);
            assert!(!dest_summary(&state, &dest_b).availability.reachable);
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: queued second backup failing precheck suppresses `RemovableBackupFinished`.
#[test]
fn ac_m9_707_2_second_due_backup_precheck_failure_suppresses_safe_notice() {
    run_isolated_test(
        "ac_m9_707_2_second_due_backup_precheck_failure_suppresses_safe_notice",
        "KESTIC_M9_707_2_PRECHECK_SUPPRESS_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _logind = FakeLogindHandle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707P", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("PrecheckUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_a = root.join(&rig.sub).join("src-a");
            let src_b = root.join(&rig.sub).join("src-b");
            udisks.add_filesystem(usb_fs(
                "sdb1",
                "uuid-precheck-suppress",
                "PrecheckUsb",
                &mount_dir,
            ));

            let (dest_id, _) = add_usb_destination(&rig, "PrecheckUsb", &repo_dir);
            let bk_a = add_backup_for(&rig, "PreA", &src_a, &dest_id, Schedule::ManualOnly);
            let _bk_b = add_backup_for(&rig, "PreB", &src_b, &dest_id, Schedule::ManualOnly);

            fakes.notif.clear();
            rig.wrapper.hold("backup");
            rig.daemon
                .client
                .start_all_backups()
                .expect("StartAllBackups");
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(15));

            fs::remove_dir_all(&src_b).expect("remove src_b");
            rig.wrapper.release("backup");

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "A finished Ok and destination idle",
                |s| {
                    s.recent_runs
                        .iter()
                        .any(|r| r.backup_id() == Some(&bk_a) && r.status() == RunStatus::Ok)
                        && !dest_summary(s, &dest_id).busy
                },
            );
            wait_for_notifications(&fakes.notif, "ManualRunBlocked", 1, Duration::from_secs(15));
            rig.clock.wait_ticks(2);
            assert!(notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty());
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-1: claimless read-only snapshot queries do not hold an open directory handle.
#[test]
fn ac_m9_707_1_claimless_query_does_not_hold_open_usb_fd_during_safe_notice() {
    run_isolated_test(
        "ac_m9_707_1_claimless_query_does_not_hold_open_usb_fd_during_safe_notice",
        "KESTIC_M9_707_1_QUERY_FD_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707Q", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("QueryUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-query-fd", "QueryUsb", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "QueryUsb", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "QueryBk", &src_dir, &dest_id, Schedule::ManualOnly);

            let first = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("first backup");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &first, Duration::from_secs(20)).status(),
                RunStatus::Ok
            );
            let snap_id = rig
                .daemon
                .client
                .list_backup_snapshots(backup_id.as_str())
                .expect("list snapshots")
                .current_snapshots
                .first()
                .expect("snapshot exists")
                .id
                .clone();

            fakes.notif.clear();
            rig.wrapper.hold("ls");
            let query_id = rig
                .daemon
                .client
                .start_snapshot_query(&SnapshotQueryRequest::ls(dest_id.as_str(), &snap_id, "/"))
                .expect("start ls query");
            rig.wrapper.wait_for('S', "ls", 1, Duration::from_secs(15));

            let second = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("second backup");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &second, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );

            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(15),
            );
            assert!(!has_open_fd_for(&repo_dir));

            rig.wrapper.release("ls");
            let _ = rig.daemon.client.cancel_snapshot_query(&query_id);
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: when `UnlockDestination` fails, it releases its claim and drains pending restore.
#[test]
fn ac_m9_707_2_unlock_error_drains_pending_restore_and_publishes_not_busy() {
    run_isolated_test(
        "ac_m9_707_2_unlock_error_drains_pending_restore_and_publishes_not_busy",
        "KESTIC_M9_707_2_UNLOCK_ERR_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707U", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("UnlockUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-unlock-err", "UnlockUsb", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "UnlockUsb", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "UnlockBk", &src_dir, &dest_id, Schedule::ManualOnly);
            let bk_run = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("seed backup");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &bk_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            let snap_id = rig
                .daemon
                .client
                .list_backup_snapshots(backup_id.as_str())
                .expect("snapshots")
                .current_snapshots
                .first()
                .expect("snapshot")
                .id
                .clone();

            rig.wrapper.hold("list");
            rig.wrapper.hold("restore");
            let signals = KesticSignalCollector::start(
                &rig.daemon.bus_name,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );

            let bus = rig.daemon.bus_name.clone();
            let d_str = dest_id.as_str().to_string();
            let unlock_thread = std::thread::spawn(move || {
                let c = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("connect");
                c.unlock_destination(&d_str)
            });
            rig.wrapper
                .wait_for('S', "list", 1, Duration::from_secs(15));

            let target_dir = root.join(&rig.sub).join("restored-after-unlock");
            let restore_run_id = rig
                .daemon
                .client
                .start_restore(&RestoreRequest {
                    destination_id: dest_id.as_str().to_string(),
                    snapshot_id: snap_id,
                    selection: vec![],
                    target: RestoreTarget::NewFolder {
                        dir: target_dir.to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Never,
                    preview_id: None,
                })
                .expect("queue restore behind UnlockDestination");

            let locks_dir = repo_dir.join("locks");
            fs::set_permissions(&locks_dir, fs::Permissions::from_mode(0o000))
                .expect("chmod 000 locks");
            rig.wrapper.release("list");

            let unlock_err = unlock_thread
                .join()
                .expect("join unlock")
                .expect_err("UnlockDestination must fail when restic list locks fails");
            fs::set_permissions(&locks_dir, fs::Permissions::from_mode(0o700))
                .expect("chmod 700 locks");
            assert_dbus_error_name(&unlock_err, "net.daester.Kestic.Error.InvalidInput");
            rig.wrapper
                .wait_for('S', "restore", 1, Duration::from_secs(15));
            rig.wrapper.release("restore");

            let restore_run =
                wait_for_run_finished(&rig.daemon.client, &restore_run_id, Duration::from_secs(20));
            assert_eq!(restore_run.status(), RunStatus::Ok);
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(!dest_summary(&state, &dest_id).busy);
            assert!(!signals.snapshot().is_empty());
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-3: notification `eject` on multi-partition drive unmounts only the backup partition.
#[test]
fn ac_m9_707_3_notification_eject_multipartition_notifies_without_poweroff() {
    run_isolated_test(
        "ac_m9_707_3_notification_eject_multipartition_notifies_without_poweroff",
        "KESTIC_M15_783_EJECT_MULTI_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M15MultiEject", T0, |_| {});

            let mount1 = root.join(&rig.sub).join("media").join("Part1");
            let mount2 = root.join(&rig.sub).join("media").join("Part2");
            let repo1 = mount1.join("kestic-repo");
            let src1 = root.join(&rig.sub).join("src1");

            let mut fs1 = usb_fs("sdb1", "uuid-m15-part1", "Part1", &mount1);
            fs1.drive_name = "shared_drive_m15".to_string();
            let mut fs2 = usb_fs("sdb2", "uuid-m15-part2", "Part2", &mount2);
            fs2.drive_name = "shared_drive_m15".to_string();
            udisks.add_filesystem(fs1);
            udisks.add_filesystem(fs2);

            let (dest_id, _) = add_usb_destination(&rig, "UsbPart1", &repo1);
            let backup_id = add_backup_for(&rig, "MultiBk", &src1, &dest_id, Schedule::ManualOnly);

            fakes.notif.clear();
            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );

            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(10),
            );
            let finish_notice = notifications_for(&fakes.notif, "RemovableBackupFinished")
                .into_iter()
                .next()
                .expect("RemovableBackupFinished notice");
            assert!(finish_notice.actions.windows(2).any(|w| w[0] == "eject"));

            fakes.notif.clear();
            invoke_notification_action(&fakes.notif_conn, &finish_notice, "eject");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "backup partition unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            assert_eq!(udisks.recorded_calls(), vec!["Unmount:sdb1".to_string()]);

            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(10),
            );
            let multi_notice = notifications_for(&fakes.notif, "RemovableBackupFinished")
                .into_iter()
                .next()
                .expect("UnmountedOtherVolumesMounted calm notice");
            assert!(multi_notice.summary.contains("Part1"));
            assert_eq!(
                multi_notice.body,
                "Other partitions on the drive are still mounted."
            );
            assert!(multi_notice.actions.is_empty());
            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-4 (a): non-mount destination claim release drains `removable_reprobe_pending`.
#[test]
fn ac_m9_706_4_non_mount_claim_release_drains_removable_reprobe_pending() {
    run_isolated_test(
        "ac_m9_706_4_non_mount_claim_release_drains_removable_reprobe_pending",
        "KESTIC_M15_783_UNLOCK_REPROBE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M15UnlockRep", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("UnlockDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-unlock", "UnlockDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let (dest_id, _) = add_usb_destination(&rig, "UnlockUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "UnlockBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            rig.wrapper.hold("list");
            let client_clone = rig.daemon.client.clone();
            let dest_str = dest_id.as_str().to_string();
            let unlock_thread =
                std::thread::spawn(move || client_clone.unlock_destination(&dest_str));
            rig.wrapper
                .wait_for('S', "list", 1, Duration::from_secs(15));

            udisks.unmount_filesystem("sdb1");
            rig.clock.wait_ticks(2);
            let state_during_unlock = rig.daemon.client.get_state().expect("GetState");
            assert!(
                dest_summary(&state_during_unlock, &dest_id)
                    .availability
                    .reachable
            );

            rig.wrapper.release("list");
            let unlocked = unlock_thread
                .join()
                .expect("unlock thread")
                .expect("UnlockDestination");
            assert_eq!(unlocked, 0);

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "reprobe drained after UnlockDestination released claim",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            udisks.mount_filesystem(fs_info);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "OnConnect ran after unlock reprobe + reconnect",
                |s| {
                    s.recent_runs
                        .iter()
                        .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok)
                },
            );
            assert_eq!(finished_ok_count(&rig, &backup_id), 1);
            rig.daemon.stop();
        },
    );
}

fn assert_exit11_backoff_schedule(
    rig: &DaemonRig,
    fakes: &StdFakes,
    signals: &KesticSignalCollector,
    backup_id: &BackupId,
) {
    let mut seen_run_ids = std::collections::BTreeSet::new();
    for (attempt, wait_mins) in [(1u32, 5u64), (2, 15), (3, 60)] {
        wait_for_backoff_attempt(
            &rig.daemon.state_dir,
            backup_id,
            attempt,
            Duration::from_secs(20),
        );
        let match_backoff = |sig: &CapturedKesticSignal| -> Option<String> {
            let CapturedKesticSignal::RunUpdated(json) = sig else {
                return None;
            };
            let run = serde_json::from_str::<Run>(json).ok()?;
            (run.backup_id() == Some(backup_id)
                && run.finished_at().is_some()
                && run.pending_reason() == Some(PendingReason::Backoff)
                && !seen_run_ids.contains(run.id().as_str()))
            .then(|| run.id().as_str().to_owned())
        };
        let captured = signals.wait_until(Duration::from_secs(10), |sigs| {
            sigs.iter().any(|sig| match_backoff(sig).is_some())
        });
        let run_id = captured
            .iter()
            .find_map(match_backoff)
            .expect("finalized backoff RunUpdated");
        seen_run_ids.insert(run_id);
        let st = rig.daemon.client.get_state().expect("GetState");
        assert_eq!(
            backup_summary(&st, backup_id).pending_primary_code,
            Some(PendingReasonCode::Backoff)
        );
        assert!(
            fakes.notif.snapshot().is_empty(),
            "attempt {attempt}: 0 immediate notifications"
        );
        let starts = rig.wrapper.of('S', "backup").len();
        rig.clock.advance(Duration::from_mins(wait_mins - 1));
        rig.clock.wait_ticks(2);
        assert_eq!(
            rig.wrapper.of('S', "backup").len(),
            starts,
            "attempt {attempt}: no retry before +{wait_mins}m"
        );
        if attempt == 3 {
            rig.wrapper.clear_fail("backup");
        }
        rig.clock.advance(Duration::from_secs(62));
    }
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(20),
        "backoff succeeded at +60m",
        |s| {
            s.recent_runs
                .iter()
                .any(|r| r.backup_id() == Some(backup_id) && r.status() == RunStatus::Ok)
        },
    );
}

/// AC-M9-706-4 & AC-M3-04-4: sleep-interrupted `OnConnect` backup hitting Exit 11 backs off
/// 5 -> 15 -> 60 min with zero immediate notifications before succeeding, and `CancelRun` racing
/// with re-armed Exit 11 ends `Cancelled`, disarms `armed_on_connect`, and emits zero notices.
#[test]
fn ac_m9_706_4_on_connect_sleep_recovery_and_cancel_exit11_race() {
    run_isolated_test(
        "ac_m9_706_4_on_connect_sleep_recovery_and_cancel_exit11_race",
        "KESTIC_M15_783_SLEEP_CANCEL_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M15SleepCancel", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("SleepDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-sleep", "SleepDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let (dest_id, _pw) = add_usb_destination(&rig, "SleepUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "SleepBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before sleep");
            rig.wrapper.hold("backup");
            udisks.mount_filesystem(fs_info.clone());
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(20));
            logind.emit_prepare_for_sleep(true);
            rig.wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "interrupted by sleep",
                |s| {
                    let b = backup_summary(s, &backup_id);
                    b.active_run.is_none()
                        && b.last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Interrupted)
                },
            );

            let signals = KesticSignalCollector::start(
                &rig.daemon.bus_name,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            fakes.notif.clear();
            let lock_err =
                "unable to create lock in backend: repository is already locked exclusively";
            rig.wrapper.fail("backup", 11, lock_err);
            logind.emit_prepare_for_sleep(false);
            assert_exit11_backoff_schedule(&rig, &fakes, &signals, &backup_id);

            rig.clock.advance(Duration::from_hours(2));
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before cancel");
            fakes.notif.clear();
            rig.wrapper.hold("backup");
            udisks.mount_filesystem(fs_info);
            let target_starts = rig.wrapper.of('S', "backup").len() + 1;
            rig.wrapper
                .wait_for('S', "backup", target_starts, Duration::from_secs(20));
            let active_state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "active run id",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            let run_id = backup_summary(&active_state, &backup_id)
                .active_run
                .as_ref()
                .expect("active run")
                .id()
                .as_str()
                .to_string();

            // Wait until the wrapper's TERM trap is installed, then force SIGTERM to exit 11 so
            // exit 11 deterministically arrives while CancelRun is recorded.
            assert!(
                kestic_test_support::wait::try_poll_within(Duration::from_secs(10), || {
                    rig.wrapper
                        .hold_armed_marker("backup")
                        .exists()
                        .then_some(())
                })
                .is_some(),
                "held backup wrapper did not install TERM trap"
            );
            let t_before = rig.wrapper.of('T', "backup").len();
            rig.wrapper.fail_on_sigterm("backup", 11, lock_err);
            rig.wrapper.fail("backup", 11, lock_err);
            signals.clear();
            rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
            rig.wrapper
                .wait_for('T', "backup", t_before + 1, Duration::from_secs(10));
            rig.wrapper
                .wait_for('E', "backup", target_starts, Duration::from_secs(10));
            let exits = rig.wrapper.of('E', "backup");
            assert_eq!(exits.len(), target_starts);
            assert_eq!(exits.last().map(|e| e.detail.as_str()), Some("11"));
            signals.wait_until(Duration::from_secs(10), |sigs| {
                sigs.iter().any(|sig| {
                    matches!(sig, CapturedKesticSignal::RunUpdated(json)
                    if serde_json::from_str::<Run>(json).is_ok_and(|run| {
                        run.id().as_str() == run_id && run.status() == RunStatus::Cancelled
                    }))
                })
            });
            rig.wrapper.release("backup");
            let finished =
                wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(15));
            assert_eq!(finished.status(), RunStatus::Cancelled);
            let after_cancel = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&after_cancel, &backup_id).pending_primary_code,
                None
            );

            rig.clock.wait_ticks(4);
            rig.clock.advance(Duration::from_mins(10));
            rig.clock.wait_ticks(4);
            assert_eq!(
                rig.wrapper.of('S', "backup").len(),
                target_starts,
                "armed_on_connect must be disarmed after CancelRun"
            );
            let later = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&later, &backup_id).pending_primary_code,
                None
            );
            assert!(
                fakes.notif.snapshot().is_empty(),
                "CancelRun/Exit11 race must emit 0 immediate notifications"
            );
            rig.daemon.stop();
        },
    );
}
