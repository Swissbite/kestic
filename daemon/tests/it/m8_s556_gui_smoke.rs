// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #556 offscreen GUI smoke test: direct «View last run» action on `BackupDetailPage`.
//!
//! Verifies across wide/narrow and EN/DE:
//! - AC-1: `viewLastRunRow` is visible below the status block with localized label and reachable via Tab (NFR-09).
//! - AC-2: Activating `viewLastRunRow` (Return and click) opens `RunDetailPage` on the Result tab for `lastRunId`.
//! - AC-3: `viewLastRunRow` is hidden when a backup has never run yet.
//! - AC-4: EN/DE localization and offscreen screenshots under `target/smoke-artifacts/`.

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
fn m8_s556_view_last_run_smoke() {
    run_isolated_test(
        "m8_s556_view_last_run_smoke",
        "KESTIC_M8_556_GUI_INNER",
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
                let _fakes = StdFakes::start();
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-13 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |_| {});
                let never = rig.add_backup("NeverRun", |_| {});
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

                // Start a second run on Alpha held by the wrapper so both lastRunId and activeRunId
                // exist simultaneously, verifying activeRunId priority and live Result refresh.
                rig.wrapper.hold("backup");
                let active_run_id = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup active");
                wait_for_state(client, Duration::from_secs(30), "backup active", |s| {
                    s.backups.iter().any(|b| {
                        b.backup.id.as_str() == alpha.backup_id_str
                            && b.active_run
                                .as_ref()
                                .is_some_and(|r| r.id().as_str() == active_run_id)
                    })
                });
                let hold_marker = format!("{}.backup", rig.wrapper.hold.display());

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s556-view-last-run";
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
                        ("KESTIC_SMOKE_ALPHA_RUN_ID", alpha_run_id.as_str()),
                        ("KESTIC_SMOKE_ACTIVE_RUN_ID", active_run_id.as_str()),
                        ("KESTIC_SMOKE_NEVER_ID", never.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_HOLD_MARKER", hold_marker.as_str()),
                    ],
                );

                rig.wrapper.release("backup");
                rig.daemon.stop();
            }
        },
    );
}
