// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #747 offscreen GUI smoke test: permanent 'Run Maintenance Now…' button under
//! Destinations → Maintenance and shared confirmation dialog (`AC-M15-747-1`) across
//! EN/DE and wide/narrow layouts.

use crate::common;
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::run::history::RunHistory;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use time::macros::datetime;

/// AC-M15-747-1 (a), (b): Permanent 'Run Maintenance Now…' button on DestinationDetailPage
/// and shared confirmation dialog from permanent button, pendingForget banner, and
/// BackupFullConfigPage across EN/DE and wide/narrow layouts.
#[test]
fn ac_m15_747_1_run_maintenance_button_and_dialog() {
    run_isolated_test(
        "ac_m15_747_1_run_maintenance_button_and_dialog",
        "KESTIC_M15_747_GUI_INNER",
        |root| {
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let smoke_rig = common::rigs::GuiSmokeRig::start_with(
                    &sub_root,
                    datetime!(2026-12-22 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let rig = smoke_rig.rig;
                let fx = rig.add_backup("Home", |_| {});
                let backup_id = fx.backup.id.clone();
                rig.daemon.stop();

                let state_dir = sub_root.join("state").join("kestic");
                let hist = RunHistory::open(&state_dir).expect("open RunHistory");
                hist.set_pending_forget(&backup_id, true)
                    .expect("set pending_forget");
                drop(hist);

                let smoke_rig2 = common::rigs::GuiSmokeRig::start_with(
                    &sub_root,
                    datetime!(2026-12-22 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m15-747-run-maintenance";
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
                smoke_rig2.rig.daemon.stop();
            }
        },
    );
}
