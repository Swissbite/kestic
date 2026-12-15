// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Issue #552 offscreen GUI smoke test:
//! - «Mount as Folder…» (`restoreMountAction`) mounts via `FuseMountDriver`, shows
//!   `activeMountBanner` with literal destination name (`NAS <1> & Docs`), Open Folder, Show
//!   Command, and Unmount, opens `ShowCommandDialog` with `restic mount` (no `--no-lock`),
//!   verifies `FuseUnavailable` error banner (including closing and re-triggering), and checks
//!   `restoreBrowseMountAction` in EN/DE wide & narrow layouts.

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{Destination, KeepCount, RunStatus};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use time::macros::datetime;

struct SmokeMountedHandle {
    mount_point: PathBuf,
    unmount_busy_marker: PathBuf,
}

impl MountedHandle for SmokeMountedHandle {
    fn is_alive(&mut self) -> bool {
        true
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        if self.unmount_busy_marker.exists() {
            return Err(MountError::Busy("Device or resource busy".into()));
        }
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }

    fn unmount_force(&mut self) -> Result<(), MountError> {
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }
}

struct SmokeMountDriver {
    fuse_fail_marker: PathBuf,
    unmount_busy_marker: PathBuf,
    snapshot_short_id: Arc<Mutex<Option<String>>>,
}

impl FuseMountDriver for SmokeMountDriver {
    fn check_fuse_available(&self) -> Result<(), MountError> {
        if self.fuse_fail_marker.exists() {
            Err(MountError::FuseUnavailable(
                "fusermount3 missing in smoke test".into(),
            ))
        } else {
            Ok(())
        }
    }

    fn start_mount(
        &self,
        _spec: &ResticCommandSpec,
        _dest: &Destination,
        _secret_store: &dyn SecretStore,
        mount_point: &Path,
        _shutdown_flag: &AtomicBool,
    ) -> Result<Box<dyn MountedHandle>, MountError> {
        self.check_fuse_available()?;
        fs::create_dir_all(mount_point.join("snapshots"))
            .map_err(|e| MountError::Io(e.to_string()))?;
        if let Some(short) = self.snapshot_short_id.lock().unwrap().as_deref() {
            fs::create_dir_all(mount_point.join("ids").join(short))
                .map_err(|e| MountError::Io(e.to_string()))?;
        }
        Ok(Box::new(SmokeMountedHandle {
            mount_point: mount_point.to_path_buf(),
            unmount_busy_marker: self.unmount_busy_marker.clone(),
        }))
    }
}

#[test]
fn ac_m8_552_5_gui_mount_banner_and_show_command() {
    run_isolated_test(
        "ac_m8_552_5_gui_mount_banner_and_show_command",
        "KESTIC_M8_552_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let fuse_fail_marker = sub_root.join("fuse-fail.marker");
                let unmount_busy_marker = sub_root.join("unmount-busy.marker");
                let snapshot_short_id = Arc::new(Mutex::new(None));
                let _fakes = StdFakes::start();
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-15 00:00:00 UTC),
                    |o| {
                        o.enable_scheduler = false;
                        o.mount_driver = Some(Arc::new(SmokeMountDriver {
                            fuse_fail_marker: fuse_fail_marker.clone(),
                            unmount_busy_marker: unmount_busy_marker.clone(),
                            snapshot_short_id: Arc::clone(&snapshot_short_id),
                        }));
                    },
                );
                let alpha = rig.add_backup("Alpha", |b| {
                    b.retention.keep_last = Some(KeepCount::Unlimited);
                });
                let mut updated_dest = alpha.dest;
                updated_dest.name = "NAS <1> & Docs".to_string();
                let rev = rig
                    .daemon
                    .client
                    .get_state()
                    .unwrap()
                    .destinations
                    .into_iter()
                    .find(|d| d.destination.id == updated_dest.id)
                    .unwrap()
                    .revision;
                rig.daemon
                    .client
                    .update_destination(
                        &updated_dest,
                        "connect",
                        "",
                        &Default::default(),
                        false,
                        &rev,
                    )
                    .expect("rename destination");

                // Create 1 snapshot so RestoreBrowsePage can be opened and tested.
                let run_id = rig
                    .daemon
                    .client
                    .start_backup(alpha.backup.id.as_str())
                    .expect("start_backup");
                let st = wait_for_state(
                    &rig.daemon.client,
                    std::time::Duration::from_secs(60),
                    "backup ok",
                    |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );
                assert!(
                    st.recent_runs
                        .iter()
                        .any(|r| r.id().as_str() == run_id && r.status() == RunStatus::Ok)
                );
                let snaps = rig
                    .daemon
                    .client
                    .list_backup_snapshots(alpha.backup.id.as_str())
                    .expect("list_backup_snapshots");
                let short_id = snaps
                    .current_snapshots
                    .first()
                    .expect("snapshot created")
                    .short_id
                    .clone();
                *snapshot_short_id.lock().unwrap() = Some(short_id.clone());

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s552-mount";
                let screenshot = format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png");
                let marker_str = fuse_fail_marker.to_string_lossy().into_owned();
                let busy_marker_str = unmount_busy_marker.to_string_lossy().into_owned();
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    layout,
                    lang,
                    &screenshot,
                    &[],
                    &[
                        ("KESTIC_SMOKE_FUSE_FAIL_MARKER", marker_str.as_str()),
                        ("KESTIC_SMOKE_UNMOUNT_BUSY_MARKER", busy_marker_str.as_str()),
                        ("KESTIC_SMOKE_SNAPSHOT_SHORT_ID", short_id.as_str()),
                    ],
                );
                assert!(
                    Path::new(&screenshot).exists() || Path::new("..").join(&screenshot).exists(),
                    "screenshot {screenshot} missing"
                );
                rig.daemon.stop();
            }
        },
    );
}
