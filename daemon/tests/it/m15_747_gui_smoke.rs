// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #747 offscreen GUI smoke test: permanent 'Run Maintenance Now…' button under
//! Destinations → Maintenance and shared confirmation dialog (`AC-M15-747-1`) across
//! EN/DE and wide/narrow layouts.

use crate::common;
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{RunKind, RunStatus};
use kestic_core::run::history::RunHistory;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::time::Duration;
use time::macros::datetime;

/// AC-M15-747-1 (a), (b): Permanent 'Run Maintenance Now…' button on DestinationDetailPage
/// and shared confirmation dialog from permanent button, pendingForget banner, and
/// BackupFullConfigPage across EN/DE and wide/narrow layouts, plus verifying the confirmed
/// maintenance run executes `forget`, `prune`, and `check` and clears `pending_forget`.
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
                let backup_id;
                let dest_id;
                {
                    let smoke_rig = common::rigs::GuiSmokeRig::start_with(
                        &sub_root,
                        datetime!(2026-12-22 10:00:00 UTC),
                        |o| o.enable_scheduler = false,
                    );
                    let fx = smoke_rig.rig.add_backup("Home", |_| {});
                    backup_id = fx.backup.id.clone();
                    dest_id = fx.dest.id;
                    smoke_rig.rig.daemon.stop();
                }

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

                // Wait for the confirmed maintenance run to finish and verify it executed
                // catch-up forget, prune, and check and cleared pending_forget.
                let mut verified = false;
                let completed = wait_until_within(
                    Duration::from_secs(30),
                    "confirmed maintenance run finishes with prune and check",
                    || {
                        let st = smoke_rig2.rig.daemon.client.get_state().expect("get_state");
                        let dest = st
                            .destinations
                            .iter()
                            .find(|d| d.destination.id == dest_id)
                            .expect("destination");
                        let backup = st
                            .backups
                            .iter()
                            .find(|b| b.backup.id == backup_id)
                            .expect("backup");
                        let maint_run = st.recent_runs.iter().find(|r| {
                            r.destination_id() == &dest_id && r.kind() == RunKind::Maintenance
                        });
                        if let Some(r) = maint_run
                            && r.status() == RunStatus::Ok
                            && !backup.pending_forget
                            && dest.last_prune_at_unix.is_some()
                            && dest.last_check_at_unix.is_some()
                        {
                            let detail = smoke_rig2
                                .rig
                                .daemon
                                .client
                                .get_run_detail(r.id().as_str())
                                .expect("get_run_detail");
                            let stats =
                                detail.run.maintenance().expect("maintenance_stats present");
                            assert!(stats.pruned, "AC-M15-747-1 (b) prune must run");
                            assert!(stats.checked, "AC-M15-747-1 (b) check must run");
                            assert!(
                                detail
                                    .run
                                    .commands()
                                    .iter()
                                    .any(|c| c.args.iter().any(|a| a == "prune")),
                                "AC-M15-747-1 (b) prune command recorded"
                            );
                            assert!(
                                detail
                                    .run
                                    .commands()
                                    .iter()
                                    .any(|c| c.args.iter().any(|a| a == "check")),
                                "AC-M15-747-1 (b) check command recorded"
                            );
                            verified = true;
                            true
                        } else {
                            false
                        }
                    },
                );
                assert!(
                    completed && verified,
                    "AC-M15-747-1 (b) confirmed maintenance run did not complete with prune + check"
                );
                smoke_rig2.rig.daemon.stop();
            }
        },
    );
}
