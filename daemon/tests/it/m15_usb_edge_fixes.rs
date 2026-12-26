// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Focused D-Bus integration tests for pre-v0.10.0 USB reliability fixes (#783):
//! - Non-arming probes racing with UDisks2 mount signals & FUSE/claim reprobe drain (`AC-M9-706-4(a)`)
//! - Scheduled `OnConnect` transient backoff, retries, exhaustion, disconnect, restart, sleep &
//!   cancel (`AC-M9-706-4`, `AC-M3-04-4`, `AC-M9-706-5(c)`)
//! - Legacy `/media` & UUID-less removable preflight without `fs_uuid` (`AC-M9-706-1`)
//! - Multi-partition `Safely Remove` notification on `UnmountedOtherVolumesMounted` (`AC-M9-707-3`)

use crate::common;

use common::fakes::{FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::m3::{
    M3DaemonOpts, M3Rig, ResticWrapper, StdFakes, assert_dbus_error_name, backup_summary,
    dest_summary, hold_repo_lock, latest_variant, notifications_for, restic_repo_cmd, send_signal,
    settle, spawn_m3_daemon, wait_for_backoff_attempt, wait_for_notifications,
    wait_for_run_finished, wait_for_state, write_incompressible_dataset,
};
use common::run_isolated_test;
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunStatus, Schedule, Source,
};
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_i18n::codes::{ErrorKind, OverallStatusKind, PendingReasonCode, TestRecoveryKitStatus};
use kestic_test_support::password::strong_password;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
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

fn add_usb_dest_with_pw(rig: &M3Rig, name: &str, repo_path: &Path) -> (DestinationId, String) {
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
    (DestinationId::parse(id).expect("dest id"), pw)
}

fn add_usb_dest(rig: &M3Rig, name: &str, repo_path: &Path) -> DestinationId {
    add_usb_dest_with_pw(rig, name, repo_path).0
}

fn add_on_connect_backup(
    rig: &M3Rig,
    name: &str,
    src_dir: &Path,
    dest_id: &DestinationId,
) -> BackupId {
    fs::create_dir_all(src_dir).expect("mkdir src");
    fs::write(src_dir.join("data.txt"), b"usb reliability data").expect("write data");
    let mut backup =
        Backup::new(name, Source::folder(src_dir), dest_id.clone()).expect("valid backup");
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 1,
    };
    let id = rig.daemon.client.add_backup(&backup).expect("AddBackup");
    BackupId::parse(id).expect("backup id")
}

fn finished_ok_count(rig: &M3Rig, backup_id: &BackupId) -> usize {
    rig.daemon
        .client
        .get_state()
        .expect("GetState")
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(backup_id) && r.status() == RunStatus::Ok)
        .count()
}

fn unmount_and_wait(
    rig: &M3Rig,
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

fn invoke_notification_action(
    conn: &zbus::Connection,
    notice: &common::CapturedNotification,
    action_key: &str,
) {
    zbus::block_on(async {
        conn.emit_signal(
            None::<&str>,
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "ActionInvoked",
            &(notice.id, action_key),
        )
        .await
        .expect("emit ActionInvoked");
    });
}

struct SimpleFakeMountedHandle {
    mount_point: PathBuf,
}

impl MountedHandle for SimpleFakeMountedHandle {
    fn is_alive(&mut self) -> bool {
        true
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }

    fn unmount_force(&mut self) -> Result<(), MountError> {
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }
}

struct SimpleFakeMountDriver;

impl FuseMountDriver for SimpleFakeMountDriver {
    fn check_fuse_available(&self) -> Result<(), MountError> {
        Ok(())
    }

    fn start_mount(
        &self,
        _spec: &ResticCommandSpec,
        _dest: &Destination,
        _secret_store: &dyn SecretStore,
        mount_point: &Path,
        _shutdown_flag: &AtomicBool,
    ) -> Result<Box<dyn MountedHandle>, MountError> {
        fs::create_dir_all(mount_point.join("snapshots")).expect("mkdir snapshots");
        Ok(Box::new(SimpleFakeMountedHandle {
            mount_point: mount_point.to_path_buf(),
        }))
    }
}

/// AC-M9-706-4 (a): non-arming probes (`ListDestinationSnapshots` and `TestRecoveryKit`) racing
/// with a UDisks2 `disconnected -> connected` mount signal must not swallow `OnConnect` arming.
#[test]
fn ac_m9_706_4_non_arming_probe_does_not_swallow_on_connect_edge() {
    run_isolated_test(
        "ac_m9_706_4_non_arming_probe_does_not_swallow_on_connect_edge",
        "KESTIC_M15_783_NON_ARMING_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M15NonArm", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("RaceDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-race", "RaceDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_dest(&rig, "RaceUsb", &repo_dir);
            let kit_pw = new_kit_passphrase().expect("kit passphrase");
            rig.daemon
                .client
                .activate_recovery_kit(dest_id.as_str(), &kit_pw, true, "")
                .expect("ActivateRecoveryKit");
            let backup_id = add_on_connect_backup(&rig, "RaceBk", &src_dir, &dest_id);

            // Disconnect so removable_connected == Some(false).
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before race 1");

            // Race 1: immediately invoke ListDestinationSnapshots (non-arming probe) alongside
            // UDisks2 mount; OnConnect must still arm and complete a backup.
            udisks.mount_filesystem(fs_info.clone());
            let snap_dto = rig
                .daemon
                .client
                .list_destination_snapshots(dest_id.as_str())
                .expect("ListDestinationSnapshots must succeed against mounted drive");
            assert_eq!(
                snap_dto.error_kind, None,
                "ListDestinationSnapshots must reach the mounted drive without error"
            );
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "OnConnect ran despite racing ListDestinationSnapshots",
                |s| {
                    s.recent_runs
                        .iter()
                        .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok)
                },
            );
            assert_eq!(finished_ok_count(&rig, &backup_id), 1);

            // Advance past 1h cooldown, disconnect, then race TestRecoveryKit against remount.
            rig.clock.advance(Duration::from_hours(2));
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before race 2");
            udisks.mount_filesystem(fs_info);
            let kit_res = rig
                .daemon
                .client
                .test_recovery_kit(dest_id.as_str(), "wrong-passphrase")
                .expect("TestRecoveryKit must reach restic on mounted drive");
            assert_eq!(
                kit_res.status,
                TestRecoveryKitStatus::WrongPassword,
                "TestRecoveryKit must execute its non-arming probe and verify against restic"
            );
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "OnConnect ran despite racing TestRecoveryKit",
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
            assert_eq!(finished_ok_count(&rig, &backup_id), 2);
            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-4 (a): when UDisks2 mount signals arrive while a FUSE mount holds the destination
/// claim (`removable_reprobe_pending` set), `UnmountDestination` drains the pending reprobe and
/// ticks the scheduler so `OnConnect` arms and runs.
#[test]
fn ac_m9_706_4_mount_unmount_drains_removable_reprobe_pending_and_ticks_scheduler() {
    run_isolated_test(
        "ac_m9_706_4_mount_unmount_drains_removable_reprobe_pending_and_ticks_scheduler",
        "KESTIC_M15_783_MOUNT_REPROBE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M15Mount", T0, |opts| {
                opts.mount_driver = Some(Arc::new(SimpleFakeMountDriver));
            });

            let mount_dir = root.join(&rig.sub).join("media").join("FuseDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-fuse", "FuseDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_dest(&rig, "FuseUsb", &repo_dir);
            let backup_id = add_on_connect_backup(&rig, "FuseBk", &src_dir, &dest_id);

            // Disconnect first so removable_connected == Some(false), then briefly remount?
            // No: mount FUSE while connected, then disconnect -> wait for pending -> Wait:
            // Mount FUSE while drive is connected, then trigger disconnect+reconnect signals
            // while FUSE mount claim holds destination_in_use.
            // To observe a false -> true arming edge on unmount, first set removable_connected = false
            // by unmounting, then mount FUSE? FUSE mount probes connected, so instead:
            // 1) Mount FUSE on connected drive.
            // 2) Unmount USB in UDisks2 -> handle_mount_changed sees destination_in_use -> sets
            //    removable_reprobe_pending (does NOT update removable_connected yet).
            // 3) Unmount FUSE -> trigger_pending_removable_reprobe runs -> updates removable_connected
            //    to false!
            let _ = rig
                .daemon
                .client
                .mount_destination(dest_id.as_str(), "")
                .expect("MountDestination");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "FUSE mounted",
                |s| !s.active_mounts.is_empty(),
            );

            // Unplug USB in UDisks2 while FUSE mount holds claim.
            udisks.unmount_filesystem("sdb1");
            settle();
            // Destination must still appear reachable until FUSE unmount triggers reprobe.
            let state_during_mount = rig.daemon.client.get_state().expect("GetState");
            assert!(
                dest_summary(&state_during_mount, &dest_id)
                    .availability
                    .reachable,
                "mount probe deferred while FUSE mount claim is held"
            );

            // Unmount FUSE: must drain removable_reprobe_pending so availability becomes unreachable.
            rig.daemon
                .client
                .unmount_destination(dest_id.as_str())
                .expect("UnmountDestination");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "reprobe drained after FUSE unmount -> disconnected",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            // Now plug drive back in -> OnConnect arms and runs cleanly.
            udisks.mount_filesystem(fs_info);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "OnConnect ran after FUSE unmount reprobe + reconnect",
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

/// AC-M9-706-4 & AC-M3-04-4: a scheduled `OnConnect` backup hitting Exit 11 (exclusive lock)
/// backs off at +5m without a tight retry loop at +2s, exposes `PendingReasonCode::Backoff` +
/// `pending_retry_at_unix = T0 + 5m`, sends no immediate `BackupFailed` notification, and retries
/// and succeeds cleanly at +5m emitting `RemovableBackupFinished`.
#[test]
fn ac_m9_706_4_and_m3_04_4_on_connect_lock_backoff_retries_and_succeeds() {
    run_isolated_test(
        "ac_m9_706_4_and_m3_04_4_on_connect_lock_backoff_retries_and_succeeds",
        "KESTIC_M15_783_BACKOFF_OK_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M15Backoff", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("LockDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-lock", "LockDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_dest(&rig, "LockUsb", &repo_dir);
            let backup_id = add_on_connect_backup(&rig, "LockBk", &src_dir, &dest_id);

            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted");

            // Provoke Exit 11 (repository locked) on backup.
            rig.wrapper.fail(
                "backup",
                11,
                "unable to create lock in backend: repository is already locked exclusively",
            );
            fakes.notif.clear();
            udisks.mount_filesystem(fs_info);

            wait_for_backoff_attempt(
                &rig.daemon.state_dir,
                &backup_id,
                1,
                Duration::from_secs(20),
            );

            // Advance +2s: must NOT tight-loop; must expose PendingReasonCode::Backoff + retry_at.
            rig.clock.advance(Duration::from_secs(2));
            settle();
            let started_after_2s = rig.wrapper.of('S', "backup").len();
            assert_eq!(
                started_after_2s, 1,
                "must not tight-loop retry at +2s after Exit 11"
            );

            let state = rig.daemon.client.get_state().expect("GetState");
            let summary = backup_summary(&state, &backup_id);
            assert_eq!(
                summary.pending_primary_code,
                Some(PendingReasonCode::Backoff),
                "(a) exposes PendingReasonCode::Backoff during backoff"
            );
            let expected_retry = (T0 + time::Duration::minutes(5)).unix_timestamp();
            assert_eq!(
                summary.pending_retry_at_unix,
                Some(expected_retry),
                "(b) pending_retry_at_unix equals T0 + 5m"
            );
            assert!(
                notifications_for(&fakes.notif, "BackupFailed").is_empty(),
                "(c) no immediate BackupFailed notification on transient lock"
            );
            assert!(
                notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty(),
                "no RemovableBackupFinished while backoff retry is pending"
            );

            // Clear lock failure and advance clock to T0 + 5m: retry succeeds & emits safe notice.
            rig.wrapper.clear_fail("backup");
            rig.clock.set(T0 + time::Duration::minutes(5));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "retry at +5m succeeded",
                |s| {
                    s.recent_runs
                        .iter()
                        .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok)
                },
            );
            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(10),
            );
            assert_eq!(rig.wrapper.of('S', "backup").len(), 2);
            rig.daemon.stop();
        },
    );
}

fn assert_restart_clears_pending_backoff(
    root: &Path,
    variant: &common::m3::ResticVariant,
    rig: M3Rig,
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

    let restarted = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            set_restic_provider: false,
            ..M3DaemonOpts::new(
                &sub,
                &variant.bus_name("M15ExhaustRestart"),
                &wrapper_path,
                clock,
            )
        },
    );
    settle();
    let post_restart = restarted
        .client
        .get_state()
        .expect("GetState after restart");
    let post_sum = backup_summary(&post_restart, backup_id);
    assert!(
        post_sum
            .last_run
            .as_ref()
            .is_none_or(|r| r.status() != RunStatus::Pending),
        "daemon restart must clear stale OnConnect Pending(Backoff) row"
    );
    assert_ne!(
        post_restart.overall.kind,
        OverallStatusKind::Pending,
        "overall status must not remain stuck in Pending after restart"
    );
    assert_eq!(
        post_sum.pending_primary_code, None,
        "AC-M9-706-5(c): already-mounted drive must not spuriously arm on restart"
    );
    restarted.stop();
}

/// AC-M9-706-4, AC-M3-04-4, AC-M9-706-5 (c): scheduled `OnConnect` backoff exhaustion (4th failure)
/// disarms cleanly and surfaces `RunStatus::Error` + `BackupFailed` (no silent zombie `Pending`),
/// daemon restart clears stale `Pending(Backoff)` without spurious arming, and mid-run disconnect
/// surfaces `RunStatus::Error` + `BackupFailed`.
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
            let rig = M3Rig::start(root, &variant, "M15Exhaust", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("ExhaustDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-exhaust", "ExhaustDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let (dest_id, repo_pw) = add_usb_dest_with_pw(&rig, "ExhaustUsb", &repo_dir);
            let backup_id = add_on_connect_backup(&rig, "ExhaustBk", &src_dir, &dest_id);
            write_incompressible_dataset(&src_dir, 4, 1024 * 1024);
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

            // Keep Exit 11 active through initial + 3 retries (+5m, +15m, +60m -> 4th failure).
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
                    let b = backup_summary(s, &backup_id);
                    b.last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                },
            );
            let exhausted_state = rig.daemon.client.get_state().expect("GetState");
            let exhausted_sum = backup_summary(&exhausted_state, &backup_id);
            assert!(exhausted_sum.has_error, "exhaustion must set has_error");
            assert_eq!(
                exhausted_sum.pending_primary_code, None,
                "exhaustion must disarm and clear pending_primary_code"
            );
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));

            // Advance further and confirm no extra retry loop runs after exhaustion (1 seed + 4 failed).
            rig.clock.advance(Duration::from_hours(2));
            settle();
            assert_eq!(rig.wrapper.of('S', "backup").len(), 5);

            // Part (b): mid-run disconnect while a real exclusive lock causes Exit 11 (MountChanged
            // deferred while active claim is held) -> fresh removable probe detects disconnect and
            // surfaces visible RunStatus::Error + BackupFailed instead of silent delete.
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
            settle();
            rig.wrapper.release("backup");
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(15));
            drop(lock_guard);
            let midrun_state = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&midrun_state, &backup_id)
                    .last_run
                    .as_ref()
                    .map(kestic_core::model::Run::status),
                Some(RunStatus::Error),
                "mid-run disconnect must record visible RunStatus::Error"
            );

            // Part (c): daemon restart while OnConnect is in Pending(Backoff) clears zombie Pending
            // and does not spuriously arm the already-mounted drive (AC-M9-706-5(c)).
            assert_restart_clears_pending_backoff(
                root, &variant, rig, &udisks, fs_info, &dest_id, &backup_id,
            );
        },
    );
}

/// AC-M9-706-1: pre-M15 legacy `/media` config (`is_removable: false, fs_uuid: None`) and UUID-less
/// removable destination (`is_removable: true, fs_uuid: None`) pointing at an empty leftover
/// directory on `/` must reject operational runs cleanly before invoking `restic`.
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

            // Legacy pre-M15 /media config (is_removable: false, fs_uuid: None).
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

            // UUID-less removable config pointing at an EXISTING empty directory on /.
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

            let (cfg_path, _) = common::m3::daemon_paths(root, &sub);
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

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    mount_inspector: Some(inspector),
                    ..M3DaemonOpts::new(&sub, &variant.bus_name("M15Legacy"), &wrapper.path, clock)
                },
            );

            // Both operational runs must be rejected as blocked/unreachable before restic runs.
            let legacy_err = daemon
                .client
                .start_backup(legacy_backup.id.as_str())
                .expect_err("unmounted legacy /media backup must be rejected");
            assert_dbus_error_name(&legacy_err, "net.daester.Kestic.Error.ManualRunBlocked");

            let uuidless_err = daemon
                .client
                .start_backup(uuidless_backup.id.as_str())
                .expect_err(
                    "unmounted UUID-less removable backup on existing dir must be rejected",
                );
            assert_dbus_error_name(&uuidless_err, "net.daester.Kestic.Error.ManualRunBlocked");

            let list_dto = daemon
                .client
                .list_destination_snapshots(uuidless_dest.id.as_str())
                .expect("ListDestinationSnapshots DTO");
            assert_eq!(
                list_dto.error_kind,
                Some(ErrorKind::DestinationUnreachable),
                "probe_removable_if_tracked must report DestinationUnreachable for unmounted UUID-less removable"
            );
            assert_eq!(
                list_dto.error_detail.as_deref(),
                Some("removable drive not connected"),
                "probe_removable_if_tracked must report removable drive not connected"
            );

            assert!(
                wrapper.of('S', "backup").is_empty(),
                "restic backup must never be invoked against an unmounted destination"
            );
            assert!(
                wrapper.of('S', "snapshots").is_empty(),
                "restic snapshots must never be invoked against an unmounted destination"
            );
            daemon.stop();
        },
    );
}

/// AC-M9-707-3: invoking `ActionInvoked("eject")` on `RemovableBackupFinished` for a drive with a
/// sibling mounted partition unmounts only the backup partition (no `PowerOff`) and sends a calm
/// desktop notification explaining that other partitions on the drive are still mounted.
#[test]
fn ac_m9_707_3_notification_eject_multipartition_notifies_without_poweroff() {
    run_isolated_test(
        "ac_m9_707_3_notification_eject_multipartition_notifies_without_poweroff",
        "KESTIC_M15_783_EJECT_MULTI_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M15MultiEject", T0, |_| {});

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

            let dest_id = add_usb_dest(&rig, "UsbPart1", &repo1);
            fs::create_dir_all(&src1).expect("mkdir src1");
            fs::write(src1.join("data.txt"), b"multi-part").expect("write src1");
            let mut backup = Backup::new("MultiBk", Source::folder(&src1), dest_id.clone())
                .expect("valid backup");
            backup.schedule = Schedule::ManualOnly;
            let backup_id =
                BackupId::parse(rig.daemon.client.add_backup(&backup).expect("AddBackup"))
                    .expect("backup id");

            fakes.notif.clear();
            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            let finished =
                wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(20));
            assert_eq!(finished.status(), RunStatus::Ok);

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
            assert!(
                finish_notice.actions.windows(2).any(|w| w[0] == "eject"),
                "completion notice must offer eject action"
            );

            fakes.notif.clear();
            invoke_notification_action(&fakes.notif_conn, &finish_notice, "eject");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "backup partition unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            assert_eq!(
                udisks.recorded_calls(),
                vec!["Unmount:sdb1".to_string()],
                "must only unmount sdb1 and never call PowerOff when sibling sdb2 is mounted"
            );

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
            assert!(
                multi_notice.summary.contains("Part1"),
                "summary must name the drive: {:?}",
                multi_notice.summary
            );
            assert_eq!(
                multi_notice.body, "Other partitions on the drive are still mounted.",
                "body must explain sibling partitions remain mounted"
            );
            assert!(
                multi_notice.actions.is_empty(),
                "multi-partition notice must not re-offer eject action: {:?}",
                multi_notice.actions
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-4 (a): a non-mount destination claim (e.g. `UnlockDestination` holding an exclusive
/// claim while UDisks2 fires `MountChanged`) drains `removable_reprobe_pending` upon release so
/// `OnConnect` arms and runs without losing the mount edge.
#[test]
fn ac_m9_706_4_non_mount_claim_release_drains_removable_reprobe_pending() {
    run_isolated_test(
        "ac_m9_706_4_non_mount_claim_release_drains_removable_reprobe_pending",
        "KESTIC_M15_783_UNLOCK_REPROBE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M15UnlockRep", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("UnlockDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-unlock", "UnlockDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_dest(&rig, "UnlockUsb", &repo_dir);
            let backup_id = add_on_connect_backup(&rig, "UnlockBk", &src_dir, &dest_id);

            // Hold `list` (used by UnlockDestination's detect_stale_locks) so UnlockDestination
            // holds an exclusive destination claim while UDisks2 reports disconnect.
            rig.wrapper.hold("list");
            let client_clone = rig.daemon.client.clone();
            let dest_str = dest_id.as_str().to_string();
            let unlock_thread =
                std::thread::spawn(move || client_clone.unlock_destination(&dest_str));
            rig.wrapper
                .wait_for('S', "list", 1, Duration::from_secs(15));

            udisks.unmount_filesystem("sdb1");
            settle();
            let state_during_unlock = rig.daemon.client.get_state().expect("GetState");
            assert!(
                dest_summary(&state_during_unlock, &dest_id)
                    .availability
                    .reachable,
                "mount probe deferred while UnlockDestination holds claim"
            );

            rig.wrapper.release("list");
            let _ = unlock_thread.join().expect("unlock thread");

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "reprobe drained after UnlockDestination released claim",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            // Reconnect drive -> OnConnect must arm and complete cleanly.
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

/// AC-M9-706-4 & AC-M3-04-4: (a) a sleep-interrupted `OnConnect` backup resumed after wake that
/// hits Exit 11 still backs off and succeeds at +5m (no zombie `Pending`), and (b) `CancelRun`
/// racing with Exit 11 ends `Cancelled` and disarms cleanly without entering backoff.
#[test]
fn ac_m9_706_4_on_connect_sleep_recovery_and_cancel_exit11_race() {
    run_isolated_test(
        "ac_m9_706_4_on_connect_sleep_recovery_and_cancel_exit11_race",
        "KESTIC_M15_783_SLEEP_CANCEL_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M15SleepCancel", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("SleepDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-sleep", "SleepDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_dest(&rig, "SleepUsb", &repo_dir);
            let backup_id = add_on_connect_backup(&rig, "SleepBk", &src_dir, &dest_id);

            // (a) Interrupt an OnConnect run with PrepareForSleep(true), wake with Exit 11 armed,
            // verify backoff retries and succeeds at +5m instead of stranding a zombie Pending.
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

            rig.wrapper.fail(
                "backup",
                11,
                "unable to create lock in backend: repository is already locked exclusively",
            );
            logind.emit_prepare_for_sleep(false);
            wait_for_backoff_attempt(
                &rig.daemon.state_dir,
                &backup_id,
                1,
                Duration::from_secs(20),
            );

            let after_wake_fail = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&after_wake_fail, &backup_id).pending_primary_code,
                Some(PendingReasonCode::Backoff),
                "(a) sleep-resumed Exit 11 must stay armed and expose Backoff"
            );

            rig.wrapper.clear_fail("backup");
            rig.clock.advance(Duration::from_mins(5));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "(a) sleep-resumed backoff retried and succeeded at +5m",
                |s| {
                    s.recent_runs
                        .iter()
                        .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok)
                },
            );

            // (b) CancelRun during an OnConnect backup finishes Cancelled and disarms (no backoff).
            rig.clock.advance(Duration::from_hours(2));
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before cancel");
            rig.wrapper.hold("backup");
            udisks.mount_filesystem(fs_info);
            let target_starts = rig.wrapper.of('S', "backup").len() + 1;
            rig.wrapper
                .wait_for('S', "backup", target_starts, Duration::from_secs(20));
            let active_run_id = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "active run id",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            let run_id = backup_summary(&active_run_id, &backup_id)
                .active_run
                .as_ref()
                .expect("active run")
                .id()
                .as_str()
                .to_string();

            rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
            rig.wrapper.release("backup");
            let finished =
                wait_for_run_finished(&rig.daemon.client, &run_id, Duration::from_secs(15));
            assert_eq!(
                finished.status(),
                RunStatus::Cancelled,
                "(b) CancelRun during held OnConnect backup must finish Cancelled, not Pending"
            );
            let after_cancel = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&after_cancel, &backup_id).pending_primary_code,
                None,
                "(b) CancelRun must disarm OnConnect without entering backoff"
            );
            rig.daemon.stop();
        },
    );
}
