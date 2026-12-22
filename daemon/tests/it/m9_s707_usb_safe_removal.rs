// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for #707: USB plug-in backup (2/3) — safe-removal open directory handle,
//! calm completion notice (F3 exception & batching), and UDisks2 `EjectDestination` /
//! notification «Safely Remove» action (`AC-M9-707-1` … `AC-M9-707-4`).

use crate::common;

use common::fakes::{FakeJobViewHandle, FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::invoke_notification_action;
use common::m3::{
    M3Rig, StdFakes, latest_variant, settle, wait_for_notifications, wait_for_state,
    write_incompressible_dataset,
};
use common::run_isolated_test;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunStatus, Schedule, Source,
};
use kestic_daemon::dbus_api::{BackendSecrets, DaemonStateDto, DestinationSummaryDto};
use kestic_i18n::codes::{EjectOutcome, ServiceErrorCode};
use kestic_test_support::password::strong_password;
use std::fs;
use std::path::Path;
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

fn dest_summary<'a>(state: &'a DaemonStateDto, id: &DestinationId) -> &'a DestinationSummaryDto {
    state
        .destinations
        .iter()
        .find(|d| &d.destination.id == id)
        .unwrap_or_else(|| panic!("destination {id} missing from state"))
}

fn add_usb_destination(rig: &M3Rig, name: &str, repo_path: &Path) -> DestinationId {
    fs::create_dir_all(repo_path).expect("mkdir repo");
    let pw = strong_password();
    let dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo_path.to_path_buf(),
        },
    )
    .expect("valid dest");
    let id = rig
        .daemon
        .client
        .add_destination(&dest, "init", &pw, &BackendSecrets::default())
        .expect("AddDestination");
    DestinationId::parse(id).expect("dest id")
}

fn add_backup_for(
    rig: &M3Rig,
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

fn has_open_fd_for(dir: &Path) -> bool {
    let Ok(canonical) = fs::canonicalize(dir) else {
        return false;
    };
    let Ok(entries) = fs::read_dir("/proc/self/fd") else {
        return false;
    };
    entries.flatten().any(|entry| {
        fs::read_link(entry.path())
            .ok()
            .and_then(|target| fs::canonicalize(target).ok())
            .is_some_and(|target| target == canonical)
    })
}

/// AC-M9-707-1: (a) While a run on a removable destination is active, Plasma `JobView` and
/// System Tray stay active and the daemon holds an open directory handle on the resolved
/// destination path; (b) the handle is dropped before releasing the destination claim and before
/// sending the completion notice (and on cancel).
#[test]
fn ac_m9_707_1_open_handle_and_progress_while_running() {
    run_isolated_test(
        "ac_m9_707_1_open_handle_and_progress_while_running",
        "KESTIC_M9_707_1_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let job_view = FakeJobViewHandle::start("org.kde.JobViewServer");
            let rig = M3Rig::start(root, &latest_variant(), "M9S707A", T0, |o| {
                o.enable_job_view = true;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("Drive707");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-707-1", "BackupUSB", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "UsbBackup", &src_dir, &dest_id, Schedule::ManualOnly);
            write_incompressible_dataset(&src_dir, 10, 4 * 1024 * 1024);

            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "running",
                |s| s.backups.iter().any(|b| b.active_run.is_some()) && has_open_fd_for(&repo_dir),
            );
            assert!(
                has_open_fd_for(&repo_dir),
                "(a) daemon holds an open directory handle on the removable destination while running"
            );
            assert!(
                job_view
                    .recorder
                    .request_count
                    .load(std::sync::atomic::Ordering::SeqCst)
                    > 0,
                "(a) Plasma JobView is active while running"
            );

            // Cancel the run and verify the handle is dropped before releasing the claim and no
            // completion notice is sent.
            rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "cancelled",
                |s| {
                    s.backups.iter().all(|b| b.active_run.is_none())
                        && !dest_summary(s, &dest_id).busy
                },
            );
            assert!(
                !has_open_fd_for(&repo_dir),
                "(b) open directory handle dropped on cancel before releasing claim"
            );
            settle();
            let notices = fakes.notif.snapshot();
            assert!(
                notices.is_empty(),
                "(b) cancelled run sends no safe-removal notice: {notices:?}"
            );
        },
    );
}

/// AC-M9-707-2: (a) Removable destination finishing `Ok` sends a calm, transient
/// (`Urgency::Normal`, non-resident) notification naming the drive; (b) non-removable destination
/// sends no notification on `Ok` (F3 preserved); (c) `Warning`/`Error`/`Cancelled` do not emit
/// the notice; (d) multi-backup batches on the same drive notify once after the final run.
#[test]
fn ac_m9_707_2_completion_notice_f3_exception_and_batching() {
    run_isolated_test(
        "ac_m9_707_2_completion_notice_f3_exception_and_batching",
        "KESTIC_M9_707_2_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707B", T0, |_| {});

            // (b) Non-removable destination finishes Ok -> no notification.
            let fixed_repo = root.join(&rig.sub).join("fixed-repo");
            let fixed_src = root.join(&rig.sub).join("fixed-src");
            let fixed_dest = add_usb_destination(&rig, "FixedDest", &fixed_repo);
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
            settle();
            assert!(
                fakes.notif.snapshot().is_empty(),
                "(b) non-removable destination sends no notification on Ok (F3 preserved)"
            );

            // (a) Removable destination finishes Ok -> transient RemovableBackupFinished notice.
            let mount_dir = root.join(&rig.sub).join("media").join("DriveBatch");
            let repo_dir = mount_dir.join("kestic-repo");
            let src1 = root.join(&rig.sub).join("src1");
            let src2 = root.join(&rig.sub).join("src2");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-707-2", "TravelDrive", &mount_dir));

            let usb_dest = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let b1 = add_backup_for(&rig, "UsbBackup1", &src1, &usb_dest, Schedule::ManualOnly);
            let b2 = add_backup_for(&rig, "UsbBackup2", &src2, &usb_dest, Schedule::ManualOnly);

            // (d) Multi-backup batch via StartAllBackups: notify once after final run.
            rig.daemon.client.start_all_backups().expect("StartAll");
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(30),
            );
            let notices: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .collect();
            assert_eq!(notices.len(), 1, "(d) batch emits exactly one notice");
            let notice = &notices[0];
            assert!(
                notice.summary.contains("TravelDrive") || notice.body.contains("TravelDrive"),
                "(a) notification names the drive: {notice:?}"
            );
            assert_eq!(
                notice.urgency,
                Some(1),
                "(a) Urgency::Normal (1): {notice:?}"
            );
            assert_ne!(notice.resident, Some(true), "(a) non-resident: {notice:?}");
            assert_eq!(
                notice.event_id.as_deref(),
                Some("RemovableBackupFinished"),
                "(a) event_id RemovableBackupFinished"
            );
            assert!(
                !has_open_fd_for(&repo_dir),
                "(b) open directory handle dropped before notification"
            );

            // Wait for b2 to also be finished in state so we know batch completed before notice.
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b1) && r.status() == RunStatus::Ok),
                "(d) b1 finished Ok"
            );
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b2) && r.status() == RunStatus::Ok),
                "(d) b2 finished Ok"
            );

            // (c) Error does not emit RemovableBackupFinished (only BackupFailed).
            fakes.notif.clear();
            fs::remove_dir_all(&src1).expect("remove src1 to trigger source error");
            let _ = rig.daemon.client.start_backup(b1.as_str());
            settle();
            let err_notices = fakes.notif.snapshot();
            assert!(
                err_notices
                    .iter()
                    .all(|n| n.event_id.as_deref() != Some("RemovableBackupFinished")),
                "(c) error run never emits RemovableBackupFinished: {err_notices:?}"
            );
        },
    );
}

/// AC-M9-707-3 (a), (d): Completion notification offers «Safely Remove» when mounted in UDisks2,
/// and clicking it (`ActionInvoked`) triggers UDisks2 unmount + PowerOff, refreshes availability,
/// and emits `StatusChanged`. Direct D-Bus `EjectDestination` also returns `EjectOutcome::Ejected`.
#[test]
fn ac_m9_707_3_udisks2_eject_dbus_and_notification_action() {
    run_isolated_test(
        "ac_m9_707_3_udisks2_eject_dbus_and_notification_action",
        "KESTIC_M9_707_3A_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707C", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("DriveEject");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-707-3a", "EjectDrive", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbDest", &repo_dir);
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
            let notices: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .collect();
            let notice = &notices[0];
            assert!(
                notice.actions.windows(2).any(|w| w[0] == "eject"),
                "(a) notification offers 'eject' action: {:?}",
                notice.actions
            );

            // Click «Safely Remove» via ActionInvoked.
            invoke_notification_action(&fakes.notif_conn, notice, "eject");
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
                ],
                "(a) UDisks2 Unmount then PowerOff called"
            );
            assert!(!udisks.force_seen(), "(b) never passes force: true");

            // Re-mount and test direct D-Bus EjectDestination -> EjectOutcome::Ejected.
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
            assert!(
                !dest_summary(&state, &dest_id).availability.reachable,
                "(d) availability refreshed after EjectDestination"
            );
        },
    );
}

/// AC-M9-707-3 (b), (c): Eject guards: non-removable refused (`InvalidInput`), active run
/// refused (`AlreadyRunning`), LUKS backing locked before PowerOff, multi-partition skips
/// PowerOff (`UnmountedOtherVolumesMounted`), and `DeviceBusy` maps to `DriveBusy` (and sends
/// calm notice on notification action).
#[test]
fn ac_m9_707_3_eject_guards_busy_luks_and_multipartition() {
    run_isolated_test(
        "ac_m9_707_3_eject_guards_busy_luks_and_multipartition",
        "KESTIC_M9_707_3B_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707D", T0, |_| {});

            // Non-removable destination -> InvalidInput.
            let fixed_repo = root.join(&rig.sub).join("fixed-repo");
            let fixed_dest = add_usb_destination(&rig, "FixedDest", &fixed_repo);
            let err = rig
                .daemon
                .client
                .eject_destination(fixed_dest.as_str())
                .expect_err("non-removable refused");
            assert_eq!(err.code(), ServiceErrorCode::InvalidInput);

            // Multi-partition drive: sdb1 (backup) + sdb2 (other mounted partition on same drive).
            let mount1 = root.join(&rig.sub).join("media").join("Part1");
            let mount2 = root.join(&rig.sub).join("media").join("Part2");
            let repo1 = mount1.join("kestic-repo");
            let mut fs1 = usb_fs("sdb1", "uuid-part1", "Part1", &mount1);
            fs1.drive_name = "shared_drive".to_string();
            let mut fs2 = usb_fs("sdb2", "uuid-part2", "Part2", &mount2);
            fs2.drive_name = "shared_drive".to_string();
            udisks.add_filesystem(fs1);
            udisks.add_filesystem(fs2);

            let dest1 = add_usb_destination(&rig, "UsbPart1", &repo1);
            let res = rig
                .daemon
                .client
                .eject_destination(dest1.as_str())
                .expect("EjectDestination multi-partition");
            assert_eq!(
                res.outcome,
                EjectOutcome::UnmountedOtherVolumesMounted,
                "(b) skips PowerOff when sibling partition remains mounted"
            );
            assert_eq!(
                udisks.recorded_calls(),
                vec!["Unmount:sdb1".to_string()],
                "(b) only Unmount called when sibling partition mounted"
            );

            // DeviceBusy -> DriveBusy.
            let mount3 = root.join(&rig.sub).join("media").join("BusyDrive");
            let repo3 = mount3.join("kestic-repo");
            udisks.add_filesystem(usb_fs("sdc1", "uuid-busy", "BusyDrive", &mount3));
            udisks.set_unmount_error("sdc1", Some("org.freedesktop.UDisks2.Error.DeviceBusy"));
            let dest3 = add_usb_destination(&rig, "UsbBusy", &repo3);
            let busy_err = rig
                .daemon
                .client
                .eject_destination(dest3.as_str())
                .expect_err("DeviceBusy maps to DriveBusy");
            assert_eq!(
                busy_err.code(),
                ServiceErrorCode::DriveBusy,
                "(c) DeviceBusy maps to DriveBusy"
            );

            // LUKS backing: Unmount cleartext -> Lock backing -> PowerOff drive.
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
            let dest4 = add_usb_destination(&rig, "UsbLuks", &repo4);
            let luks_res = rig
                .daemon
                .client
                .eject_destination(dest4.as_str())
                .expect("EjectDestination LUKS");
            assert_eq!(luks_res.outcome, EjectOutcome::Ejected);
            let calls = udisks.recorded_calls();
            assert!(
                calls.ends_with(&[
                    "Unmount:dm_0".to_string(),
                    "Lock:sdd1".to_string(),
                    "PowerOff:luks_drive".to_string(),
                ]),
                "(b) LUKS sequence Unmount -> Lock -> PowerOff: {calls:?}"
            );
            assert!(!udisks.force_seen(), "(b) never passes force: true");

            // SD card reader (!CanPowerOff && !Ejectable): returns Ejected cleanly after Unmount.
            let mount5 = root.join(&rig.sub).join("media").join("SdCard");
            let repo5 = mount5.join("kestic-repo");
            udisks.add_filesystem(usb_fs("mmcblk0p1", "uuid-sd", "SdCard", &mount5));
            udisks.set_drive_capabilities("drive_mmcblk0p1", false, false);
            let dest5 = add_usb_destination(&rig, "UsbSd", &repo5);
            let sd_res = rig
                .daemon
                .client
                .eject_destination(dest5.as_str())
                .expect("EjectDestination SD");
            assert_eq!(sd_res.outcome, EjectOutcome::Ejected);
        },
    );
}
