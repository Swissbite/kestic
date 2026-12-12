// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S46 offscreen GUI smoke tests: automatic own-repository exclude row (AC-M6-46-2)
//! and other-destination repository warning with one-click exclude (AC-M6-46-3).

use crate::common;

use common::m3::{M3Rig, StdFakes, add_local_destination, latest_variant};
use common::run_isolated_test;
use kestic_core::model::{RunConditions, Source};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::path::Path;
use time::macros::datetime;

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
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
}

/// AC-M6-46-2 (a, b, c) and AC-M6-46-3 (a, b): BackupDetailPage shows the warning for
/// `OtherLocal` with `[Exclude]`, one-click exclude clears it, and BackupExcludesEditPage shows
/// `OwnLocal` read-only as «Repository of this destination (automatic)» without a remove button.
#[test]
fn ac_m6_46_2_and_46_3_gui_smoke() {
    run_isolated_test(
        "ac_m6_46_2_and_46_3_gui_smoke",
        "KESTIC_M6_46_GUI_INNER",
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
            let src = root.join("src");
            let own_repo = src.join("OwnRepo");
            let other_repo = src.join("OtherRepo");
            fs::create_dir_all(&own_repo).expect("mkdir own");
            fs::create_dir_all(&other_repo).expect("mkdir other");

            let own_dest = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &own_repo,
                "OwnLocal",
                |_| {},
            )
            .0;
            add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &other_repo,
                "OtherLocal",
                |_| {},
            );
            let backup = rig.add_backup_to(&own_dest, "Home", |b| {
                b.source = Source::folder(&src);
                b.run_conditions = RunConditions {
                    require_ac_power: false,
                    require_network: false,
                    ..RunConditions::default()
                };
            });

            smoke(root, "m6-forms-repo-in-source", "wide", "en");

            // Reset user exclude folders before running the German scene on the same daemon.
            let state = rig.daemon.client.get_state().expect("get_state");
            let entry = state
                .backups
                .iter()
                .find(|b| b.backup.id == backup.id)
                .expect("backup in state");
            let mut reset = entry.backup.clone();
            reset.excludes.folders.clear();
            rig.daemon
                .client
                .update_backup(&reset, &entry.revision)
                .expect("reset backup excludes");

            smoke(root, "m6-forms-repo-in-source", "wide", "de");
            rig.daemon.stop();
        },
    );
}
