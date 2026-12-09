// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #385 offscreen GUI smoke test (`AC-M7-385-6`): multi-select «Delete Snapshots…»,
//! Esc exiting deleteMode, HTML escaping (`V-06`), preview dialog with all-snapshots warning,
//! NFR-08 default focus on «Cancel», and single-snapshot context-menu delete across EN/DE & wide/narrow.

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
fn m7_s385_delete_snapshots_smoke() {
    run_isolated_test(
        "m7_s385_delete_snapshots_smoke",
        "KESTIC_M7_385_GUI_INNER",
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
                    datetime!(2026-12-09 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let fx = rig.add_backup("Home <b>&amp;</b>", |_| {});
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
                let scene = "m7-s385-delete-snapshots";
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
