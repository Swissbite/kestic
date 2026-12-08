// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S38 offscreen GUI smoke test against an in-process daemon on an isolated session bus: the
//! password fields warn about whitespace at the edges and control characters.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use time::macros::datetime;

/// AC-M6-38-2: the password of a new repository in «Add Destination» and «New Backup» (a) shows
/// the warning below the field and (b) keeps «Next» disabled for a space at an edge, a tab or a
/// line break, while an accepted password hides the warning. Existing-repository password fields in
/// «Add Destination», «New Backup», the edit page and «Update Saved Password…» accept those
/// passwords without warning and keep «Next», «Save» or «Verify and Save» enabled. Screenshots in
/// English and German, wide and narrow. Nothing is saved.
#[test]
fn ac_m6_38_2_gui_password_warning() {
    run_isolated_test(
        "ac_m6_38_2_gui_password_warning",
        "KESTIC_M6_38_2_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let dest = rig.add_destination("NAS", |_| {});
            let folder = root.join("new-repo");
            std::fs::create_dir_all(&folder).expect("folder");
            let config_before = std::fs::read(&rig.daemon.config_path).expect("config");

            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            let folder = folder.to_string_lossy();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                smoke.run_with_env(
                    "m6-forms-password-rule",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m6-password-rule-wizard-{layout}-{lang}.png"),
                    &[],
                    &[
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &folder),
                    ],
                );
            }
            assert_eq!(
                std::fs::read(&rig.daemon.config_path).expect("config"),
                config_before,
                "nothing saved"
            );
            rig.daemon.stop();
        },
    );
}
