// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S60 offscreen GUI smoke test against an in-process daemon on an isolated session bus:
//! «Copy Shell Environment» in the menu of a destination. English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::path::Path;
use time::macros::datetime;

fn smoke(root: &Path, scene: &str, lang: &str) {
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
        &[],
    );
}

/// AC-M6-60-2 (a), (d): «Copy Shell Environment» in the menu of a destination puts on the
/// clipboard the translated comment line for a new terminal session, the `unset` line, then the
/// `export` lines, the repository first, then the password command of the destination. English
/// and German.
#[test]
fn ac_m6_60_2_a_copy_shell_environment_fills_the_clipboard() {
    run_isolated_test(
        "ac_m6_60_2_a_copy_shell_environment_fills_the_clipboard",
        "KESTIC_M6_60_2_INNER",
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
            rig.add_destination("NAS", |_| {});
            for lang in ["en", "de"] {
                smoke(root, "m6-forms-shell-environment", lang);
            }
            rig.daemon.stop();
        },
    );
}
