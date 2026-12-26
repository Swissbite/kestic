// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Cross-feature transition tests for removable destinations (TG-05):
//! - `OnConnect` + Maintenance notice batching
//! - FUSE mount + `EjectDestination` + `ForceUnmount`
//! - `OnConnect` + `PrepareForSleep`
//! - `Adopt` / `ForeignCleanup` after mountpoint shift

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::{
    FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes, notifications_for,
    wait_for_notifications,
};
use common::fixtures::connect_local_repo;
use common::isolation::latest_variant;
use common::run_isolated_test;
use common::state_wait::{backup_summary, dest_summary, wait_for_run_finished, wait_for_state};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, MaintenanceEntrySchedule,
    MaintenanceSchedule, RunKind, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::KesticDbusError;
use kestic_i18n::codes::EjectOutcome;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

#[derive(Default)]
struct BusyThenForceMountState {
    force_unmount_calls: AtomicUsize,
}

struct BusyThenForceHandle {
    state: Arc<BusyThenForceMountState>,
    mount_point: PathBuf,
}

impl MountedHandle for BusyThenForceHandle {
    fn is_alive(&mut self) -> bool {
        true
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        Err(MountError::Busy("Device or resource busy".into()))
    }

    fn unmount_force(&mut self) -> Result<(), MountError> {
        self.state
            .force_unmount_calls
            .fetch_add(1, Ordering::SeqCst);
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }
}

struct BusyThenForceMountDriver {
    state: Arc<BusyThenForceMountState>,
}

impl FuseMountDriver for BusyThenForceMountDriver {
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
        fs::create_dir_all(mount_point.join("snapshots")).expect("create snapshots dir");
        Ok(Box::new(BusyThenForceHandle {
            state: Arc::clone(&self.state),
            mount_point: mount_point.to_path_buf(),
        }))
    }
}

/// TG-05 (1): `OnConnect` backup + queued Maintenance on the same removable destination batch
/// into a single `RemovableBackupFinished` safe-removal notice once both complete.
#[test]
fn tg05_on_connect_plus_maintenance_batches_single_safe_notice() {
    run_isolated_test(
        "tg05_on_connect_plus_maintenance_batches_single_safe_notice",
        "KESTIC_TG05_ON_CONNECT_MAINT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "TG05Batch", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("BatchUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-tg05-batch", "BatchUsb", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "BatchUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "BatchOnConn",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );
            rig.daemon
                .client
                .update_destination_maintenance(
                    dest_id.as_str(),
                    &MaintenanceSchedule {
                        prune: MaintenanceEntrySchedule::ManualOnly,
                        check: MaintenanceEntrySchedule::Daily {
                            time: TimeOfDay::new(12, 1).expect("valid time"),
                        },
                    },
                )
                .expect("configure daily check");
            rig.clock.wait_ticks(2);

            // Unmount so OnConnect arms, then replug and advance clock so Maintenance becomes due
            // while OnConnect is running.
            udisks.unmount_filesystem("sdb1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );
            fakes.notif.clear();

            rig.wrapper.hold("backup");
            rig.wrapper.hold("check");
            udisks.mount_filesystem(usb_fs("sdb1", "uuid-tg05-batch", "BatchUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "OnConnect running",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            rig.clock.set(T0 + time::Duration::hours(25));
            rig.clock.wait_ticks(2);
            assert!(
                notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty(),
                "must not emit RemovableBackupFinished before Maintenance finishes"
            );

            rig.wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "OnConnect finished and Maintenance running",
                |s| {
                    dest_summary(s, &dest_id).maintenance_running
                        && s.recent_runs.iter().any(|r| {
                            r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok
                        })
                },
            );
            wait_until_within(Duration::from_secs(15), "check hold armed", || {
                rig.wrapper.hold_armed_marker("check").exists()
            });
            rig.clock.wait_ticks(2);
            assert!(
                notifications_for(&fakes.notif, "RemovableBackupFinished").is_empty(),
                "must not emit RemovableBackupFinished after backup finishes while Maintenance is still running"
            );

            rig.wrapper.release("check");
            rig.clock.wait_ticks(2);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "OnConnect + Maintenance both finished",
                |s| {
                    !dest_summary(s, &dest_id).busy
                        && s.recent_runs.iter().any(|r| {
                            r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok
                        })
                        && s.recent_runs.iter().any(|r| {
                            matches!(r.kind(), RunKind::Maintenance) && r.status() == RunStatus::Ok
                        })
                },
            );

            wait_for_notifications(
                &fakes.notif,
                "RemovableBackupFinished",
                1,
                Duration::from_secs(10),
            );
            rig.clock.wait_ticks(2);
            let notices = notifications_for(&fakes.notif, "RemovableBackupFinished");
            assert_eq!(
                notices.len(),
                1,
                "OnConnect + Maintenance batch must emit exactly one safe-removal notice: {notices:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// TG-05 (2): FUSE mount blocks `EjectDestination`; `ForceUnmountDestination` clears the busy
/// mount so `EjectDestination` then succeeds.
#[test]
fn tg05_fuse_mount_blocks_eject_until_force_unmount() {
    run_isolated_test(
        "tg05_fuse_mount_blocks_eject_until_force_unmount",
        "KESTIC_TG05_FUSE_EJECT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let mount_state = Arc::new(BusyThenForceMountState::default());
            let driver = Arc::new(BusyThenForceMountDriver {
                state: Arc::clone(&mount_state),
            });
            let rig = DaemonRig::start(root, &latest_variant(), "TG05Fuse", T0, |o| {
                o.enable_scheduler = false;
                o.mount_driver = Some(driver);
            });

            let mount_dir = root.join(&rig.sub).join("media").join("FuseUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-tg05-fuse", "FuseUsb", &mount_dir));
            let (dest_id, _) = add_usb_destination(&rig, "FuseUsb", &repo_dir);

            rig.daemon
                .client
                .mount_destination(dest_id.as_str(), "")
                .expect("MountDestination");

            let eject_err = rig
                .daemon
                .client
                .eject_destination(dest_id.as_str())
                .expect_err("EjectDestination must be refused while FUSE mounted");
            assert!(
                matches!(eject_err, KesticDbusError::AlreadyRunning(_)),
                "expected AlreadyRunning on EjectDestination while FUSE mounted (code {:?})",
                eject_err.code()
            );

            let normal_unmount_err = rig
                .daemon
                .client
                .unmount_destination(dest_id.as_str())
                .expect_err("normal unmount returns busy");
            assert!(
                matches!(normal_unmount_err, KesticDbusError::MountBusy(_)),
                "expected MountBusy on normal unmount (code {:?})",
                normal_unmount_err.code()
            );

            rig.daemon
                .client
                .force_unmount_destination(dest_id.as_str())
                .expect("ForceUnmountDestination");
            assert_eq!(mount_state.force_unmount_calls.load(Ordering::SeqCst), 1);

            let eject_res = rig
                .daemon
                .client
                .eject_destination(dest_id.as_str())
                .expect("EjectDestination after ForceUnmount");
            assert_eq!(eject_res.outcome, EjectOutcome::Ejected);
            rig.daemon.stop();
        },
    );
}

/// TG-05 (3): `PrepareForSleep(true)` interrupts an active `OnConnect` run cleanly, and
/// `PrepareForSleep(false)` restores normal operation without wedging the destination.
#[test]
fn tg05_on_connect_interrupted_by_prepare_for_sleep_recovers() {
    run_isolated_test(
        "tg05_on_connect_interrupted_by_prepare_for_sleep_recovers",
        "KESTIC_TG05_SLEEP_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "TG05Slp", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("SleepUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-tg05-sleep", "SleepUsb", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "SleepUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "SleepOnConn",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            udisks.unmount_filesystem("sdb1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            rig.wrapper.hold("backup");
            udisks.mount_filesystem(usb_fs("sdb1", "uuid-tg05-sleep", "SleepUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "OnConnect active",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(10));

            logind.emit_prepare_for_sleep(true);
            rig.wrapper
                .wait_for('T', "backup", 1, Duration::from_secs(10));
            rig.wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "interrupted on sleep",
                |s| {
                    backup_summary(s, &backup_id).active_run.is_none()
                        && !dest_summary(s, &dest_id).busy
                        && s.recent_runs.iter().any(|r| {
                            r.backup_id() == Some(&backup_id)
                                && r.status() == RunStatus::Interrupted
                        })
                },
            );

            logind.emit_prepare_for_sleep(false);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "wake catch-up run finished",
                |s| {
                    !dest_summary(s, &dest_id).busy
                        && s.recent_runs.iter().any(|r| {
                            r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok
                        })
                },
            );
            let manual_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup after wake");
            let manual_run =
                wait_for_run_finished(&rig.daemon.client, &manual_id, Duration::from_secs(20));
            assert_eq!(manual_run.status(), RunStatus::Ok);
            rig.daemon.stop();
        },
    );
}

/// TG-05 (4): `Adopt` and `ForeignCleanup` succeed after a removable destination's mountpoint
/// shifts to a new directory while preserving `fs_uuid`.
#[test]
fn tg05_adopt_and_foreign_cleanup_after_mountpoint_shift() {
    fn config_dest_path(config_path: &Path, dest_id: &DestinationId) -> PathBuf {
        let cfg = kestic_core::config::load_optional_config(config_path)
            .expect("load config.toml")
            .expect("config.toml present");
        match &cfg.destination(dest_id).expect("dest in config").kind {
            DestinationKind::Local { path } => path.clone(),
            other => panic!("expected Local destination, got {other:?}"),
        }
    }

    run_isolated_test(
        "tg05_adopt_and_foreign_cleanup_after_mountpoint_shift",
        "KESTIC_TG05_SHIFT_ADOPT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "TG05Shf", T0, |o| {
                o.enable_scheduler = false;
                o.enable_monitors = false;
            });

            let media_dir = root.join(&rig.sub).join("media");
            let mount_a = media_dir.join("ShiftAlpha");
            let mount_b = media_dir.join("ShiftBravo");
            let mount_c = media_dir.join("ShiftCharlie");
            let mount_d = media_dir.join("ShiftDelta");
            let repo_a = mount_a.join("kestic-repo");
            let repo_b = mount_b.join("kestic-repo");
            let repo_c = mount_c.join("kestic-repo");
            let repo_d = mount_d.join("kestic-repo");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-tg05-shift", "ShiftUsb", &mount_a));
            let (dest_id, pw) = add_usb_destination(&rig, "ShiftUsb", &repo_a);

            // Seed one adoptable foreign backup (aaaa2222) and one cleanup target (bbbb3333).
            let foreign_src = root.join(&rig.sub).join("foreign-src");
            fs::create_dir_all(&foreign_src).expect("mkdir foreign");
            fs::write(foreign_src.join("f.txt"), b"foreign").expect("write foreign");
            for tag in ["kestic:aaaa2222", "kestic:bbbb3333"] {
                let out = Command::new(&rig.variant.bin)
                    .env("RESTIC_REPOSITORY", &repo_a)
                    .env("RESTIC_PASSWORD", &pw)
                    .args([
                        "backup",
                        &foreign_src.to_string_lossy(),
                        "--tag",
                        tag,
                        "--no-cache",
                    ])
                    .output()
                    .expect("seed foreign snapshot");
                assert!(out.status.success(), "seed foreign snapshot {tag}");
            }
            let mut foreign_backup = Backup::new(
                "ShiftedAdopt",
                Source::folder(&foreign_src),
                dest_id.clone(),
            )
            .expect("foreign backup");
            foreign_backup.id = BackupId::parse("aaaa2222").expect("foreign backup id");
            let meta_doc = kestic_core::meta_snapshot::MetaDocument::new(
                &foreign_backup,
                kestic_core::meta_snapshot::MetaKeys::default(),
            );
            let meta_json = serde_json::to_vec(&meta_doc).expect("meta json");
            let mut meta_child = Command::new(&rig.variant.bin)
                .env("RESTIC_REPOSITORY", &repo_a)
                .env("RESTIC_PASSWORD", &pw)
                .args([
                    "backup",
                    "--stdin",
                    "--stdin-filename",
                    "kestic-meta.json",
                    "--tag",
                    "kestic-meta:aaaa2222",
                    "--no-cache",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn meta backup");
            meta_child
                .stdin
                .take()
                .expect("stdin")
                .write_all(&meta_json)
                .expect("write meta json");
            assert!(meta_child.wait().expect("wait meta").success(), "seed meta");

            // 1. Shift A -> B: config.toml still holds repo_a immediately before AdoptBackups.
            udisks.unmount_filesystem("sdb1");
            fs::rename(&mount_a, &mount_b).expect("move mount A -> B");
            udisks.mount_filesystem(usb_fs("sdc1", "uuid-tg05-shift", "ShiftUsb", &mount_b));
            assert!(repo_b.exists());
            assert_eq!(
                config_dest_path(&rig.daemon.config_path, &dest_id),
                repo_a,
                "config.toml must still hold repo_a before AdoptBackups"
            );
            let adopt_run = rig
                .daemon
                .client
                .adopt_backups(dest_id.as_str(), &["aaaa2222"])
                .expect("AdoptBackups after shift");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &adopt_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            assert_eq!(
                config_dest_path(&rig.daemon.config_path, &dest_id),
                repo_b,
                "AdoptBackups must update config.toml to shifted repo_b"
            );
            let state_after_adopt = rig.daemon.client.get_state().expect("GetState after adopt");
            assert!(
                state_after_adopt
                    .backups
                    .iter()
                    .any(|b| b.backup.name == "ShiftedAdopt"),
                "adopted backup must appear in GetState after shift"
            );

            // 2. Shift B -> C: config.toml still holds repo_b before StartForeignCleanupPreview.
            udisks.unmount_filesystem("sdc1");
            fs::rename(&mount_b, &mount_c).expect("move mount B -> C");
            udisks.mount_filesystem(usb_fs("sdd1", "uuid-tg05-shift", "ShiftUsb", &mount_c));
            assert!(repo_c.exists());
            assert_eq!(
                config_dest_path(&rig.daemon.config_path, &dest_id),
                repo_b,
                "config.toml must still hold repo_b before StartForeignCleanupPreview"
            );
            let foreign_ids = vec!["bbbb3333".to_string()];
            let fc_preview = rig
                .daemon
                .client
                .start_foreign_cleanup_preview(dest_id.as_str(), &foreign_ids, &[])
                .expect("start foreign preview after shift");
            wait_until_within(Duration::from_secs(20), "foreign preview done", || {
                rig.daemon
                    .client
                    .get_foreign_cleanup_preview_status(&fc_preview)
                    .expect("preview status")
                    .state
                    == "done"
            });
            assert_eq!(
                config_dest_path(&rig.daemon.config_path, &dest_id),
                repo_c,
                "StartForeignCleanupPreview must update config.toml to shifted repo_c"
            );

            // 3. Shift C -> D: config.toml still holds repo_c before ExecuteForeignCleanup.
            udisks.unmount_filesystem("sdd1");
            fs::rename(&mount_c, &mount_d).expect("move mount C -> D");
            udisks.mount_filesystem(usb_fs("sde1", "uuid-tg05-shift", "ShiftUsb", &mount_d));
            assert!(repo_d.exists());
            assert_eq!(
                config_dest_path(&rig.daemon.config_path, &dest_id),
                repo_c,
                "config.toml must still hold repo_c before ExecuteForeignCleanup"
            );
            let snaps_before_fc = rig
                .daemon
                .client
                .list_destination_snapshots(dest_id.as_str())
                .expect("list snapshots before foreign cleanup");
            assert!(
                snaps_before_fc
                    .orphaned
                    .iter()
                    .any(|o| o.backup_id == "bbbb3333"),
                "bbbb3333 must be present in orphaned before ExecuteForeignCleanup"
            );
            let fc_run = rig
                .daemon
                .client
                .execute_foreign_cleanup(dest_id.as_str(), &foreign_ids, &[], &fc_preview)
                .expect("ExecuteForeignCleanup after shift");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &fc_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            assert_eq!(
                config_dest_path(&rig.daemon.config_path, &dest_id),
                repo_d,
                "ExecuteForeignCleanup must update config.toml to shifted repo_d"
            );
            let snaps_after_fc = rig
                .daemon
                .client
                .list_destination_snapshots(dest_id.as_str())
                .expect("list snapshots after foreign cleanup");
            assert!(
                snaps_after_fc
                    .orphaned
                    .iter()
                    .all(|o| o.backup_id != "bbbb3333"),
                "bbbb3333 must be removed from orphaned after ExecuteForeignCleanup"
            );

            rig.daemon.stop();
        },
    );
}
