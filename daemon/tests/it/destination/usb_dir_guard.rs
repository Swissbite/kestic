// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Strict `RemovableDirGuard` FD timing assertions across the remaining claimed removable paths
//! (`Restore`, `Meta`, `MountDestination`, `Adopt`, `DeleteSnapshots`, `ForeignCleanup`) verified
//! on the first `StatusChanged(busy == false)` (`AC-M9-707-1`, TG-03).

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes};
use common::fixtures::connect_local_repo;
use common::isolation::latest_variant;
use common::run_isolated_test;
use common::state_wait::{
    StatusChangedFdProbe, dest_summary, has_open_fd_for, wait_for_run_finished, wait_for_state,
};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunStatus, Schedule, Source,
};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::RestoreTarget;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::{
    KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, RestoreOverwrite, RestoreRequest,
};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
) -> BackupId {
    fs::create_dir_all(src_dir).expect("mkdir src");
    fs::write(src_dir.join("data.txt"), b"hello usb").expect("write data");
    let mut backup =
        Backup::new(name, Source::folder(src_dir), dest_id.clone()).expect("valid backup");
    backup.schedule = Schedule::ManualOnly;
    let id = rig.daemon.client.add_backup(&backup).expect("AddBackup");
    BackupId::parse(id).expect("backup id")
}

struct SimpleMountHandle {
    mount_point: PathBuf,
}

impl MountedHandle for SimpleMountHandle {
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

struct SimpleMountDriver;

impl FuseMountDriver for SimpleMountDriver {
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
        Ok(Box::new(SimpleMountHandle {
            mount_point: mount_point.to_path_buf(),
        }))
    }
}

fn wait_for_delete_preview(
    rig: &DaemonRig,
    preview_id: &str,
) -> kestic_daemon::dbus_api::DeleteSnapshotsPreviewStatusDto {
    let mut result = None;
    wait_until_within(Duration::from_secs(20), "delete preview done", || {
        let st = rig
            .daemon
            .client
            .get_delete_snapshots_preview_status(preview_id)
            .expect("delete preview status");
        if st.state == "done" {
            result = Some(st);
            true
        } else {
            false
        }
    });
    result.expect("delete preview")
}

fn wait_for_foreign_preview(
    rig: &DaemonRig,
    preview_id: &str,
) -> kestic_daemon::dbus_api::ForeignCleanupPreviewStatusDto {
    let mut result = None;
    wait_until_within(Duration::from_secs(20), "foreign preview done", || {
        let st = rig
            .daemon
            .client
            .get_foreign_cleanup_preview_status(preview_id)
            .expect("foreign preview status");
        if st.state == "done" {
            result = Some(st);
            true
        } else {
            false
        }
    });
    result.expect("foreign preview")
}

/// AC-M9-707-1 (TG-03): `Restore` and `Meta` hold `RemovableDirGuard` while active and drop it
/// strictly before emitting the first `StatusChanged(busy == false)`.
#[test]
fn ac_m9_707_1_restore_and_meta_strict_fd_timing() {
    run_isolated_test(
        "ac_m9_707_1_restore_and_meta_strict_fd_timing",
        "KESTIC_M9_707_1_RESTORE_META_FD_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let bus = variant.bus_name("M9S707RM");
            let rig = DaemonRig::start_on(root, &variant, "M9S707RM", &bus, T0, |o| {
                o.enable_meta_snapshots = true;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("UsbRM");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-rm-1", "UsbRM", &mount_dir));

            let (dest_id, _) = add_usb_destination(&rig, "UsbRM", &repo_dir);
            let backup_id = add_backup_for(&rig, "BkRM", &src_dir, &dest_id);
            let probe = StatusChangedFdProbe::start(
                &bus,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
                dest_id.clone(),
                repo_dir.clone(),
            );

            // Seed one snapshot so Restore has a target.
            let run1 = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &run1, Duration::from_secs(20)).status(),
                RunStatus::Ok
            );
            let snap_id = rig
                .daemon
                .client
                .list_backup_snapshots(backup_id.as_str())
                .expect("list snaps")
                .current_snapshots
                .first()
                .expect("snapshot")
                .id
                .clone();

            // 1. Restore: hold `restore`, verify FD held, release, verify first idle StatusChanged.
            probe.clear();
            let restore_target = root.join(&rig.sub).join("restored");
            rig.wrapper.hold("restore");
            let restore_id = rig
                .daemon
                .client
                .start_restore(&RestoreRequest {
                    destination_id: dest_id.as_str().to_string(),
                    snapshot_id: snap_id,
                    selection: vec![],
                    target: RestoreTarget::NewFolder {
                        dir: restore_target.to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Never,
                    preview_id: None,
                })
                .expect("StartRestore");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "restore active with FD",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.wrapper.release("restore");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &restore_id, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "Restore");

            // 2. Meta: rename_backup schedules a metadata snapshot; hold `backup`, verify FD held.
            probe.clear();
            rig.wrapper.hold("backup");
            rig.daemon
                .client
                .rename_backup(backup_id.as_str(), "BkRM-Renamed")
                .expect("RenameBackup");
            rig.clock.wait_ticks(2);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "meta active with FD",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.wrapper.release("backup");
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "Meta");

            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-1 (TG-03): `MountDestination`, `Adopt`, `DeleteSnapshots`, and `ForeignCleanup`
/// hold `RemovableDirGuard` while active and drop it strictly before the first
/// `StatusChanged(busy == false)`.
#[test]
fn ac_m9_707_1_mount_adopt_delete_and_foreign_cleanup_fd_guards() {
    run_isolated_test(
        "ac_m9_707_1_mount_adopt_delete_and_foreign_cleanup_fd_guards",
        "KESTIC_M9_707_1_REMAINING_FD_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let bus = variant.bus_name("M9S707Rem");
            let rig = DaemonRig::start_on(root, &variant, "M9S707Rem", &bus, T0, |o| {
                o.enable_scheduler = false;
                o.mount_driver = Some(Arc::new(SimpleMountDriver));
            });

            let mount_dir = root.join(&rig.sub).join("media").join("UsbRem");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-rem-1", "UsbRem", &mount_dir));

            let (dest_id, pw) = add_usb_destination(&rig, "UsbRem", &repo_dir);
            let backup_id = add_backup_for(&rig, "BkRem", &src_dir, &dest_id);
            let probe = StatusChangedFdProbe::start(
                &bus,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
                dest_id.clone(),
                repo_dir.clone(),
            );

            // Create two own snapshots (one to delete later, one to keep).
            for _ in 0..2 {
                let r = rig
                    .daemon
                    .client
                    .start_backup(backup_id.as_str())
                    .expect("StartBackup");
                assert_eq!(
                    wait_for_run_finished(&rig.daemon.client, &r, Duration::from_secs(20)).status(),
                    RunStatus::Ok
                );
            }
            let own_snaps = rig
                .daemon
                .client
                .list_backup_snapshots(backup_id.as_str())
                .expect("own snaps")
                .current_snapshots;
            let delete_snap_id = own_snaps[0].id.clone();

            // Seed a foreign backup (data + kestic-meta) for Adopt, and another foreign snapshot for ForeignCleanup.
            let foreign_src = root.join(&rig.sub).join("foreign-src");
            fs::create_dir_all(&foreign_src).expect("mkdir foreign");
            fs::write(foreign_src.join("f.txt"), b"foreign").expect("write foreign");
            for tag in ["kestic:aaaa2222", "kestic:bbbb3333"] {
                let out = Command::new(&variant.bin)
                    .env("RESTIC_REPOSITORY", &repo_dir)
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
                "ForeignAdopt",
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
            let mut meta_child = Command::new(&variant.bin)
                .env("RESTIC_REPOSITORY", &repo_dir)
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
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn meta backup");
            {
                use std::io::Write;
                meta_child
                    .stdin
                    .take()
                    .expect("stdin")
                    .write_all(&meta_json)
                    .expect("write meta json");
            }
            assert!(
                meta_child.wait().expect("wait meta").success(),
                "seed foreign meta"
            );

            // 1. MountDestination: hold mount active, verify FD held, unmount, verify first idle.
            probe.clear();
            let _mount_info = rig
                .daemon
                .client
                .mount_destination(dest_id.as_str(), "")
                .expect("MountDestination");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "mounted with FD",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.daemon
                .client
                .unmount_destination(dest_id.as_str())
                .expect("UnmountDestination");
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "MountDestination");

            // 2. Adopt: hold `tag`, verify FD held, release, verify first idle.
            probe.clear();
            rig.wrapper.hold("tag");
            let adopt_run = rig
                .daemon
                .client
                .adopt_backups(dest_id.as_str(), &["aaaa2222"])
                .expect("AdoptBackups");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "adopt active with FD",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.wrapper.release("tag");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &adopt_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "Adopt");

            // 3. DeleteSnapshots: preview, then hold `forget`, verify FD held, release, verify first idle.
            let del_preview_id = rig
                .daemon
                .client
                .start_delete_snapshots_preview(
                    dest_id.as_str(),
                    std::slice::from_ref(&delete_snap_id),
                )
                .expect("start delete preview");
            let _ = wait_for_delete_preview(&rig, &del_preview_id);
            probe.clear();
            rig.wrapper.hold("forget");
            let del_run = rig
                .daemon
                .client
                .delete_snapshots(
                    dest_id.as_str(),
                    std::slice::from_ref(&delete_snap_id),
                    &del_preview_id,
                )
                .expect("DeleteSnapshots");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "delete snapshots active with FD",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.wrapper.release("forget");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &del_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "DeleteSnapshots");

            // 4. ForeignCleanup: preview, then hold `forget`, verify FD held, release, verify first idle.
            let foreign_ids = vec!["bbbb3333".to_string()];
            let fc_preview_id = rig
                .daemon
                .client
                .start_foreign_cleanup_preview(dest_id.as_str(), &foreign_ids, &[])
                .expect("start foreign preview");
            let _ = wait_for_foreign_preview(&rig, &fc_preview_id);
            probe.clear();
            rig.wrapper.hold("forget");
            let fc_run = rig
                .daemon
                .client
                .execute_foreign_cleanup(dest_id.as_str(), &foreign_ids, &[], &fc_preview_id)
                .expect("ExecuteForeignCleanup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "foreign cleanup active with FD",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.wrapper.release("forget");
            assert_eq!(
                wait_for_run_finished(&rig.daemon.client, &fc_run, Duration::from_secs(20))
                    .status(),
                RunStatus::Ok
            );
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "ForeignCleanup");

            rig.daemon.stop();
        },
    );
}
