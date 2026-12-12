// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S63 offscreen GUI smoke test against an in-process daemon on an isolated session bus: the
//! card of a backup whose last snapshot was forgotten outside Kestic.

use crate::common;

use common::m3::{
    M3Rig, StdFakes, add_local_destination, backup_summary, latest_variant, restic_cmd,
    wait_for_state,
};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::path::Path;
use std::time::Duration;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::{datetime, format_description};

/// AC-M6-42-1 (e, f): «Home» has a snapshot from nine days ago and was backed up once, then the
/// newer snapshot was forgotten with restic outside Kestic and the snapshot list was read. The card
/// names the missing snapshot with the time of the older one and offers «Back Up Now»; the headline
/// does not say «All data backed up».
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
            // The older snapshot is made directly with restic and dated nine days before the daemon's
            // clock, so the card shows a time that cannot be mistaken for the run that was just forgotten.
            let nine_days_ago = (datetime!(2026-12-05 10:00:00 UTC) - time::Duration::days(9))
                .format(&format_description!(
                    "[year]-[month]-[day] [hour]:[minute]:[second]"
                ))
                .expect("format snapshot time");
            let out = restic_cmd(&variant.bin, &repo, &password)
                .args([
                    "backup",
                    "--no-cache",
                    "--time",
                    &nine_days_ago,
                    "--tag",
                    &home.tag(),
                ])
                .arg(root.join(&rig.sub).join("src-Home"))
                .output()
                .expect("run restic backup");
            assert!(out.status.success(), "restic backup of the older snapshot");
            client.start_backup(home.id.as_str()).expect("start backup");
            let state = wait_for_state(client, Duration::from_secs(30), "Home ran", |s| {
                backup_summary(s, &home.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == RunStatus::Ok)
            });
            let snapshot = backup_summary(&state, &home.id)
                .last_run
                .as_ref()
                .and_then(|r| r.stats())
                .and_then(|s| s.snapshot_id.clone())
                .expect("the run recorded its snapshot");
            let out = restic_cmd(&variant.bin, &repo, &password)
                .args(["forget", "--no-cache", snapshot.as_str()])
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
            let shown = summary
                .last_success_at_unix
                .expect("(f) the older snapshot is still there and gives the time");
            assert_eq!(
                shown,
                remaining_snapshot_time(&variant.bin, &repo, &password),
                "(f) the time is that of the older snapshot, still in the destination"
            );
            assert_ne!(
                shown,
                datetime!(2026-12-05 10:00:00 UTC).unix_timestamp(),
                "(f) not that of the run in the history (the daemon's clock)"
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

/// The time of the only snapshot left in `repo`, as restic lists it, in Unix seconds.
fn remaining_snapshot_time(restic: &Path, repo: &Path, password: &str) -> i64 {
    let out = restic_cmd(restic, repo, password)
        .args(["snapshots", "--json", "--no-cache"])
        .output()
        .expect("run restic snapshots");
    assert!(out.status.success(), "restic snapshots");
    let listed: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).expect("snapshot list JSON");
    assert_eq!(listed.len(), 1, "one snapshot left");
    let time = listed[0]["time"].as_str().expect("snapshot time");
    OffsetDateTime::parse(time, &Rfc3339)
        .expect("RFC 3339 snapshot time")
        .unix_timestamp()
}
