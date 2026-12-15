// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! D-Bus integration tests for Issue #552: `restic mount` (FUSE) via `FuseMountDriver`.

use crate::common::m3::{M3Rig, StdFakes, assert_dbus_error_name, latest_variant};
use crate::common::run_isolated_test;
use kestic_core::model::Destination;
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::KesticDbusError;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-15 00:00:00 UTC);

#[derive(Default)]
struct FakeMountState {
    fuse_available: AtomicBool,
    start_calls: AtomicUsize,
    unmount_calls: AtomicUsize,
    last_args: Mutex<Vec<String>>,
    last_mount_point: Mutex<Option<PathBuf>>,
    create_snapshots_dir: AtomicBool,
}

struct FakeMountedHandle {
    state: Arc<FakeMountState>,
    mount_point: PathBuf,
}

impl MountedHandle for FakeMountedHandle {
    fn is_alive(&mut self) -> bool {
        true
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        self.state.unmount_calls.fetch_add(1, Ordering::SeqCst);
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
    ) -> Result<Box<dyn MountedHandle>, MountError> {
        self.check_fuse_available()?;
        self.state.start_calls.fetch_add(1, Ordering::SeqCst);
        *self.state.last_args.lock().unwrap() = spec.subcommand_args.clone();
        *self.state.last_mount_point.lock().unwrap() = Some(mount_point.to_path_buf());
        if self.state.create_snapshots_dir.load(Ordering::SeqCst) {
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
                create_snapshots_dir: AtomicBool::new(true),
                ..Default::default()
            });
            let driver = Arc::new(FakeMountDriver {
                state: Arc::clone(&fake_state),
            });
            let rig = M3Rig::start(root, &latest_variant(), "docs", START, |opts| {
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

            // (c) Exclusive operations (RunDestinationMaintenance, RemoveDestination) are blocked while mounted.
            let maint_err = client
                .run_destination_maintenance(dest_id)
                .expect_err("maintenance must be blocked while mounted");
            assert_dbus_error_name(&maint_err, "net.daester.Kestic.Error.AlreadyRunning");

            let rm_err = client
                .remove_destination(dest_id)
                .expect_err("remove must be blocked while mounted");
            assert_dbus_error_name(&rm_err, "net.daester.Kestic.Error.AlreadyRunning");

            // UnmountDestination unmounts cleanly and clears active_mounts.
            client
                .unmount_destination(dest_id)
                .expect("UnmountDestination");
            assert_eq!(fake_state.unmount_calls.load(Ordering::SeqCst), 1);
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
        },
    );
}

#[test]
fn ac_m8_552_4_shutdown_unmounts_active_mounts() {
    run_isolated_test(
        "ac_m8_552_4_shutdown_unmounts_active_mounts",
        "KESTIC_M8_552_4_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let fake_state = Arc::new(FakeMountState {
                fuse_available: AtomicBool::new(true),
                ..Default::default()
            });
            let driver = Arc::new(FakeMountDriver {
                state: Arc::clone(&fake_state),
            });
            let rig = M3Rig::start(root, &latest_variant(), "docs", START, |opts| {
                opts.mount_driver = Some(driver);
            });
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let _ = client
                .mount_destination(dest_id, "")
                .expect("MountDestination");

            // ConfirmQuit unmounts all active mounts before exiting.
            client.confirm_quit().expect("ConfirmQuit");
            drop(rig);
            assert_eq!(fake_state.unmount_calls.load(Ordering::SeqCst), 1);
        },
    );
}
