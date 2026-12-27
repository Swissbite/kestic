// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! USB operational edge cases: cancel disarming, unplugged restart + pause, shifted-mountpoint
//! restore and meta runs, sleep/unplug transitions, non-arming probes racing with mount edges,
//! FUSE reprobe drain, and `OnConnect` lock backoff (`AC-M3-04-4`, `AC-M3-09-3`,
//! `AC-M9-706-1` … `AC-M9-706-5`).

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::{
    FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes, wait_for_notifications,
};
use common::fixtures::connect_local_repo;
use common::isolation::latest_variant;
use common::run_isolated_test;
use common::state_wait::{backup_summary, dest_summary, wait_for_backoff_attempt, wait_for_state};
use kestic_core::clock::Clock;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunId, RunKind, RunStatus,
    Schedule, Source,
};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::RestoreTarget;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::{
    DaemonStateDto, KesticClient, KesticDbusError, RestoreOverwrite, RestoreRequest, RunDetailDto,
};
use kestic_i18n::codes::{EjectOutcome, ErrorKind, PendingReasonCode, TestRecoveryKitStatus};
use kestic_test_support::wait::try_poll_every;
use std::collections::HashSet;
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

fn wait_for_run_terminal(client: &KesticClient, run_id: &str, label: &str) -> RunDetailDto {
    try_poll_every(Duration::from_secs(30), Duration::from_millis(50), || {
        client.get_run_detail(run_id).ok().filter(|detail| {
            !matches!(detail.run.status(), RunStatus::Pending | RunStatus::Running)
        })
    })
    .unwrap_or_else(|| panic!("timed out waiting for run {run_id}: {label}"))
}

fn start_and_wait_restore(
    client: &KesticClient,
    dest_id: &DestinationId,
    snap_id: &str,
    selection_path: &Path,
    target_dir: &Path,
    label: &str,
) -> RunDetailDto {
    fs::create_dir_all(target_dir).expect("mkdir restore target");
    let req = RestoreRequest {
        destination_id: dest_id.to_string(),
        snapshot_id: snap_id.to_string(),
        selection: vec![selection_path.to_string_lossy().into_owned()],
        target: RestoreTarget::NewFolder {
            dir: target_dir.to_string_lossy().into_owned(),
        },
        overwrite: RestoreOverwrite::Never,
        preview_id: None,
    };
    let run_id = client.start_restore(&req).expect("StartRestore");
    wait_for_run_terminal(client, &run_id, label)
}

fn assert_restore_unreachable_no_restic(detail: &RunDetailDto, label: &str) {
    assert_eq!(detail.run.status(), RunStatus::Error, "{label}");
    assert_eq!(
        detail.run.error_kind(),
        Some(ErrorKind::DestinationUnreachable),
        "{label}"
    );
    assert!(
        detail.run.commands().is_empty(),
        "restic must not run ({label}): {:?}",
        detail.run.commands()
    );
}

fn meta_run_ids(state: &DaemonStateDto) -> HashSet<RunId> {
    state
        .recent_runs
        .iter()
        .filter(|r| matches!(r.kind(), RunKind::Meta { .. }))
        .map(|r| r.id().clone())
        .collect()
}

fn wait_for_new_meta_run(
    client: &KesticClient,
    before_ids: &HashSet<RunId>,
    label: &str,
) -> (DaemonStateDto, kestic_core::model::Run) {
    let st = wait_for_state(client, Duration::from_secs(30), label, |s| {
        let new_metas: Vec<_> = s
            .recent_runs
            .iter()
            .filter(|r| matches!(r.kind(), RunKind::Meta { .. }) && !before_ids.contains(r.id()))
            .collect();
        !new_metas.is_empty()
            && new_metas
                .iter()
                .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
    });
    let run = st
        .recent_runs
        .iter()
        .find(|r| matches!(r.kind(), RunKind::Meta { .. }) && !before_ids.contains(r.id()))
        .cloned()
        .expect("new meta run");
    (st, run)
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

/// AC-M9-706-5 (b): cancelling an armed `OnConnect` backup run disarms the current mount session
/// so it does not restart on the next scheduler tick until unmount -> remount.
#[test]
fn ac_m9_706_5_cancel_disarms_until_remount() {
    run_isolated_test(
        "ac_m9_706_5_cancel_disarms_until_remount",
        "KESTIC_M9_706_5_CANCEL_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706F", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("CancelUsb");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdg1", "uuid-cancel-1", "CancelUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "CancelUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "CancelPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdg1", &dest_id, "unmounted");
            rig.wrapper.hold("backup");
            udisks.mount_filesystem(usb_fs("sdg1", "uuid-cancel-1", "CancelUsb", &mount_dir));
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(15));

            let run_id = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "active run started",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            let active_id = backup_summary(&run_id, &backup_id)
                .active_run
                .as_ref()
                .expect("active run")
                .id()
                .as_str()
                .to_string();
            rig.daemon.client.cancel_run(&active_id).expect("CancelRun");
            rig.wrapper.release("backup");

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "cancelled",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Cancelled)
                },
            );

            rig.clock.wait_ticks(2);
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                1,
                "(b) cancelled OnConnect backup does not restart on the same mount session"
            );

            unmount_and_wait(&rig, &udisks, "sdg1", &dest_id, "unmounted after cancel");
            udisks.mount_filesystem(usb_fs("sdg1", "uuid-cancel-1", "CancelUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "re-armed after remount",
                |_s| finished_runs_for(&rig, &backup_id) >= 2,
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-5 (c): restarting while a removable drive is unplugged keeps it calm and un-armed;
/// global pause suppresses arming on reconnect; after resume, unmount -> remount completes `Ok`.
#[test]
fn ac_m9_706_5_restart_while_unplugged_arms_on_first_plugin_and_pause_suppresses() {
    run_isolated_test(
        "ac_m9_706_5_restart_while_unplugged_arms_on_first_plugin_and_pause_suppresses",
        "KESTIC_M9_706_5_UNPLUGGED_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "M9S706G", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("UnplugUsb");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdh1", "uuid-unplug-1", "UnplugUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UnplugUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "UnplugPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdh1", &dest_id, "unmounted before restart");
            let sub = rig.sub.clone();
            let bus_name = rig.daemon.bus_name.clone();
            let restart_at = rig.clock.now_utc();
            rig.daemon.stop();

            let restarted =
                DaemonRig::start_on(root, &variant, &sub, &bus_name, restart_at, |opts| {
                    opts.set_restic_provider = false;
                });
            let initial = restarted.daemon.client.get_state().expect("GetState");
            assert!(
                !dest_summary(&initial, &dest_id).availability.reachable,
                "(c) unplugged drive remains disconnected after restart"
            );
            assert!(
                !dest_summary(&initial, &dest_id).has_problem,
                "(c) unplugged drive stays calm after restart"
            );

            restarted
                .daemon
                .client
                .pause_global(&PauseDuration::Indefinite)
                .expect("PauseGlobal");
            udisks.mount_filesystem(usb_fs("sdh1", "uuid-unplug-1", "UnplugUsb", &mount_dir));
            wait_for_state(
                &restarted.daemon.client,
                Duration::from_secs(10),
                "reconnected while paused",
                |s| dest_summary(s, &dest_id).availability.reachable,
            );
            restarted.clock.wait_ticks(2);
            assert_eq!(
                finished_runs_for(&restarted, &backup_id),
                0,
                "(c) global pause suppresses OnConnect run on reconnect"
            );

            restarted
                .daemon
                .client
                .resume_global()
                .expect("ResumeGlobal");
            unmount_and_wait(
                &restarted,
                &udisks,
                "sdh1",
                &dest_id,
                "unmounted after resume",
            );
            udisks.mount_filesystem(usb_fs("sdh1", "uuid-unplug-1", "UnplugUsb", &mount_dir));
            wait_for_state(
                &restarted.daemon.client,
                Duration::from_secs(30),
                "first plugin after resume runs ok",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            restarted.daemon.stop();
        },
    );
}

/// AC-M9-706-3: `restore_worker` probes the removable destination directly, follows shifted
/// mountpoints, and aborts without running `restic` on UUID mismatch or disconnect.
#[test]
fn ac_m9_706_3_restore_follows_shifted_mountpoint_and_refuses_uuid_mismatch() {
    run_isolated_test(
        "ac_m9_706_3_restore_follows_shifted_mountpoint_and_refuses_uuid_mismatch",
        "KESTIC_M9_706_3_RESTORE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706R", T0, |o| {
                o.enable_monitors = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("RestoreUsb");
            let shifted_dir = root.join(&rig.sub).join("media").join("RestoreUsb1");
            let src_dir = root.join(&rig.sub).join("src");
            let sel = src_dir.join("data.txt");
            udisks.add_filesystem(usb_fs("sdi1", "uuid-restore-1", "RestoreUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "RestoreUsb", &mount_dir.join("repo"));
            let backup_id =
                add_backup_for(&rig, "RestoreBk", &src_dir, &dest_id, Schedule::ManualOnly);
            rig.daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "initial backup ok",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            let snap_id = rig
                .daemon
                .client
                .list_backup_snapshots(backup_id.as_str())
                .expect("list snapshots")
                .current_snapshots[0]
                .id
                .clone();

            fs::rename(&mount_dir, &shifted_dir).expect("rename to shifted dir");
            udisks.unmount_filesystem("sdi1");
            udisks.mount_filesystem(usb_fs("sdi1", "uuid-restore-1", "RestoreUsb", &shifted_dir));

            let into_repo_dir = shifted_dir.join("repo").join("restore-into-shifted-repo");
            let into_repo_req = RestoreRequest {
                destination_id: dest_id.to_string(),
                snapshot_id: snap_id.clone(),
                selection: vec![sel.to_string_lossy().into_owned()],
                target: RestoreTarget::NewFolder {
                    dir: into_repo_dir.to_string_lossy().into_owned(),
                },
                overwrite: RestoreOverwrite::Never,
                preview_id: None,
            };
            let into_repo_run = rig
                .daemon
                .client
                .start_restore(&into_repo_req)
                .expect("StartRestore into shifted live repo");
            let detail_into_repo = wait_for_run_terminal(
                &rig.daemon.client,
                &into_repo_run,
                "restore into shifted live repo",
            );
            assert_eq!(detail_into_repo.run.status(), RunStatus::Error);
            assert_eq!(
                detail_into_repo.run.error_kind(),
                Some(ErrorKind::InvalidTarget)
            );
            assert!(
                detail_into_repo.run.commands().is_empty(),
                "restic must not run when targeting shifted live repo: {:?}",
                detail_into_repo.run.commands()
            );
            assert!(
                !into_repo_dir.exists(),
                "empty folder created inside shifted live repo must be cleaned up"
            );

            let target_ok = root.join(&rig.sub).join("restore-out");
            let detail_ok = start_and_wait_restore(
                &rig.daemon.client,
                &dest_id,
                &snap_id,
                &sel,
                &target_ok,
                "shifted restore",
            );
            assert_eq!(detail_ok.run.status(), RunStatus::Ok);
            assert_eq!(
                fs::read_to_string(target_ok.join("data.txt")).expect("read restored file"),
                "hello usb"
            );

            let decoy_sentinel = shifted_dir.join("foreign-sentinel.txt");
            fs::write(&decoy_sentinel, b"untouched").expect("write sentinel");
            udisks.unmount_filesystem("sdi1");
            udisks.mount_filesystem(usb_fs(
                "sdj1",
                "uuid-foreign-restore",
                "ForeignUsb",
                &shifted_dir,
            ));
            let detail_mm = start_and_wait_restore(
                &rig.daemon.client,
                &dest_id,
                &snap_id,
                &sel,
                &root.join(&rig.sub).join("restore-mismatch"),
                "uuid mismatch restore",
            );
            assert_restore_unreachable_no_restic(&detail_mm, "uuid mismatch");
            assert_eq!(
                fs::read_to_string(&decoy_sentinel).expect("read sentinel"),
                "untouched"
            );
            let mm_state = rig.daemon.client.get_state().expect("GetState mismatch");
            assert!(dest_summary(&mm_state, &dest_id).has_problem);
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));

            udisks.unmount_filesystem("sdj1");
            let detail_disc = start_and_wait_restore(
                &rig.daemon.client,
                &dest_id,
                &snap_id,
                &sel,
                &root.join(&rig.sub).join("restore-disconnected"),
                "disconnected restore",
            );
            assert_restore_unreachable_no_restic(&detail_disc, "disconnected");

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-3: `execute_meta_run` follows shifted mountpoints and refuses UUID mismatches
/// without running `restic`, preserving the mismatch `DestinationAvailabilityDto` detail.
#[test]
fn ac_m9_706_3_meta_run_follows_shifted_mountpoint_and_refuses_uuid_mismatch() {
    run_isolated_test(
        "ac_m9_706_3_meta_run_follows_shifted_mountpoint_and_refuses_uuid_mismatch",
        "KESTIC_M9_706_3_META_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706M", T0, |o| {
                o.enable_monitors = false;
                o.enable_meta_snapshots = true;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("MetaUsb");
            let shifted_dir = root.join(&rig.sub).join("media").join("MetaUsb1");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdk1", "uuid-meta-1", "MetaUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "MetaUsb", &mount_dir.join("repo"));
            let backup_id =
                add_backup_for(&rig, "MetaBk", &src_dir, &dest_id, Schedule::ManualOnly);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "initial meta written",
                |s| !backup_summary(s, &backup_id).meta_pending,
            );

            fs::rename(&mount_dir, &shifted_dir).expect("rename meta mount");
            udisks.unmount_filesystem("sdk1");
            udisks.mount_filesystem(usb_fs("sdk1", "uuid-meta-1", "MetaUsb", &shifted_dir));
            let st_before = rig.daemon.client.get_state().expect("GetState");
            let before_shift_ids = meta_run_ids(&st_before);
            let entry = st_before
                .backups
                .into_iter()
                .find(|b| b.backup.id == backup_id)
                .expect("backup");
            let mut edited = entry.backup;
            edited.name = "MetaBkRenamed".to_string();
            rig.daemon
                .client
                .update_backup(&edited, &entry.revision)
                .expect("UpdateBackup triggers meta write");
            let (st_ok, shifted_run) =
                wait_for_new_meta_run(&rig.daemon.client, &before_shift_ids, "shifted meta run ok");
            assert_eq!(shifted_run.status(), RunStatus::Ok);
            assert!(!backup_summary(&st_ok, &backup_id).meta_pending);

            let orig_repo = shifted_dir.join("repo");
            let saved_repo = root.join(&rig.sub).join("saved-repo");
            fs::rename(&orig_repo, &saved_repo).expect("move orig repo aside");
            fs::create_dir_all(&orig_repo).expect("mkdir decoy");
            udisks.unmount_filesystem("sdk1");
            udisks.mount_filesystem(usb_fs(
                "sdl1",
                "uuid-foreign-meta",
                "WrongMeta",
                &shifted_dir,
            ));

            let before_mm_ids = meta_run_ids(&st_ok);
            let rev_mm = st_ok
                .backups
                .iter()
                .find(|b| b.backup.id == backup_id)
                .expect("backup before mm")
                .revision
                .clone();
            edited.name = "MetaBkMismatch".to_string();
            rig.daemon
                .client
                .update_backup(&edited, &rev_mm)
                .expect("UpdateBackup triggers mismatch meta write");
            let (st_mm, mm_run) = wait_for_new_meta_run(
                &rig.daemon.client,
                &before_mm_ids,
                "mismatch meta run finishes with error",
            );
            assert_eq!(mm_run.status(), RunStatus::Error);
            assert_eq!(mm_run.error_kind(), Some(ErrorKind::DestinationUnreachable));
            let mm_detail = rig
                .daemon
                .client
                .get_run_detail(mm_run.id().as_str())
                .expect("meta detail");
            assert!(
                mm_detail.run.commands().is_empty(),
                "restic must not run on UUID mismatch meta write: {:?}",
                mm_detail.run.commands()
            );
            let dest_mm = dest_summary(&st_mm, &dest_id);
            assert!(dest_mm.has_problem, "mismatch must set has_problem");
            let detail = dest_mm
                .availability
                .detail
                .as_deref()
                .expect("mismatch detail must be set");
            assert!(detail.contains("different drive mounted at"), "{detail:?}");
            assert!(detail.contains("uuid-foreign-meta"), "{detail:?}");
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-2 & AC-M3-09-3 (#771-1.5): `PrepareForSleep(true)` during an `OnConnect` backup,
/// followed by USB unmount and `PrepareForSleep(false)`, leaves no `Pending` run.
#[test]
fn ac_m9_706_sleep_and_unplug_on_connect_leaves_no_pending_run() {
    run_isolated_test(
        "ac_m9_706_sleep_and_unplug_on_connect_leaves_no_pending_run",
        "KESTIC_M9_706_SLEEP_UNPLUG_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706SL", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("SleepUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-sleep-unplug", "SleepUSB", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbSleep", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "OnConnectSleep",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            rig.wrapper.hold("backup");
            let _run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "OnConnect backup running",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(5));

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

            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unplugged while asleep");
            let unplug_checked_at = dest_summary(
                &rig.daemon.client.get_state().expect("GetState before wake"),
                &dest_id,
            )
            .availability
            .checked_at_unix;
            rig.clock.advance(Duration::from_secs(1));
            logind.emit_prepare_for_sleep(false);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "wake availability refresh completed",
                |s| dest_summary(s, &dest_id).availability.checked_at_unix > unplug_checked_at,
            );
            rig.clock.wait_ticks(10);

            let state = rig.daemon.client.get_state().expect("GetState after wake");
            assert!(!dest_summary(&state, &dest_id).availability.reachable);
            let has_pending = state
                .recent_runs
                .iter()
                .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Pending);
            assert!(
                !has_pending,
                "unplugged OnConnect backup after sleep must not be forced into Pending: {:?}",
                state.recent_runs
            );
            assert!(
                backup_summary(&state, &backup_id)
                    .pending_primary_code
                    .is_none()
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M3-09-3 & AC-M9-706-3: a sleep-interrupted `ManualOnly` backup on a removable USB
/// destination that is unplugged before wake/precheck stays calm without a `Pending` run.
#[test]
fn ac_m3_09_3_manual_backup_sleep_unplug_precheck_leaves_no_pending_run() {
    run_isolated_test(
        "ac_m3_09_3_manual_backup_sleep_unplug_precheck_leaves_no_pending_run",
        "KESTIC_M3_09_3_MANUAL_SLEEP_UNPLUG_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706MS", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("ManualSleepUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs(
                "sdb1",
                "uuid-manual-sleep-unplug",
                "ManualSleepUsb",
                &mount_dir,
            ));

            let dest_id = add_usb_destination(&rig, "ManualSleepUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "ManualSleepBk",
                &src_dir,
                &dest_id,
                Schedule::ManualOnly,
            );

            rig.wrapper.hold("backup");
            let _run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(15));

            logind.emit_prepare_for_sleep(true);
            udisks.remove_filesystem("sdb1");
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

            logind.emit_prepare_for_sleep(false);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "destination marked disconnected after wake precheck",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );
            rig.clock.wait_ticks(3);

            let state = rig.daemon.client.get_state().expect("GetState after wake");
            let has_pending = state
                .recent_runs
                .iter()
                .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Pending);
            assert!(
                !has_pending,
                "unplugged removable destination must not persist Pending after sleep wake: {:?}",
                state.recent_runs
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-4 (a): non-arming probes (`ListDestinationSnapshots` and `TestRecoveryKit`) racing
/// with a UDisks2 `disconnected -> connected` mount signal do not swallow `OnConnect` arming.
#[test]
fn ac_m9_706_4_non_arming_probe_does_not_swallow_on_connect_edge() {
    run_isolated_test(
        "ac_m9_706_4_non_arming_probe_does_not_swallow_on_connect_edge",
        "KESTIC_M15_783_NON_ARMING_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M15NonArm", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("RaceDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-race", "RaceDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_destination(&rig, "RaceUsb", &repo_dir);
            let kit_pw = new_kit_passphrase().expect("kit passphrase");
            rig.daemon
                .client
                .activate_recovery_kit(dest_id.as_str(), &kit_pw, true, "")
                .expect("ActivateRecoveryKit");
            let backup_id = add_backup_for(
                &rig,
                "RaceBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before race 1");

            udisks.mount_filesystem(fs_info.clone());
            let snap_dto = rig
                .daemon
                .client
                .list_destination_snapshots(dest_id.as_str())
                .expect("ListDestinationSnapshots must succeed against mounted drive");
            assert_eq!(snap_dto.error_kind, None);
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

            rig.clock.advance(Duration::from_hours(2));
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted before race 2");
            udisks.mount_filesystem(fs_info);
            let kit_res = rig
                .daemon
                .client
                .test_recovery_kit(dest_id.as_str(), "wrong-passphrase")
                .expect("TestRecoveryKit must reach restic on mounted drive");
            assert_eq!(kit_res.status, TestRecoveryKitStatus::WrongPassword);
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
/// claim (`removable_reprobe_pending` set), `UnmountDestination` drains the pending reprobe.
#[test]
fn ac_m9_706_4_mount_unmount_drains_removable_reprobe_pending_and_ticks_scheduler() {
    run_isolated_test(
        "ac_m9_706_4_mount_unmount_drains_removable_reprobe_pending_and_ticks_scheduler",
        "KESTIC_M15_783_MOUNT_REPROBE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M15Mount", T0, |opts| {
                opts.mount_driver = Some(Arc::new(SimpleFakeMountDriver));
            });

            let mount_dir = root.join(&rig.sub).join("media").join("FuseDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-fuse", "FuseDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_destination(&rig, "FuseUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "FuseBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            let mount_point = rig
                .daemon
                .client
                .mount_destination(dest_id.as_str(), "")
                .expect("MountDestination");
            assert!(
                !mount_point.mount_point.is_empty(),
                "MountDestination must return non-empty mount point"
            );
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "FUSE mounted",
                |s| !s.active_mounts.is_empty(),
            );

            udisks.unmount_filesystem("sdb1");
            rig.clock.wait_ticks(2);
            let state_during_mount = rig.daemon.client.get_state().expect("GetState");
            assert!(
                dest_summary(&state_during_mount, &dest_id)
                    .availability
                    .reachable,
                "mount probe deferred while FUSE mount claim is held"
            );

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

/// AC-M9-706-4 & AC-M3-04-4: scheduled `OnConnect` backup hitting Exit 11 backs off at +5m
/// without a tight retry loop, and retries and succeeds at +5m emitting `RemovableBackupFinished`.
#[test]
fn ac_m9_706_4_and_m3_04_4_on_connect_lock_backoff_retries_and_succeeds() {
    run_isolated_test(
        "ac_m9_706_4_and_m3_04_4_on_connect_lock_backoff_retries_and_succeeds",
        "KESTIC_M15_783_BACKOFF_OK_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M15Backoff", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("LockDrive");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            let fs_info = usb_fs("sdb1", "uuid-m15-lock", "LockDrive", &mount_dir);
            udisks.add_filesystem(fs_info.clone());

            let dest_id = add_usb_destination(&rig, "LockUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "LockBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unmounted");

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

            rig.clock.advance(Duration::from_secs(2));
            rig.clock.wait_ticks(2);
            assert_eq!(
                rig.wrapper.of('S', "backup").len(),
                1,
                "must not tight-loop retry at +2s after Exit 11"
            );

            let state = rig.daemon.client.get_state().expect("GetState");
            let summary = backup_summary(&state, &backup_id);
            assert_eq!(
                summary.pending_primary_code,
                Some(PendingReasonCode::Backoff)
            );
            let expected_retry = (T0 + time::Duration::minutes(5)).unix_timestamp();
            assert_eq!(summary.pending_retry_at_unix, Some(expected_retry));
            assert!(
                common::fakes::notifications_for(&fakes.notif, "BackupFailed").is_empty(),
                "(c) no immediate BackupFailed notification on transient lock"
            );
            assert!(
                common::fakes::notifications_for(&fakes.notif, "RemovableBackupFinished")
                    .is_empty(),
                "no RemovableBackupFinished while backoff retry is pending"
            );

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

/// AC-M9-707-3 (TG-04): `Drive.Eject` is used when `CanPowerOff == false && Ejectable == true`,
/// direct `Drive.PowerOff` returns `NotSupported` when `CanPowerOff == false`, and UDisks2 error
/// injection (`Lock`, `PowerOff`, `Eject`) surfaces errors cleanly.
#[test]
fn ac_m9_707_3_drive_eject_power_off_not_supported_and_error_injection() {
    run_isolated_test(
        "ac_m9_707_3_drive_eject_power_off_not_supported_and_error_injection",
        "KESTIC_M9_707_3_DRIVE_EJECT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707Ej", T0, |o| {
                o.enable_scheduler = false;
            });

            // 1. Drive with CanPowerOff = false, Ejectable = true -> Drive.Eject used.
            let mount_a = root.join(&rig.sub).join("media").join("OpticalUsb");
            let repo_a = mount_a.join("kestic-repo");
            udisks.add_filesystem(usb_fs("sr0", "uuid-sr0", "OpticalUsb", &mount_a));
            udisks.set_drive_capabilities("drive_sr0", false, true);
            let dest_a = add_usb_destination(&rig, "OpticalUsb", &repo_a);

            // Direct PowerOff call on a non-power-off-capable drive returns NotSupported.
            let direct_err = zbus::block_on(async {
                let conn = zbus::Connection::session().await.expect("session");
                let proxy = zbus::Proxy::new(
                    &conn,
                    "org.freedesktop.UDisks2",
                    "/org/freedesktop/UDisks2/drives/drive_sr0",
                    "org.freedesktop.UDisks2.Drive",
                )
                .await
                .expect("drive proxy");
                let opts: std::collections::HashMap<&str, zbus::zvariant::Variant<'_>> =
                    std::collections::HashMap::new();
                proxy.call::<_, _, ()>("PowerOff", &(opts,)).await
            })
            .expect_err("PowerOff must fail with NotSupported when can_power_off == false");
            assert!(
                direct_err.to_string().contains("NotSupported"),
                "expected NotSupported, got {direct_err}"
            );

            let res_a = rig
                .daemon
                .client
                .eject_destination(dest_a.as_str())
                .expect("EjectDestination via Drive.Eject");
            assert_eq!(res_a.outcome, EjectOutcome::Ejected);
            assert_eq!(
                udisks.recorded_calls(),
                vec!["PowerOff:drive_sr0", "Unmount:sr0", "Eject:drive_sr0",]
            );
            assert!(!udisks.force_seen());

            // 2. Eject / PowerOff / Lock error injection.
            let mount_b = root.join(&rig.sub).join("media").join("ErrUsb");
            let repo_b = mount_b.join("kestic-repo");
            udisks.add_filesystem(usb_fs("sdc1", "uuid-sdc1", "ErrUsb", &mount_b));
            udisks.set_drive_capabilities("drive_sdc1", false, true);
            udisks.set_eject_error("drive_sdc1", Some("org.freedesktop.UDisks2.Error.Failed"));
            let dest_b = add_usb_destination(&rig, "ErrUsb", &repo_b);
            let err_eject = rig
                .daemon
                .client
                .eject_destination(dest_b.as_str())
                .expect_err("Eject error must surface");
            assert!(
                matches!(err_eject, KesticDbusError::Internal(_)),
                "expected Internal on Eject failure (code {:?})",
                err_eject.code()
            );
            assert!(
                udisks
                    .recorded_calls()
                    .contains(&"Eject:drive_sdc1".to_string())
            );

            udisks.set_eject_error("drive_sdc1", None);
            udisks.set_power_off_error("drive_sdd1", Some("org.freedesktop.UDisks2.Error.Failed"));
            let mount_c = root.join(&rig.sub).join("media").join("ErrPwr");
            let repo_c = mount_c.join("kestic-repo");
            udisks.add_filesystem(usb_fs("sdd1", "uuid-sdd1", "ErrPwr", &mount_c));
            let dest_c = add_usb_destination(&rig, "ErrPwr", &repo_c);
            let err_pwr = rig
                .daemon
                .client
                .eject_destination(dest_c.as_str())
                .expect_err("PowerOff error must surface");
            assert!(
                matches!(err_pwr, KesticDbusError::Internal(_)),
                "expected Internal on PowerOff failure (code {:?})",
                err_pwr.code()
            );
            assert!(
                udisks
                    .recorded_calls()
                    .contains(&"PowerOff:drive_sdd1".to_string())
            );

            udisks.set_lock_error("sde1", Some("org.freedesktop.UDisks2.Error.DeviceBusy"));
            let mount_d = root.join(&rig.sub).join("media").join("ErrLock");
            let repo_d = mount_d.join("kestic-repo");
            let mut fs_luks = usb_fs("dm_9", "uuid-dm9", "ErrLock", &mount_d);
            fs_luks.drive_name = "drive_sde1".to_string();
            let mut fs_raw = usb_fs("sde1", "uuid-raw-sde1", "RawLuks", &mount_d);
            fs_raw.mount_points.clear();
            fs_raw.drive_name = "drive_sde1".to_string();
            udisks.add_filesystem(fs_raw);
            udisks.add_filesystem(fs_luks);
            udisks.set_crypto_backing("dm_9", "sde1");
            let dest_d = add_usb_destination(&rig, "ErrLock", &repo_d);
            let err_lock = rig
                .daemon
                .client
                .eject_destination(dest_d.as_str())
                .expect_err("Lock error must surface");
            assert!(
                matches!(err_lock, KesticDbusError::DriveBusy(_)),
                "expected DriveBusy on Lock DeviceBusy (code {:?})",
                err_lock.code()
            );
            let lock_calls = udisks.recorded_calls();
            assert!(lock_calls.contains(&"Lock:sde1".to_string()));
            assert!(
                !lock_calls.contains(&"PowerOff:drive_sde1".to_string()),
                "must not PowerOff after Lock failure: {lock_calls:?}"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-707-3 (TG-04): Nested LUKS (`dm-1 -> dm-0 -> sdb1`) locks both layers in order before
/// `PowerOff`, and an unmounted unlocked LUKS sibling on the same physical drive blocks
/// `PowerOff` and returns `UnmountedOtherVolumesMounted`.
#[test]
fn ac_m9_707_3_nested_luks_and_unmounted_unlocked_sibling() {
    run_isolated_test(
        "ac_m9_707_3_nested_luks_and_unmounted_unlocked_sibling",
        "KESTIC_M9_707_3_NESTED_LUKS_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S707Lk", T0, |o| {
                o.enable_scheduler = false;
            });

            // 1. Nested LUKS: dm_1 (mounted) -> dm_0 -> sdb1 (drive_sdb1).
            let mount_nested = root.join(&rig.sub).join("media").join("NestedLuks");
            let repo_nested = mount_nested.join("kestic-repo");
            let mut fs_outer = usb_fs("sdb1", "uuid-outer", "", &mount_nested);
            fs_outer.mount_points.clear();
            fs_outer.drive_name = "drive_sdb1".to_string();
            let mut fs_mid = usb_fs("dm_0", "uuid-mid", "", &mount_nested);
            fs_mid.mount_points.clear();
            fs_mid.drive_name = "drive_sdb1".to_string();
            let mut fs_inner = usb_fs("dm_1", "uuid-inner", "NestedLuks", &mount_nested);
            fs_inner.drive_name = "drive_sdb1".to_string();
            udisks.add_filesystem(fs_outer);
            udisks.add_filesystem(fs_mid);
            udisks.add_filesystem(fs_inner);
            udisks.set_crypto_backing("dm_0", "sdb1");
            udisks.set_crypto_backing("dm_1", "dm_0");

            let dest_nested = add_usb_destination(&rig, "NestedLuks", &repo_nested);
            let res_nested = rig
                .daemon
                .client
                .eject_destination(dest_nested.as_str())
                .expect("EjectDestination nested LUKS");
            assert_eq!(res_nested.outcome, EjectOutcome::Ejected);
            assert_eq!(
                udisks.recorded_calls(),
                vec![
                    "Unmount:dm_1",
                    "Lock:dm_0",
                    "Lock:sdb1",
                    "PowerOff:drive_sdb1",
                ]
            );

            // 2. Unmounted unlocked LUKS sibling on the same drive prevents PowerOff.
            let mount_sib = root.join(&rig.sub).join("media").join("SibMain");
            let repo_sib = mount_sib.join("kestic-repo");
            let mut fs_main = usb_fs("sdc1", "uuid-sdc1", "SibMain", &mount_sib);
            fs_main.drive_name = "drive_sib".to_string();
            let mut fs_luks_raw = usb_fs("sdc2", "uuid-sdc2", "SibLuks", &mount_sib);
            fs_luks_raw.mount_points.clear();
            fs_luks_raw.drive_name = "drive_sib".to_string();
            let mut fs_luks_clear = usb_fs("dm_2", "uuid-dm2", "SibClear", &mount_sib);
            fs_luks_clear.mount_points.clear();
            fs_luks_clear.drive_name = "drive_sib".to_string();
            udisks.add_filesystem(fs_main);
            udisks.add_filesystem(fs_luks_raw);
            udisks.add_filesystem(fs_luks_clear);
            udisks.set_crypto_backing("dm_2", "sdc2");

            let dest_sib = add_usb_destination(&rig, "SibMain", &repo_sib);
            let res_sib = rig
                .daemon
                .client
                .eject_destination(dest_sib.as_str())
                .expect("EjectDestination with unmounted unlocked LUKS sibling");
            assert_eq!(res_sib.outcome, EjectOutcome::UnmountedOtherVolumesMounted);
            let calls = udisks.recorded_calls();
            assert!(calls.contains(&"Unmount:sdc1".to_string()));
            assert!(
                !calls.contains(&"Lock:sdc2".to_string()),
                "must not Lock unmounted unlocked LUKS sibling: {calls:?}"
            );
            assert!(
                !calls.contains(&"Eject:drive_sib".to_string()),
                "must not Eject drive when unmounted unlocked LUKS sibling remains: {calls:?}"
            );
            assert!(
                !calls.contains(&"PowerOff:drive_sib".to_string()),
                "must not PowerOff when unmounted unlocked LUKS sibling remains: {calls:?}"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706 (TG-04): `PropertiesChanged` on `org.freedesktop.UDisks2.Filesystem.MountPoints`
/// triggers `OnConnect` backup, and UDisks2 method delay injection is handled cleanly.
#[test]
fn ac_m9_706_properties_changed_and_delay_injection() {
    run_isolated_test(
        "ac_m9_706_properties_changed_and_delay_injection",
        "KESTIC_M9_706_PROP_CHANGED_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "M9S706Pc", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("PropUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-prop-1", "PropUsb", &mount_dir));
            let dest_id = add_usb_destination(&rig, "PropUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "PropBk",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
            );

            // Transition to unmounted via PropertiesChanged, then back to mounted via PropertiesChanged.
            udisks.emit_properties_changed("sdb1", &[]);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            udisks.emit_properties_changed("sdb1", &[mount_dir.to_string_lossy().into_owned()]);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "OnConnect via PropertiesChanged completed",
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

            udisks.set_method_delay("Unmount:sdb1", Some(Duration::from_millis(300)));
            let client_bg = rig.daemon.client.clone();
            let dest_id_bg = dest_id.clone();
            let t_start = std::time::Instant::now();
            let eject_handle = std::thread::spawn(move || {
                client_bg
                    .eject_destination(dest_id_bg.as_str())
                    .expect("EjectDestination with Unmount delay")
            });
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(5),
                "eject busy during slow Unmount",
                |s| dest_summary(s, &dest_id).busy,
            );
            let t_get = std::time::Instant::now();
            let _ = rig
                .daemon
                .client
                .get_state()
                .expect("GetState non-blocking");
            assert!(
                t_get.elapsed() < Duration::from_millis(150),
                "GetState must stay responsive while UDisks2 Unmount is delayed"
            );
            let eject = eject_handle.join().expect("eject thread");
            assert!(
                t_start.elapsed() >= Duration::from_millis(300),
                "UDisks2 Unmount delay must have elapsed (>= 300ms)"
            );
            assert_eq!(eject.outcome, EjectOutcome::Ejected);

            rig.daemon.stop();
        },
    );
}
