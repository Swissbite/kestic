// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S63 offscreen GUI smoke test against an in-process daemon on an isolated session bus: the
//! card of a backup whose last snapshot was forgotten outside Kestic.

mod common;

use common::m3::{
    M3Rig, StdFakes, add_local_destination, backup_summary, latest_variant, restic_cmd,
    wait_for_state,
};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::time::Duration;
use time::macros::datetime;

/// AC-M6-42-1 (e, f): «Home» was backed up twice, then the newer snapshot was forgotten with restic
/// outside Kestic and the snapshot list was read. The card names the missing snapshot with the time
/// of the older one and offers «Back Up Now»; the headline does not say «All data backed up».
/// English and German.
#[test]
fn ac_m6_42_1_e_card_names_the_missing_snapshot_and_offers_back_up_now() {
    run_isolated_test(
        "ac_m6_42_1_e_card_names_the_missing_snapshot_and_offers_back_up_now",
        "KESTIC_M6_42_1_E_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = M3Rig::start_on(
                root,
                &variant,
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-05 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let repo = root.join("repo-NAS");
            let (dest, password) =
                add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = RunConditions {
                    require_ac_power: false,
                    require_network: false,
                    ..RunConditions::default()
                };
            });
            let client = &rig.daemon.client;
            let mut snapshots = Vec::new();
            for _ in 0..2 {
                client.start_backup(home.id.as_str()).expect("start backup");
                let state = wait_for_state(client, Duration::from_secs(30), "Home ran", |s| {
                    backup_summary(s, &home.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|run| {
                            run.status == RunStatus::Ok
                                && run
                                    .stats
                                    .as_ref()
                                    .and_then(|st| st.snapshot_id.as_ref())
                                    .is_some_and(|id| !snapshots.contains(id))
                        })
                });
                snapshots.push(
                    backup_summary(&state, &home.id)
                        .last_run
                        .as_ref()
                        .and_then(|r| r.stats.as_ref())
                        .and_then(|s| s.snapshot_id.clone())
                        .expect("the run recorded its snapshot"),
                );
            }
            let snapshot = snapshots.last().expect("two snapshots").clone();
            let out = restic_cmd(&variant.bin, &repo, &password)
                .args(["forget", "--no-cache", &snapshot])
                .output()
                .expect("run restic forget");
            assert!(out.status.success(), "restic forget");
            client
                .list_backup_snapshots(home.id.as_str())
                .expect("ListBackupSnapshots");
            let state = client.get_state().expect("GetState");
            let summary = backup_summary(&state, &home.id);
            assert!(
                summary.last_snapshot_missing,
                "the daemon marked the snapshot missing"
            );
            assert!(
                summary.last_success_at_unix.is_some(),
                "the older snapshot is still there and gives the time"
            );

            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
            let scene = "m6-overview-snapshot-missing";
            for lang in ["en", "de"] {
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(root),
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
            rig.daemon.stop();
        },
    );
}
