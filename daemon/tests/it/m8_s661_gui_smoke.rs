// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #661 offscreen GUI smoke test: narrow-mode cross-tab PageRow transitions without
//! intermediate-page bleed-through.
//!
//! Covers all 4 cross-tab jumps in `MainRouter.qml` plus `openBackupSnapshotBrowser`:
//! - (a) Overview -> Backups + BackupDetail (`openBackupDetailById`)
//! - (b) BackupDetail -> Destinations + DestinationDetail (`openDestinationDetailById`)
//! - (c) BackupDetail «Show All Snapshots» -> Snapshots + RestoreSnapshots
//! - (d) BackupDetail «View Last Run» -> History + RunDetail (plus Back & within-tab duration restore)
//! - (e) BackupDetail snapshot preview row -> Snapshots + RestoreSnapshots + RestoreBrowse (plus Back)

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::RunStatus;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use std::time::Duration;
use time::macros::datetime;

#[test]
fn m8_s661_cross_tab_no_bleed_through_smoke() {
    run_isolated_test(
        "m8_s661_cross_tab_no_bleed_through_smoke",
        "KESTIC_M8_661_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("narrow", "en"),
                ("narrow", "de"),
                ("wide", "en"),
                ("wide", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let _fakes = StdFakes::start();
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-18 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |_| {});
                let client = &rig.daemon.client;

                fs::write(alpha.src_dir.join("alpha.txt"), b"ALPHA").unwrap();
                let alpha_run_id = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup");
                wait_for_state(client, Duration::from_secs(30), "backup ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == alpha_run_id)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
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
                    &[],
                    &[
                        ("KESTIC_SMOKE_ALPHA_ID", alpha.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_DEST_ID", alpha.dest.id.as_str()),
                        ("KESTIC_SMOKE_ALPHA_RUN_ID", alpha_run_id.as_str()),
                    ],
                );

                rig.daemon.stop();
            }
        },
    );
}
