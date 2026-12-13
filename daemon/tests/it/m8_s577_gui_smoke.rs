// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #577 offscreen GUI smoke test: hide `Compare…` and `Delete…` on `RestoreSnapshotsPage`
//! when shifted to the left column, close right-hand sub-pages on context-menu actions, and clear
//! stale `deleteMode`/`compareMode` on drill-down across EN/DE and wide/narrow layouts.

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
fn m8_s577_hide_actions_smoke() {
    run_isolated_test(
        "m8_s577_hide_actions_smoke",
        "KESTIC_M8_577_GUI_INNER",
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
                let fx = rig.add_backup("Home", |_| {});
                let client = &rig.daemon.client;

                for (name, bytes) in [("a.bin", b"AAA".as_slice()), ("b.bin", b"BBB".as_slice())] {
                    fs::write(fx.src_dir.join(name), bytes).unwrap();
                    let run_id = client.start_backup(&fx.backup_id_str).expect("StartBackup");
                    wait_for_state(client, Duration::from_secs(30), "backup ok", |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    });
                }

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s577-hide-actions";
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
                    &[],
                );
                rig.daemon.stop();
            }
        },
    );
}
