// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! D-Bus integration tests for Issue #552: `restic mount` (FUSE) via `FuseMountDriver`.

use crate::common::daemon_rig::DaemonRig;
use crate::common::fakes::StdFakes;
use crate::common::isolation::{latest_variant, run_isolated_test};
use crate::common::state_wait::{assert_dbus_error_name, wait_for_state};
use kestic_core::model::{Destination, RunStatus};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::KesticDbusError;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-15 00:00:00 UTC);

type UnmountGate = (Sender<()>, Arc<Mutex<Option<Receiver<()>>>>);

#[derive(Default)]
struct FakeMountState {
    fuse_available: AtomicBool,
    alive: AtomicBool,
    unmount_should_fail: AtomicBool,
    unmount_should_return_busy: AtomicBool,
    start_calls: AtomicUsize,
    unmount_calls: AtomicUsize,
    force_unmount_calls: AtomicUsize,
    unmount_gate: Mutex<Option<UnmountGate>>,
    last_args: Mutex<Vec<String>>,
    last_low_priority: AtomicBool,
    last_json_output: AtomicBool,
    last_mount_point: Mutex<Option<PathBuf>>,
    create_snapshots_dir: AtomicBool,
}

struct FakeMountedHandle {
    state: Arc<FakeMountState>,
    mount_point: PathBuf,
}

impl MountedHandle for FakeMountedHandle {
    fn is_alive(&mut self) -> bool {
        self.state.alive.load(Ordering::SeqCst)
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        if let Some((entered_tx, release_rx)) = self.state.unmount_gate.lock().unwrap().take() {
            let _ = entered_tx.send(());
            let _ = release_rx.lock().unwrap().take().unwrap().recv();
        }
        if self.state.unmount_should_return_busy.load(Ordering::SeqCst) {
            return Err(MountError::Busy("Device or resource busy".into()));
        }
        if self.state.unmount_should_fail.load(Ordering::SeqCst) {
            return Err(MountError::Io("simulated unmount failure".into()));
        }
        self.state.unmount_calls.fetch_add(1, Ordering::SeqCst);
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }

    fn unmount_force(&mut self) -> Result<(), MountError> {
        self.state
            .force_unmount_calls
            .fetch_add(1, Ordering::SeqCst);
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }
}

struct FakeMountDriver {
    state: Arc<FakeMountState>,
}

impl FuseMountDriver for FakeMountDriver {
    fn check_fuse_available(&self) -> Result<(), MountError> {
        if self.state.fuse_available.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(MountError::FuseUnavailable(
                "fusermount3 missing in test".into(),
            ))
        }
    }

    fn start_mount(
        &self,
        spec: &ResticCommandSpec,
        _dest: &Destination,
        _secret_store: &dyn SecretStore,
        mount_point: &Path,
        _shutdown_flag: &AtomicBool,
    ) -> Result<Box<dyn MountedHandle>, MountError> {
        self.check_fuse_available()?;
        self.state.start_calls.fetch_add(1, Ordering::SeqCst);
        *self.state.last_args.lock().unwrap() = spec.subcommand_args.clone();
        self.state
            .last_low_priority
            .store(spec.low_priority, Ordering::SeqCst);
        self.state
            .last_json_output
            .store(spec.json_output, Ordering::SeqCst);
        *self.state.last_mount_point.lock().unwrap() = Some(mount_point.to_path_buf());
        if self.state.create_snapshots_dir.load(Ordering::SeqCst) {
            fs::create_dir_all(mount_point.join("snapshots")).expect("create snapshots dir");
            fs::create_dir_all(mount_point.join("ids/a1b2c3d4")).expect("create ids dir");
        }
        Ok(Box::new(FakeMountedHandle {
            state: Arc::clone(&self.state),
            mount_point: mount_point.to_path_buf(),
        }))
    }
}

#[test]
fn ac_m8_552_2_mount_unmount_and_fuse_error() {
    run_isolated_test(
        "ac_m8_552_2_mount_unmount_and_fuse_error",
        "KESTIC_M8_552_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let fake_state = Arc::new(FakeMountState {
                fuse_available: AtomicBool::new(false),
                alive: AtomicBool::new(true),
                create_snapshots_dir: AtomicBool::new(true),
                ..Default::default()
            });
            let driver = Arc::new(FakeMountDriver {
                state: Arc::clone(&fake_state),
            });
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |opts| {
                opts.mount_driver = Some(driver);
            });
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();

            // (a) Missing FUSE returns FuseUnavailable.
            let err = client
                .mount_destination(dest_id, "")
                .expect_err("FuseUnavailable expected");
            assert!(matches!(err, KesticDbusError::FuseUnavailable(_)));
            assert_eq!(fake_state.start_calls.load(Ordering::SeqCst), 0);

            // (b) Enable FUSE, mount with snapshot ID -> returns mount_point + ids/<short_id>.
            fake_state.fuse_available.store(true, Ordering::SeqCst);
            let snap_id = "a1b2c3d4e5f60718293a4b5c6d7e8f9011223344556677889900aabbccddeeff";
            let res = client
                .mount_destination(dest_id, snap_id)
                .expect("MountDestination");
            assert_eq!(res.destination_id, dest_id);
            assert!(
                res.mount_point
                    .ends_with(&format!("kestic/mounts/{dest_id}"))
            );
            assert!(res.open_path.ends_with("ids/a1b2c3d4"));
            let args = fake_state.last_args.lock().unwrap().clone();
            assert_eq!(args[0], "mount");
            assert!(!args.iter().any(|a| a == "--no-lock"));
            assert!(!fake_state.last_low_priority.load(Ordering::SeqCst));
            assert!(!fake_state.last_json_output.load(Ordering::SeqCst));

            // DaemonStateDto lists the active mount and marks destination busy.
            let state = client.get_state().expect("get_state");
            assert_eq!(state.active_mounts.len(), 1);
            assert_eq!(state.active_mounts[0].destination_id, dest_id);
            assert!(
                state
                    .destinations
                    .iter()
                    .find(|d| d.destination.id.as_str() == dest_id)
                    .expect("dest summary")
                    .busy
            );

            // AC-M8-552-3 (a): Concurrent backup is allowed under shared lock while mounted.
            let backup_run_id = client
                .start_backup(fx.backup.id.as_str())
                .expect("concurrent backup while mounted");
            let backup_state = wait_for_state(client, Duration::from_secs(60), "backup ok", |s| {
                s.recent_runs
                    .iter()
                    .find(|r| r.id().as_str() == backup_run_id)
                    .is_some_and(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
            });
            let backup_run = backup_state
                .recent_runs
                .iter()
                .find(|r| r.id().as_str() == backup_run_id)
                .expect("backup run");
            assert_eq!(backup_run.status(), RunStatus::Ok);

            // AC-M8-552-3 (b): Exclusive operations are blocked while mounted.
            let maint_err = client
                .run_destination_maintenance(dest_id)
                .expect_err("maintenance must be blocked while mounted");
            assert_dbus_error_name(&maint_err, "net.daester.Kestic.Error.AlreadyRunning");

            let rm_err = client
                .remove_destination(dest_id)
                .expect_err("remove must be blocked while mounted");
            assert_dbus_error_name(&rm_err, "net.daester.Kestic.Error.AlreadyRunning");

            // If mount dies externally AND unmount fails, reap_dead_mounts keeps it in active_mounts/busy.
            fake_state.alive.store(false, Ordering::SeqCst);
            fake_state.unmount_should_fail.store(true, Ordering::SeqCst);
            let still_stuck = client.get_state().expect("get_state on failed reap");
            assert_eq!(still_stuck.active_mounts.len(), 1);
            assert!(
                still_stuck
                    .destinations
                    .iter()
                    .find(|d| d.destination.id.as_str() == dest_id)
                    .expect("dest summary")
                    .busy
            );
            fake_state
                .unmount_should_fail
                .store(false, Ordering::SeqCst);

            // Once unmount succeeds, get_state reaps the dead mount and unblocks exclusive ops.
            let reaped_state = client.get_state().expect("get_state reaps dead mount");
            assert!(reaped_state.active_mounts.is_empty());
            assert!(
                !reaped_state
                    .destinations
                    .iter()
                    .find(|d| d.destination.id.as_str() == dest_id)
                    .expect("dest summary")
                    .busy
            );
            // Remount cleanly for unmount error & success checks.
            fake_state.alive.store(true, Ordering::SeqCst);
            let remount = client
                .mount_destination(dest_id, "")
                .expect("remount after dead handle reaped");
            assert!(
                !remount.mount_point.is_empty(),
                "remount returns mount_point"
            );
            assert!(
                remount.open_path.starts_with(&remount.mount_point),
                "remount open_path is under mount_point: {remount:?}"
            );
            assert_eq!(fake_state.start_calls.load(Ordering::SeqCst), 2);

            // If unmount fails, active_mounts & busy remain consistent.
            fake_state.unmount_should_fail.store(true, Ordering::SeqCst);
            let unmount_err = client
                .unmount_destination(dest_id)
                .expect_err("simulated unmount failure");
            assert!(matches!(unmount_err, KesticDbusError::Internal(_)));
            assert_eq!(client.get_state().unwrap().active_mounts.len(), 1);
            fake_state
                .unmount_should_fail
                .store(false, Ordering::SeqCst);

            // (c) UnmountDestination unmounts cleanly and clears active_mounts.
            client
                .unmount_destination(dest_id)
                .expect("UnmountDestination");
            let state_after = client.get_state().expect("get_state after unmount");
            assert!(state_after.active_mounts.is_empty());
            assert!(
                !state_after
                    .destinations
                    .iter()
                    .find(|d| d.destination.id.as_str() == dest_id)
                    .expect("dest summary")
                    .busy
            );
            rig.daemon.stop();
        },
    );
}

#[test]
fn ac_m8_552_4_shutdown_unmounts_active_mounts_and_startup_cleans_orphans() {
    run_isolated_test(
        "ac_m8_552_4_shutdown_unmounts_active_mounts_and_startup_cleans_orphans",
        "KESTIC_M8_552_4_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let runtime_dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("runtime"));
            fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700)).expect("chmod");
            let orphan = runtime_dir.join("kestic/mounts/orphaned1");
            fs::create_dir_all(&orphan).expect("create orphan");

            let fake_state = Arc::new(FakeMountState {
                fuse_available: AtomicBool::new(true),
                alive: AtomicBool::new(true),
                ..Default::default()
            });
            let driver = Arc::new(FakeMountDriver {
                state: Arc::clone(&fake_state),
            });
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |opts| {
                opts.mount_driver = Some(driver);
            });
            // Startup cleanup removed the empty orphaned mountpoint directory.
            assert!(!orphan.exists());

            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let mounted = client
                .mount_destination(dest_id, "")
                .expect("MountDestination");
            assert!(!mounted.mount_point.is_empty(), "mount returns mount_point");
            assert!(
                mounted.open_path.starts_with(&mounted.mount_point),
                "mount open_path is under mount_point: {mounted:?}"
            );

            // ConfirmQuit unmounts all active mounts before exiting.
            rig.daemon.stop();
            assert_eq!(fake_state.unmount_calls.load(Ordering::SeqCst), 1);
        },
    );
}

#[test]
fn ac_m8_625_2_unmount_busy_preserves_mount_and_force_unmount_clears_it() {
    run_isolated_test(
        "ac_m8_625_2_unmount_busy_preserves_mount_and_force_unmount_clears_it",
        "KESTIC_M8_625_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let fake_state = Arc::new(FakeMountState {
                fuse_available: AtomicBool::new(true),
                alive: AtomicBool::new(true),
                unmount_should_return_busy: AtomicBool::new(true),
                ..Default::default()
            });
            let driver = Arc::new(FakeMountDriver {
                state: Arc::clone(&fake_state),
            });
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |opts| {
                opts.mount_driver = Some(driver);
            });
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let mounted = client
                .mount_destination(dest_id, "")
                .expect("MountDestination");
            assert!(!mounted.mount_point.is_empty(), "mount returns mount_point");
            assert!(
                mounted.open_path.starts_with(&mounted.mount_point),
                "mount open_path is under mount_point: {mounted:?}"
            );

            // (a) UnmountDestination returns MountBusy while keeping the mount active
            // (including during an in-flight unmount() call).
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            *fake_state.unmount_gate.lock().unwrap() =
                Some((entered_tx, Arc::new(Mutex::new(Some(release_rx)))));
            let unmount_thread = {
                let client_bg = client.clone();
                let dest_bg = dest_id.to_string();
                std::thread::spawn(move || client_bg.unmount_destination(&dest_bg))
            };
            entered_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("unmount did not enter handle");
            let mid_state = client.get_state().expect("get_state during unmount");
            assert_eq!(mid_state.active_mounts.len(), 1);
            release_tx.send(()).expect("release unmount gate");
            let err = unmount_thread
                .join()
                .expect("join unmount")
                .expect_err("MountBusy expected");
            assert!(
                matches!(err, KesticDbusError::MountBusy(_)),
                "expected MountBusy, got {err:?}"
            );
            let state = client.get_state().expect("get_state");
            assert_eq!(state.active_mounts.len(), 1);
            assert!(
                state
                    .destinations
                    .iter()
                    .find(|d| d.destination.id.as_str() == dest_id)
                    .expect("dest summary")
                    .busy
            );

            // (b) ForceUnmountDestination unmounts and clears active_mounts and busy.
            client
                .force_unmount_destination(dest_id)
                .expect("ForceUnmountDestination");
            assert_eq!(fake_state.force_unmount_calls.load(Ordering::SeqCst), 1);
            let state = client.get_state().expect("get_state after force unmount");
            assert!(state.active_mounts.is_empty());
            assert!(
                !state
                    .destinations
                    .iter()
                    .find(|d| d.destination.id.as_str() == dest_id)
                    .expect("dest summary")
                    .busy
            );
            rig.daemon.stop();
        },
    );
}

#[test]
fn ac_m8_627_2_reuse_returns_snapshot_open_path_while_banner_stays_snapshots() {
    run_isolated_test(
        "ac_m8_627_2_reuse_returns_snapshot_open_path_while_banner_stays_snapshots",
        "KESTIC_M8_627_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let fake_state = Arc::new(FakeMountState {
                fuse_available: AtomicBool::new(true),
                alive: AtomicBool::new(true),
                create_snapshots_dir: AtomicBool::new(true),
                ..Default::default()
            });
            let driver = Arc::new(FakeMountDriver {
                state: Arc::clone(&fake_state),
            });
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |opts| {
                opts.mount_driver = Some(driver);
            });
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let snap_id = "a1b2c3d4e5f60718293a4b5c6d7e8f9011223344556677889900aabbccddeeff";
            let first = client
                .mount_destination(dest_id, snap_id)
                .expect("initial MountDestination");
            assert!(first.open_path.ends_with("ids/a1b2c3d4"));
            assert_eq!(fake_state.start_calls.load(Ordering::SeqCst), 1);

            // (b) Banner/tray open_path stays <mount_point>/snapshots even when mounted with a snapshot.
            let state = client.get_state().expect("get_state");
            assert_eq!(state.active_mounts.len(), 1);
            assert!(
                state.active_mounts[0].open_path.ends_with("/snapshots"),
                "expected active_mounts[0].open_path to end with /snapshots, got {}",
                state.active_mounts[0].open_path
            );

            // (a) Reusing the active mount with a snapshot_id returns the snapshot-specific open_path
            // without remounting, while active_mounts[0].open_path remains <mount_point>/snapshots.
            let reused = client
                .mount_destination(dest_id, snap_id)
                .expect("reuse MountDestination");
            assert_eq!(fake_state.start_calls.load(Ordering::SeqCst), 1);
            assert!(reused.open_path.ends_with("ids/a1b2c3d4"));

            let state_after = client.get_state().expect("get_state after reuse");
            assert!(
                state_after.active_mounts[0]
                    .open_path
                    .ends_with("/snapshots"),
                "expected active_mounts[0].open_path to remain /snapshots, got {}",
                state_after.active_mounts[0].open_path
            );

            // Reusing with empty snapshot_id returns <mount_point>/snapshots.
            let reused_root = client
                .mount_destination(dest_id, "")
                .expect("reuse MountDestination without snapshot");
            assert_eq!(fake_state.start_calls.load(Ordering::SeqCst), 1);
            assert!(reused_root.open_path.ends_with("/snapshots"));

            // Unmount, disable snapshots/ directory, mount with "" first then reuse with snap_id:
            // banner open_path falls back to <mount_point>, while reuse returns ids/<short_id>.
            client
                .unmount_destination(dest_id)
                .expect("unmount before fallback check");
            fake_state
                .create_snapshots_dir
                .store(false, Ordering::SeqCst);
            let fallback_mount = client
                .mount_destination(dest_id, "")
                .expect("mount without snapshots dir");
            assert_eq!(fallback_mount.open_path, fallback_mount.mount_point);
            let fallback_state = client.get_state().expect("get_state fallback");
            assert_eq!(
                fallback_state.active_mounts[0].open_path,
                fallback_mount.mount_point
            );
            let fallback_reuse = client
                .mount_destination(dest_id, snap_id)
                .expect("reuse without snapshots dir");
            assert_eq!(fallback_reuse.open_path, fallback_mount.mount_point);
            let fallback_state_after = client.get_state().expect("get_state fallback after reuse");
            assert_eq!(
                fallback_state_after.active_mounts[0].open_path,
                fallback_mount.mount_point
            );
            rig.daemon.stop();
        },
    );
}
