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
use common::restic_spy::{hold_repo_lock, restic_repo_cmd, send_signal};
use common::run_isolated_test;
use common::state_wait::{
    StatusChangedFdProbe, dest_summary, has_open_fd_for, wait_for_run_finished, wait_for_state,
};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunId, RunKind, RunStatus,
    Schedule, Source,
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

fn verify_restore_fd_guard(
    rig: &DaemonRig,
    probe: &StatusChangedFdProbe,
    dest_id: &DestinationId,
    repo_dir: &Path,
    snap_id: &str,
    restore_target: &Path,
    cancel: bool,
) {
    probe.clear();
    rig.wrapper.hold("restore");
    let restore_id = rig
        .daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: dest_id.as_str().to_string(),
            snapshot_id: snap_id.to_string(),
            selection: vec![],
            target: RestoreTarget::NewFolder {
                dir: restore_target.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Never,
            preview_id: None,
        })
        .expect("StartRestore");
    probe.wait_for_busy(Duration::from_secs(15), "Restore");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(15),
        "Restore FD open",
        |s| dest_summary(s, dest_id).busy && has_open_fd_for(repo_dir),
    );
    if cancel {
        rig.daemon
            .client
            .cancel_run(&restore_id)
            .expect("CancelRun");
    }
    rig.wrapper.release("restore");
    let expected = if cancel {
        RunStatus::Cancelled
    } else {
        RunStatus::Ok
    };
    assert_eq!(
        wait_for_run_finished(&rig.daemon.client, &restore_id, Duration::from_secs(20)).status(),
        expected
    );
    probe.assert_first_idle_has_no_fd(
        Duration::from_secs(15),
        if cancel { "Restore cancel" } else { "Restore" },
    );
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

            // 1. Restore (Ok & Cancel).
            verify_restore_fd_guard(
                &rig,
                &probe,
                &dest_id,
                &repo_dir,
                &snap_id,
                &root.join(&rig.sub).join("restored"),
                false,
            );
            verify_restore_fd_guard(
                &rig,
                &probe,
                &dest_id,
                &repo_dir,
                &snap_id,
                &root.join(&rig.sub).join("restored-cancel"),
                true,
            );

            // 2. Meta: wait for any initial meta run to settle, then rename_backup and verify
            // a new RunKind::Meta run holds the FD and finishes Ok before first idle StatusChanged.
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "dest idle",
                |s| !dest_summary(s, &dest_id).busy,
            );
            let existing_run_ids: std::collections::HashSet<RunId> = rig
                .daemon
                .client
                .get_state()
                .expect("GetState before meta")
                .recent_runs
                .iter()
                .map(|r| r.id().clone())
                .collect();
            probe.clear();
            rig.wrapper.hold("backup");
            rig.daemon
                .client
                .rename_backup(backup_id.as_str(), "BkRM-Renamed")
                .expect("RenameBackup");
            rig.clock.wait_ticks(2);
            probe.wait_for_busy(Duration::from_secs(15), "Meta");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "Meta FD open",
                |s| dest_summary(s, &dest_id).busy && has_open_fd_for(&repo_dir),
            );
            rig.wrapper.release("backup");
            probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "Meta");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "new Meta run Ok",
                |s| {
                    s.recent_runs.iter().any(|r| {
                        !existing_run_ids.contains(r.id())
                            && matches!(r.kind(), RunKind::Meta { .. })
                            && r.status() == RunStatus::Ok
                    })
                },
            );

            rig.daemon.stop();
        },
    );
}

fn seed_foreign_adopt_and_cleanup_snapshots(
    restic_bin: &Path,
    repo_dir: &Path,
    pw: &str,
    dest_id: &DestinationId,
    foreign_src: &Path,
) {
    fs::create_dir_all(foreign_src).expect("mkdir foreign");
    fs::write(foreign_src.join("f.txt"), b"foreign").expect("write foreign");
    for tag in ["kestic:aaaa2222", "kestic:bbbb3333", "kestic:cccc4444"] {
        let out = Command::new(restic_bin)
            .env("RESTIC_REPOSITORY", repo_dir)
            .env("RESTIC_PASSWORD", pw)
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
    let mut foreign_backup =
        Backup::new("ForeignAdopt", Source::folder(foreign_src), dest_id.clone())
            .expect("foreign backup");
    for adopt_id in ["aaaa2222", "cccc4444"] {
        foreign_backup.id = BackupId::parse(adopt_id).expect("foreign backup id");
        let meta_doc = kestic_core::meta_snapshot::MetaDocument::new(
            &foreign_backup,
            kestic_core::meta_snapshot::MetaKeys::default(),
        );
        let meta_json = serde_json::to_vec(&meta_doc).expect("meta json");
        let mut meta_child = Command::new(restic_bin)
            .env("RESTIC_REPOSITORY", repo_dir)
            .env("RESTIC_PASSWORD", pw)
            .args([
                "backup",
                "--stdin",
                "--stdin-filename",
                "kestic-meta.json",
                "--tag",
                &format!("kestic-meta:{adopt_id}"),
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
            "seed foreign meta {adopt_id}"
        );
    }
}

fn verify_mount_and_adopt_fd_guards(
    rig: &DaemonRig,
    probe: &StatusChangedFdProbe,
    dest_id: &DestinationId,
    repo_dir: &Path,
    pw: &str,
    cache_dir: &Path,
) {
    probe.clear();
    let _mount_info = rig
        .daemon
        .client
        .mount_destination(dest_id.as_str(), "")
        .expect("MountDestination");
    probe.assert_first_busy_has_fd(Duration::from_secs(15), "MountDestination");
    assert!(
        has_open_fd_for(repo_dir),
        "[MountDestination] expected open RemovableDirGuard FD while mounted"
    );
    rig.daemon
        .client
        .unmount_destination(dest_id.as_str())
        .expect("UnmountDestination");
    probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "MountDestination");

    probe.clear();
    let before_tag = rig.wrapper.of('S', "tag").len();
    rig.wrapper.hold("tag");
    let adopt_run = rig
        .daemon
        .client
        .adopt_backups(dest_id.as_str(), &["aaaa2222"])
        .expect("AdoptBackups");
    probe.assert_first_busy_has_fd(Duration::from_secs(15), "Adopt");
    wait_until_within(Duration::from_secs(15), "Adopt tag hold armed", || {
        rig.wrapper.hold_armed_marker("tag").exists()
    });
    assert!(
        has_open_fd_for(repo_dir),
        "[Adopt] expected open RemovableDirGuard FD while tag is held"
    );
    rig.wrapper.release("tag");
    assert_eq!(
        wait_for_run_finished(&rig.daemon.client, &adopt_run, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );
    assert!(
        rig.wrapper.of('S', "tag").len() > before_tag,
        "[Adopt] expected restic tag invocation"
    );
    probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "Adopt");

    // Verify Adopt error path enters restic `tag` and stale-lock `list` under `RemovableDirGuard`,
    // fails inside restic while the lock file stays present, and drops FD before first idle StatusChanged.
    probe.clear();
    let before_tag_err = rig.wrapper.of('S', "tag").len();
    let before_list_err = rig.wrapper.of('S', "list").len();
    rig.wrapper.hold("tag");
    let adopt_err_run = rig
        .daemon
        .client
        .adopt_backups(dest_id.as_str(), &["cccc4444"])
        .expect("AdoptBackups error case");
    probe.assert_first_busy_has_fd(Duration::from_secs(15), "Adopt error");
    wait_until_within(
        Duration::from_secs(15),
        "Adopt error tag hold armed",
        || rig.wrapper.hold_armed_marker("tag").exists(),
    );
    assert!(
        has_open_fd_for(repo_dir),
        "[Adopt error] expected open RemovableDirGuard FD while tag is held"
    );
    let mut lock_cmd = restic_repo_cmd(&rig.variant.bin, repo_dir, pw, cache_dir);
    lock_cmd.args(["check", "--read-data"]);
    let lock_guard = hold_repo_lock(lock_cmd, repo_dir);
    send_signal(lock_guard.id(), "STOP");
    rig.wrapper.hold("list");
    rig.wrapper.release("tag");
    wait_until_within(
        Duration::from_secs(15),
        "Adopt error list locks hold armed",
        || rig.wrapper.hold_armed_marker("list").exists(),
    );
    let has_fd_during_list = has_open_fd_for(repo_dir);
    rig.wrapper.release("list");
    assert!(
        has_fd_during_list,
        "[Adopt error] expected open RemovableDirGuard FD during detect_adopt_stale_locks (restic list locks)"
    );
    assert_eq!(
        wait_for_run_finished(&rig.daemon.client, &adopt_err_run, Duration::from_secs(20)).status(),
        RunStatus::Error
    );
    assert!(
        fs::read_dir(repo_dir.join("locks"))
            .expect("read locks dir")
            .next()
            .is_some(),
        "[Adopt error] expected lock file to still be present before releasing SIGSTOP"
    );
    send_signal(lock_guard.id(), "CONT");
    wait_until_within(Duration::from_secs(10), "lock file released", || {
        fs::read_dir(repo_dir.join("locks"))
            .expect("read locks dir")
            .next()
            .is_none()
    });
    drop(lock_guard);
    assert!(
        rig.wrapper.of('S', "tag").len() > before_tag_err,
        "[Adopt error] expected restic tag invocation"
    );
    assert!(
        rig.wrapper.of('S', "list").len() > before_list_err,
        "[Adopt error] expected restic list locks invocation"
    );
    probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "Adopt error");
}

fn verify_delete_and_foreign_cleanup_fd_guards(
    rig: &DaemonRig,
    probe: &StatusChangedFdProbe,
    dest_id: &DestinationId,
    repo_dir: &Path,
    delete_snap_id: &str,
) {
    let del_preview_id = rig
        .daemon
        .client
        .start_delete_snapshots_preview(dest_id.as_str(), &[delete_snap_id.to_string()])
        .expect("start delete preview");
    assert_eq!(wait_for_delete_preview(rig, &del_preview_id).state, "done");
    probe.clear();
    rig.wrapper.hold("forget");
    let del_run = rig
        .daemon
        .client
        .delete_snapshots(
            dest_id.as_str(),
            &[delete_snap_id.to_string()],
            &del_preview_id,
        )
        .expect("DeleteSnapshots");
    probe.assert_first_busy_has_fd(Duration::from_secs(15), "DeleteSnapshots");
    wait_until_within(
        Duration::from_secs(15),
        "DeleteSnapshots forget hold armed",
        || rig.wrapper.hold_armed_marker("forget").exists(),
    );
    assert!(
        has_open_fd_for(repo_dir),
        "[DeleteSnapshots] expected open RemovableDirGuard FD while forget is held"
    );
    rig.wrapper.release("forget");
    assert_eq!(
        wait_for_run_finished(&rig.daemon.client, &del_run, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );
    probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "DeleteSnapshots");

    let foreign_ids = vec!["bbbb3333".to_string()];
    let fc_preview_id = rig
        .daemon
        .client
        .start_foreign_cleanup_preview(dest_id.as_str(), &foreign_ids, &[])
        .expect("start foreign preview");
    assert_eq!(wait_for_foreign_preview(rig, &fc_preview_id).state, "done");
    probe.clear();
    rig.wrapper.hold("forget");
    let fc_run = rig
        .daemon
        .client
        .execute_foreign_cleanup(dest_id.as_str(), &foreign_ids, &[], &fc_preview_id)
        .expect("ExecuteForeignCleanup");
    probe.assert_first_busy_has_fd(Duration::from_secs(15), "ForeignCleanup");
    wait_until_within(
        Duration::from_secs(15),
        "ForeignCleanup forget hold armed",
        || rig.wrapper.hold_armed_marker("forget").exists(),
    );
    assert!(
        has_open_fd_for(repo_dir),
        "[ForeignCleanup] expected open RemovableDirGuard FD while forget is held"
    );
    rig.wrapper.release("forget");
    assert_eq!(
        wait_for_run_finished(&rig.daemon.client, &fc_run, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );
    probe.assert_first_idle_has_no_fd(Duration::from_secs(15), "ForeignCleanup");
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

            seed_foreign_adopt_and_cleanup_snapshots(
                &variant.bin,
                &repo_dir,
                &pw,
                &dest_id,
                &root.join(&rig.sub).join("foreign-src"),
            );

            let cache_dir = root.join(&rig.sub).join("restic-cache");
            verify_mount_and_adopt_fd_guards(&rig, &probe, &dest_id, &repo_dir, &pw, &cache_dir);
            verify_delete_and_foreign_cleanup_fd_guards(
                &rig,
                &probe,
                &dest_id,
                &repo_dir,
                &delete_snap_id,
            );

            rig.daemon.stop();
        },
    );
}
