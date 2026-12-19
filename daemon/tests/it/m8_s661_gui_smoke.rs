// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #661 / #677 offscreen GUI smoke test: unified instant narrow/wide PageRow transitions,
//! synchronous `RunDetailPage` header pre-population, and narrow async loading states.
//!
//! Covers:
//! - Global `scrollDuration == 0` on both `pageStack` and `wizardPageStack`
//! - All 4 cross-tab jumps in `MainRouter.qml` plus `openBackupSnapshotBrowser`:
//!   - (a) Overview -> Backups + BackupDetail (`openBackupDetailById`)
//!   - (b) BackupDetail -> Destinations + DestinationDetail (`openDestinationDetailById`)
//!   - (c) BackupDetail «Show All Snapshots» -> Snapshots + RestoreSnapshots
//!   - (d) BackupDetail «View Last Run» -> History + RunDetail (frame-0 real title)
//!   - (e) BackupDetail snapshot preview row -> Snapshots + RestoreSnapshots + RestoreBrowse
//! - Narrow-mode same-tab pushes (4-frame `!frame_saw_moving` + `opacity >= 0.999` + focus restore):
//!   - History -> RunDetail with held `GetRunDetail` (frame-0 title + delayed Loading placeholder)
//!   - Backups -> BackupDetail (fresh push, wide->narrow reuse, resize guard)
//!   - Destinations -> DestinationDetail
//!   - Snapshots -> RestoreSnapshots with held `restic snapshots` (432 px Loading placeholder + shot)

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::RunStatus;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;

#[test]
fn m8_s661_cross_tab_no_bleed_through_smoke() {
    run_isolated_test(
        "m8_s661_cross_tab_no_bleed_through_smoke",
        "KESTIC_M8_661_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (idx, (layout, lang)) in [
                ("narrow", "en"),
                ("narrow", "de"),
                ("wide", "en"),
                ("wide", "de"),
            ]
            .iter()
            .enumerate()
            {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let _fakes = StdFakes::start();
                let back_bus = format!("net.daester.Kestic661Back{idx}");
                let front_bus = format!("net.daester.Kestic661Front{idx}");
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    &back_bus,
                    datetime!(2026-12-18 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |_| {});
                // A second backup keeps the Restore tab on RestorePage (depth 1) in narrow mode
                // so same-tab RestorePage -> RestoreSnapshotsPage push is exercised.
                let _beta = rig.add_backup("Beta", |_| {});
                let client = &rig.daemon.client;

                fs::write(alpha.src_dir.join("alpha.txt"), b"ALPHA-1").unwrap();
                let alpha_run_1 = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup 1");
                wait_for_state(client, Duration::from_secs(30), "backup 1 ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == alpha_run_1)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });

                fs::write(alpha.src_dir.join("alpha.txt"), b"ALPHA-2").unwrap();
                let alpha_run_2 = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup 2");
                wait_for_state(client, Duration::from_secs(30), "backup 2 ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == alpha_run_2)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                assert_ne!(alpha_run_1, alpha_run_2);

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let run_detail_hold = sub_root.join("run_detail.hold");
                let hold_for_daemon = run_detail_hold.clone();
                let _proxy = DelayedDaemon::start_gated(
                    &dbus_addr,
                    &front_bus,
                    &back_bus,
                    move |member, _| {
                        if member == "GetRunDetail" {
                            let start = Instant::now();
                            while hold_for_daemon.exists()
                                && start.elapsed() < Duration::from_secs(15)
                            {
                                thread::sleep(Duration::from_millis(20));
                            }
                        }
                    },
                );
                let snapshots_hold_str = format!("{}.snapshots", rig.wrapper.hold.display());
                let ls_hold_str = format!("{}.ls", rig.wrapper.hold.display());
                let run_detail_hold_str = run_detail_hold.to_string_lossy().into_owned();
                let loading_shot = kestic_test_support::workspace::workspace_root()
                    .join(format!(
                        "target/smoke-artifacts/m8-s661-loading-{layout}-{lang}.png"
                    ))
                    .to_string_lossy()
                    .into_owned();

                let scene = "m8-s661-cross-tab-transition";
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &["--bus-name", &front_bus, "--no-autostart"],
                    &[
                        ("KESTIC_SMOKE_ALPHA_ID", alpha.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_DEST_ID", alpha.dest.id.as_str()),
                        ("KESTIC_SMOKE_ALPHA_RUN_ID", alpha_run_2.as_str()),
                        ("KESTIC_SMOKE_OLDER_RUN_ID", alpha_run_1.as_str()),
                        ("KESTIC_SMOKE_RUN_DETAIL_HOLD", run_detail_hold_str.as_str()),
                        ("KESTIC_SMOKE_SNAPSHOTS_HOLD", snapshots_hold_str.as_str()),
                        ("KESTIC_SMOKE_LS_HOLD", ls_hold_str.as_str()),
                        ("KESTIC_SMOKE_LOADING_SHOT", loading_shot.as_str()),
                    ],
                );

                let _ = fs::remove_file(&run_detail_hold);
                rig.wrapper.release("snapshots");
                rig.wrapper.release("ls");
                rig.daemon.stop();
            }
        },
    );
}
