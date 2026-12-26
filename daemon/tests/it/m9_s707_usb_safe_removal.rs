// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for #707: USB plug-in backup (2/3) — safe-removal open directory handle,
//! calm completion notice (F3 exception & batching), and UDisks2 `EjectDestination` /
//! notification «Safely Remove» action (`AC-M9-707-1` … `AC-M9-707-4`).

use crate::common;

use common::fakes::{
    FakeJobViewHandle, FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle,
};
use common::m3::{
    M3Rig, StdFakes, latest_variant, settle, wait_for_notifications, wait_for_run_finished,
    wait_for_state,
};
use common::run_isolated_test;
use common::{KesticSignalCollector, invoke_notification_action};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, KeepCount, RetentionPolicy,
    RunKind, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::restore::RestoreTarget;
use kestic_daemon::dbus_api::{
    BackendSecrets, DaemonStateDto, DestinationSummaryDto, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH,
    KesticClient, RestoreOverwrite, RestoreRequest, SnapshotQueryRequest,
};
use kestic_i18n::codes::{
    EjectOutcome, OverallStatusKind, ServiceErrorCode, TestRecoveryKitStatus,
};
use kestic_test_support::password::strong_password;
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

/// AC-M9-707-1: (a) While a run (`Backup`, `Maintenance`) on a removable destination is active,
/// Plasma `JobView` and System Tray (`OverallStatusKind::Running`) stay active and the daemon holds
/// an open directory handle on the resolved destination path; (b) the handle is dropped before
/// releasing the destination claim and before sending the completion notice (and on cancel).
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
            assert!(
                has_open_fd_for(&repo_dir),
                "(a) daemon holds an open directory handle on the removable destination while running"
            );
            assert_eq!(
                state.overall.kind,
                OverallStatusKind::Running,
                "(a) overall/System Tray status is Running while backup is active"
            );
            assert!(
                job_view.recorder.request_count.load(Ordering::SeqCst) > 0,
                "(a) Plasma JobView is active while running"
            );

            // (b) Cancel the held run and verify the handle is dropped before releasing the claim
            // and no completion notice is sent.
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

            // (a) + (b) Maintenance run also holds open directory handle while active and drops on finish.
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
                "(a) daemon holds open directory handle during Maintenance run"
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
                "(b) open directory handle dropped after Maintenance finishes"
            );
            rig.daemon.stop();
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
            let logind = FakeLogindHandle::start();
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
                notice.summary.contains("TravelDrive"),
                "(a) notification summary names the drive: {notice:?}"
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

            // (c) Warning, Interrupted, and Error do not emit RemovableBackupFinished.
            assert_no_safe_notice_on_non_ok_runs(
                &rig, &fakes, &logind, &usb_dest, &b1, &src1, &repo_dir,
            );
            rig.daemon.stop();
        },
    );
}

fn assert_no_safe_notice_on_non_ok_runs(
    rig: &M3Rig,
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
    assert_eq!(warn_run.status(), RunStatus::Warning, "(c) warning run");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "warn idle",
        |s| !dest_summary(s, dest_id).busy,
    );
    settle();
    assert!(
        fakes
            .notif
            .snapshot()
            .iter()
            .all(|n| n.event_id.as_deref() != Some("RemovableBackupFinished")),
        "(c) warning run never emits RemovableBackupFinished"
    );

    // Error run (missing config file inside repo -> RepoMissing exit 10).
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
    assert_eq!(err_run.status(), RunStatus::Error, "(c) error run");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "err idle",
        |s| !dest_summary(s, dest_id).busy,
    );
    settle();
    assert!(
        fakes
            .notif
            .snapshot()
            .iter()
            .all(|n| n.event_id.as_deref() != Some("RemovableBackupFinished")),
        "(c) error run never emits RemovableBackupFinished"
    );

    // Interrupted via PrepareForSleep(true) while held.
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
    assert_eq!(
        int_run.status(),
        RunStatus::Interrupted,
        "(c) interrupted run"
    );
    settle();
    let int_notices = fakes.notif.snapshot();
    assert!(
        int_notices
            .iter()
            .all(|n| n.event_id.as_deref() != Some("RemovableBackupFinished")),
        "(c) interrupted run never emits RemovableBackupFinished: {int_notices:?}"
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
            rig.daemon.stop();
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
            let fakes = StdFakes::start();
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
            let src1 = root.join(&rig.sub).join("src1");
            let mut fs1 = usb_fs("sdb1", "uuid-part1", "Part1", &mount1);
            fs1.drive_name = "shared_drive".to_string();
            let mut fs2 = usb_fs("sdb2", "uuid-part2", "Part2", &mount2);
            fs2.drive_name = "shared_drive".to_string();
            udisks.add_filesystem(fs1);
            udisks.add_filesystem(fs2);

            let dest1 = add_usb_destination(&rig, "UsbPart1", &repo1);
            let b1 = add_backup_for(&rig, "UsbPart1B", &src1, &dest1, Schedule::ManualOnly);

            // Busy destination (active backup) -> AlreadyRunning.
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
            assert_eq!(
                busy_run_err.code(),
                ServiceErrorCode::AlreadyRunning,
                "(b) active backup refuses EjectDestination with AlreadyRunning"
            );
            rig.wrapper.release("backup");
            let _ = wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            wait_for_state(&rig.daemon.client, Duration::from_secs(10), "idle", |s| {
                !dest_summary(s, &dest1).busy
            });

            // Now eject dest1: sibling partition sdb2 still mounted -> UnmountedOtherVolumesMounted.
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

            // DeviceBusy -> DriveBusy, and ActionInvoked on DeviceBusy sends calm failure notice.
            let mount3 = root.join(&rig.sub).join("media").join("BusyDrive");
            let repo3 = mount3.join("kestic-repo");
            let src3 = root.join(&rig.sub).join("src3");
            udisks.add_filesystem(usb_fs("sdc1", "uuid-busy", "BusyDrive", &mount3));
            let dest3 = add_usb_destination(&rig, "UsbBusy", &repo3);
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
            let busy_notice = fakes
                .notif
                .snapshot()
                .into_iter()
                .find(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .expect("RemovableBackupFinished notice");
            udisks.set_unmount_error("sdc1", Some("org.freedesktop.UDisks2.Error.DeviceBusy"));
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
            fakes.notif.clear();
            invoke_notification_action(&fakes.notif_conn, &busy_notice, "eject");
            wait_for_notifications(&fakes.notif, "ManualRunBlocked", 1, Duration::from_secs(10));
            let fail_notice = fakes
                .notif
                .snapshot()
                .into_iter()
                .find(|n| n.event_id.as_deref() == Some("ManualRunBlocked"))
                .expect("calm eject failure notice");
            assert!(
                fail_notice.summary.contains("BusyDrive")
                    && fail_notice.body.contains("still in use"),
                "(c) calm failure notice names drive and busy reason: {fail_notice:?}"
            );

            // LUKS backing + SD card reader.
            assert_luks_and_sd_eject(&rig, &udisks, root);
            rig.daemon.stop();
        },
    );
}

fn assert_luks_and_sd_eject(rig: &M3Rig, udisks: &FakeUDisks2Handle, root: &Path) {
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
    let dest4 = add_usb_destination(rig, "UsbLuks", &repo4);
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

    let mount5 = root.join(&rig.sub).join("media").join("SdCard");
    let repo5 = mount5.join("kestic-repo");
    udisks.add_filesystem(usb_fs("mmcblk0p1", "uuid-sd", "SdCard", &mount5));
    udisks.set_drive_capabilities("drive_mmcblk0p1", false, false);
    let dest5 = add_usb_destination(rig, "UsbSd", &repo5);
    let sd_res = rig
        .daemon
        .client
        .eject_destination(dest5.as_str())
        .expect("EjectDestination SD");
    assert_eq!(sd_res.outcome, EjectOutcome::Ejected);
}

/// AC-M9-707-2 (#771-1.2 test 1): when two scheduled backups on the same removable destination
/// are due, `RemovableBackupFinished` is emitted once and only after both backups finish `Ok`.
#[test]
fn ac_m9_707_2_two_due_backups_notify_once_after_both_finish() {
    run_isolated_test(
        "ac_m9_707_2_two_due_backups_notify_once_after_both_finish",
        "KESTIC_M9_707_2_TWO_DUE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707E", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("DriveTwoDue");
            let repo_dir = mount_dir.join("kestic-repo");
            let src1 = root.join(&rig.sub).join("src1");
            let src2 = root.join(&rig.sub).join("src2");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-two-due", "TwoDueUSB", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbTwoDue", &repo_dir);
            let sched = Schedule::Daily {
                time: TimeOfDay::NOON,
            };
            let b1 = add_backup_for(&rig, "DueBk1", &src1, &dest_id, sched.clone());
            let b2 = add_backup_for(&rig, "DueBk2", &src2, &dest_id, sched);

            // Advance 1 day so both Daily backups become due simultaneously.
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
                    .any(|r| r.backup_id() == Some(&b1) && r.status() == RunStatus::Ok),
                "first due backup must already be Ok when RemovableBackupFinished fires"
            );
            assert!(
                state
                    .recent_runs
                    .iter()
                    .any(|r| r.backup_id() == Some(&b2) && r.status() == RunStatus::Ok),
                "second due backup must already be Ok when RemovableBackupFinished fires"
            );
            settle();
            let notices: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .collect();
            assert_eq!(
                notices.len(),
                1,
                "two due backups on one removable drive must emit RemovableBackupFinished exactly once: {notices:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2 (#771-1.2 test 2): with `enable_meta_snapshots: true`, a provoked `MetaWork::Write`
/// error after an `Ok` backup clears `pending_removable_safe_notice` and sends no notice.
#[test]
fn ac_m9_707_2_meta_write_error_suppresses_safe_notice() {
    run_isolated_test(
        "ac_m9_707_2_meta_write_error_suppresses_safe_notice",
        "KESTIC_M9_707_2_META_ERR_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707F", T0, |o| {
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

            let dest_id = add_usb_destination(&rig, "UsbMetaErr", &repo_dir);
            // Fail the initial metadata write on AddBackup so meta stays unwritten (retry-gated).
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

            // Allow the regular backup to succeed, hold on `forget`, then arm backup failure so
            // the follow-up `MetaWork::Write` fails.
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

            // Wait for the provoked follow-up MetaWork::Write to fail.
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
            settle();
            let safe_notices: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .collect();
            assert!(
                safe_notices.is_empty(),
                "provoked MetaWork::Write error must suppress RemovableBackupFinished: {safe_notices:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2 (#771-1.2 test 3): when a backup finishes `Ok` while `TestRecoveryKit` is active
/// on the same removable destination, `RemovableBackupFinished` is deferred until the kit test
/// finishes and then emitted after the open directory handle is dropped.
#[test]
fn ac_m9_707_2_ok_backup_during_kit_test_notifies_after_kit_test() {
    run_isolated_test(
        "ac_m9_707_2_ok_backup_during_kit_test_notifies_after_kit_test",
        "KESTIC_M9_707_2_KIT_DEFER_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707G", T0, |o| {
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

            let dest_id = add_usb_destination(&rig, "UsbKitDefer", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "KitDeferBk", &src_dir, &dest_id, Schedule::ManualOnly);
            let kit_pw = new_kit_passphrase().expect("kit pw");
            rig.daemon
                .client
                .activate_recovery_kit(dest_id.as_str(), &kit_pw, true, "")
                .expect("ActivateRecoveryKit");

            // Hold TestRecoveryKit at `restic key list`.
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

            // Run a backup to Ok while TestRecoveryKit is still held.
            fakes.notif.clear();
            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup during kit test");
            let run = wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            assert_eq!(run.status(), RunStatus::Ok);
            settle();
            let during_kit: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .collect();
            assert!(
                during_kit.is_empty(),
                "RemovableBackupFinished must defer while TestRecoveryKit is active: {during_kit:?}"
            );

            // Release TestRecoveryKit -> notice fires afterwards with no open dir FD.
            rig.wrapper.release("key");
            let kit_res = kit_thread.join().expect("join kit thread");
            assert_eq!(kit_res.status, TestRecoveryKitStatus::WrongPassword);
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(15),
            );
            assert!(
                !has_open_fd_for(&repo_dir),
                "open directory handle must be dropped before RemovableBackupFinished"
            );
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(
                !dest_summary(&state, &dest_id).busy,
                "destination must not be busy after TestRecoveryKit ends"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-3 (#771-1.3): when two destinations share one UDisks2 partition (`fs_uuid`), an
/// active backup on B refuses `EjectDestination(A)` with `AlreadyRunning` and zero UDisks2
/// `Unmount`/`PowerOff` calls; once B finishes, `EjectDestination(A)` atomically disconnects both.
#[test]
fn ac_m9_707_3_eject_refuses_when_sibling_on_same_partition_is_busy_or_queued() {
    run_isolated_test(
        "ac_m9_707_3_eject_refuses_when_sibling_on_same_partition_is_busy_or_queued",
        "KESTIC_M9_707_3_SIBLING_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707H", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("SharedPart");
            let repo_a = mount_dir.join("repo-a");
            let repo_b = mount_dir.join("repo-b");
            let src_b = root.join(&rig.sub).join("src-b");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-shared-part", "SharedPart", &mount_dir));

            let dest_a = add_usb_destination(&rig, "UsbA", &repo_a);
            let dest_b = add_usb_destination(&rig, "UsbB", &repo_b);
            let bk_b = add_backup_for(&rig, "BkOnB", &src_b, &dest_b, Schedule::ManualOnly);

            // Hold active backup on B -> EjectDestination(A) must refuse with AlreadyRunning.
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
            assert!(
                udisks.recorded_calls().is_empty(),
                "zero UDisks2 Unmount/PowerOff calls while sibling B is busy: {:?}",
                udisks.recorded_calls()
            );

            // Let B finish -> EjectDestination(A) succeeds and atomically disconnects both A and B.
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
            assert!(
                !dest_summary(&state, &dest_a).availability.reachable,
                "A must be disconnected after eject"
            );
            assert!(
                !dest_summary(&state, &dest_b).availability.reachable,
                "sibling B on same partition must also be atomically disconnected after eject"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: when backup A finishes `Ok` on a removable destination while queued backup B on
/// the same destination fails precheck (source missing), `pending_removable_safe_notice` is
/// cleared and zero `RemovableBackupFinished` notifications are sent.
#[test]
fn ac_m9_707_2_second_due_backup_precheck_failure_suppresses_safe_notice() {
    run_isolated_test(
        "ac_m9_707_2_second_due_backup_precheck_failure_suppresses_safe_notice",
        "KESTIC_M9_707_2_PRECHECK_SUPPRESS_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _logind = FakeLogindHandle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707P", T0, |o| {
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

            let dest_id = add_usb_destination(&rig, "PrecheckUsb", &repo_dir);
            let bk_a = add_backup_for(&rig, "PreA", &src_a, &dest_id, Schedule::ManualOnly);
            let _bk_b = add_backup_for(&rig, "PreB", &src_b, &dest_id, Schedule::ManualOnly);

            // Start both via StartAllBackups (A runs held while B is queued behind A), remove B's
            // source folder, then release A so B dispatches into handle_backup_precheck_failure.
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
            settle();
            let notices: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("RemovableBackupFinished"))
                .collect();
            assert!(
                notices.is_empty(),
                "RemovableBackupFinished must be suppressed when queued second backup fails precheck: {notices:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-1: claimless read-only snapshot queries (`StartSnapshotQuery`) do not keep an open
/// directory handle on a removable USB destination while `RemovableBackupFinished` fires.
#[test]
fn ac_m9_707_1_claimless_query_does_not_hold_open_usb_fd_during_safe_notice() {
    run_isolated_test(
        "ac_m9_707_1_claimless_query_does_not_hold_open_usb_fd_during_safe_notice",
        "KESTIC_M9_707_1_QUERY_FD_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707Q", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("QueryUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-query-fd", "QueryUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "QueryUsb", &repo_dir);
            let backup_id =
                add_backup_for(&rig, "QueryBk", &src_dir, &dest_id, Schedule::ManualOnly);

            let first = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("first backup");
            let first_run =
                wait_for_run_finished(&rig.daemon.client, &first, Duration::from_secs(20));
            assert_eq!(first_run.status(), RunStatus::Ok);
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

            // Hold a read-only `ls` snapshot query while a second backup runs and finishes Ok.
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
            let second_run =
                wait_for_run_finished(&rig.daemon.client, &second, Duration::from_secs(20));
            assert_eq!(second_run.status(), RunStatus::Ok);

            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(15),
            );
            assert!(
                !has_open_fd_for(&repo_dir),
                "claimless snapshot query must not keep an open daemon FD on repo_dir during RemovableBackupFinished"
            );

            rig.wrapper.release("ls");
            let _ = rig.daemon.client.cancel_snapshot_query(&query_id);
            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-2: when `UnlockDestination` fails with an error, it still releases its claim,
/// publishes `StatusChanged` (`busy == false`), and starts any pending restore queued behind it.
#[test]
fn ac_m9_707_2_unlock_error_drains_pending_restore_and_publishes_not_busy() {
    run_isolated_test(
        "ac_m9_707_2_unlock_error_drains_pending_restore_and_publishes_not_busy",
        "KESTIC_M9_707_2_UNLOCK_ERR_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S707U", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("UnlockUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-unlock-err", "UnlockUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UnlockUsb", &repo_dir);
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

            // Hold UnlockDestination at `restic list locks` so StartRestore queues behind it,
            // then plant a lock entry and fail `restic cat` so `detect_stale_locks` returns via `?`.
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

            // Queue a restore while UnlockDestination holds the exclusive claim.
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

            // Make `locks/` unreadable before releasing `list` so `restic list locks` fails and
            // `detect_stale_locks` returns Err via `?` -> queued restore must start immediately.
            let locks_dir = repo_dir.join("locks");
            fs::set_permissions(&locks_dir, fs::Permissions::from_mode(0o000))
                .expect("chmod 000 locks");
            rig.wrapper.release("list");

            let unlock_res = unlock_thread.join().expect("join unlock");
            fs::set_permissions(&locks_dir, fs::Permissions::from_mode(0o700))
                .expect("chmod 700 locks");
            assert!(
                unlock_res.is_err(),
                "UnlockDestination must return error when restic list locks fails"
            );
            rig.wrapper
                .wait_for('S', "restore", 1, Duration::from_secs(15));
            rig.wrapper.release("restore");

            let restore_run =
                wait_for_run_finished(&rig.daemon.client, &restore_run_id, Duration::from_secs(20));
            assert_eq!(
                restore_run.status(),
                RunStatus::Ok,
                "queued restore must start and finish Ok after UnlockDestination errors"
            );
            let state = rig.daemon.client.get_state().expect("GetState");
            assert!(
                !dest_summary(&state, &dest_id).busy,
                "destination must not stay busy after UnlockDestination error"
            );
            assert!(
                !signals.snapshot().is_empty(),
                "StatusChanged signal must be emitted"
            );
            rig.daemon.stop();
        },
    );
}
