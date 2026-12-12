// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S49b offscreen GUI smoke test against an in-process daemon on an isolated session bus:
//! «Show Command» on remaining sites (maintenance, restore, wizards, read-only pages, settings
//! `version`, stale-lock banner). English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::path::Path;
use time::macros::datetime;

fn smoke(root: &Path, scene: &str, lang: &str, dest_id: &str, backup_id: &str) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        "wide",
        lang,
        &format!("target/smoke-artifacts/{scene}-wide-{lang}.png"),
        &[],
        &[
            ("KESTIC_SMOKE_DEST_ID", dest_id),
            ("KESTIC_SMOKE_BACKUP_ID", backup_id),
        ],
    );
}

/// AC-M6-49-1 (a), (b): remaining sites offer «Show Command» and show the restic command as
/// Kestic starts it, without secrets, in English and German.
#[test]
fn ac_m6_49_1_remaining_sites_gui_smoke() {
    run_isolated_test(
        "ac_m6_49_1_remaining_sites_gui_smoke",
        "KESTIC_M6_49_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-02 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let fixture = rig.add_backup("Docs", |_| {});
            for lang in ["en", "de"] {
                smoke(
                    root,
                    "m6-49-show-command",
                    lang,
                    fixture.dest.id.as_str(),
                    fixture.backup.id.as_str(),
                );
            }
            rig.daemon.stop();
        },
    );
}
