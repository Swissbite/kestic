// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S50 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the snapshots a run detail names, the header of the page to browse a snapshot and «Copy
//! Snapshot ID». English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{KeepCount, RetentionPolicy, Run, RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

/// The daemon of a test.
struct Rig {
    rig: M3Rig,
    _fakes: StdFakes,
}

fn start(root: &Path) -> Rig {
    let fakes = StdFakes::start();
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    Rig { rig, _fakes: fakes }
}

/// Starts a backup run and waits until it has ended.
fn run_to_end(r: &Rig, backup_id: &str) -> Run {
    let client = &r.rig.daemon.client;
    let run_id = client.start_backup(backup_id).expect("StartBackup");
    let state = wait_for_state(client, Duration::from_secs(30), "run ended", |s| {
        s.recent_runs.iter().any(|run| {
            run.id().as_str() == run_id
                && matches!(
                    run.status(),
                    RunStatus::Ok | RunStatus::Warning | RunStatus::Error
                )
        })
    });
    state
        .recent_runs
        .into_iter()
        .find(|run| run.id().as_str() == run_id)
        .expect("ended run")
}

/// The backup «Docs» on «NAS» that keeps its last snapshot only, run twice: the second run
/// creates a snapshot and removes the first. Returns the second run and the removed snapshot ID.
fn two_runs(r: &Rig) -> (Run, String) {
    let dest = r.rig.add_destination("NAS", |_| {});
    let backup = r.rig.add_backup_to(&dest, "Docs", |b| {
        b.run_conditions = RunConditions {
            require_ac_power: false,
            require_network: false,
            ..RunConditions::default()
        };
        b.retention = RetentionPolicy {
            keep_last: Some(KeepCount::Count(1)),
            ..RetentionPolicy::empty()
        };
    });
    let first = run_to_end(r, backup.id.as_str());
    assert_eq!(first.status(), RunStatus::Ok, "first run {first:?}");
    let removed = first
        .stats()
        .as_ref()
        .and_then(|s| s.snapshot_id.as_ref())
        .map(|id| id.as_str().to_owned())
        .expect("first snapshot ID");
    fs::write(backup.source.path.join("second.txt"), "second").expect("change source");
    let second = run_to_end(r, backup.id.as_str());
    assert_eq!(second.status(), RunStatus::Ok, "second run {second:?}");
    (second, removed)
}

fn smoke(root: &Path, scene: &str, lang: &str, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, "wide", lang, &[], env);
}

/// Consolidated M6-S50 smoke flow on one shared daemon and backup setup:
/// - AC-M6-50-1 (a), (b), (c): the run detail of a backup run with retention names the created
///   snapshot, the removed one, and the start time of each command; the daemon records the
///   snapshot ID and `forget` arguments.
/// - AC-M6-50-2 (a), (b): the browse page opens with the snapshot header (date, size, duration,
///   host; ID and tags only in expert mode).
/// - AC-M6-50-3 (a): «Copy Snapshot ID» in the snapshot menu puts the full ID on the clipboard.
///
/// English and German.
#[test]
fn ac_m6_50_1_2_3_snapshots_detail_header_and_copy() {
    run_isolated_test(
        "ac_m6_50_1_2_3_snapshots_detail_header_and_copy",
        "KESTIC_M6_50_1_INNER",
        |root| {
            let r = start(root);
            let (run, removed) = two_runs(&r);
            let created = run
                .stats()
                .as_ref()
                .and_then(|s| s.snapshot_id.clone())
                .expect("second snapshot ID");
            let detail = r
                .rig
                .daemon
                .client
                .get_run_detail(run.id().as_str())
                .expect("GetRunDetail");
            let forgot: Vec<&String> = detail
                .run
                .commands()
                .iter()
                .filter(|c| !c.args.iter().any(|a| a == "--dry-run"))
                .flat_map(|c| c.args.iter())
                .filter(|a| a.len() == 64 && a.bytes().all(|b| b.is_ascii_hexdigit()))
                .collect();
            assert_eq!(
                forgot,
                vec![&removed],
                "AC-M6-50-1 (b) `forget` names the first snapshot"
            );
            assert_ne!(
                created.as_str(),
                removed.as_str(),
                "AC-M6-50-1 (a) a new snapshot"
            );

            // AC-M6-50-2 (a) without expert mode: ID and tags remain hidden.
            smoke(
                root,
                "m6-forms-browse-header",
                "en",
                &[("KESTIC_SMOKE_EXPERT_OFF", "1")],
            );

            // Enable expert mode once and verify AC-M6-50-1, -2, -3 in EN and DE.
            r.rig
                .daemon
                .client
                .set_expert_mode(true)
                .expect("SetExpertMode");
            for lang in ["en", "de"] {
                smoke(
                    root,
                    "m6-forms-s50-snapshots",
                    lang,
                    &[
                        ("KESTIC_SMOKE_RUN_ID", run.id().as_str()),
                        ("KESTIC_SMOKE_SNAPSHOT_ID", created.as_str()),
                        ("KESTIC_SMOKE_REMOVED_ID", removed.as_str()),
                    ],
                );
            }
            r.rig.daemon.stop();
        },
    );
}

/// Issue #662: At 432 px narrow width (EN & DE), every command card, its right border, and its
/// Copy button in RunDetailPage -> Commands tab fit inside the viewport with zero clipping.
#[test]
fn issue_662_run_detail_commands_narrow_no_clipping() {
    run_isolated_test(
        "issue_662_run_detail_commands_narrow_no_clipping",
        "KESTIC_ISSUE_662_INNER",
        |root| {
            let r = start(root);
            let (run, _removed) = two_runs(&r);
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let bin = common::find_kestic_binary();
            let ctx = kestic_test_support::gui::SmokeContext {
                kestic_bin: &bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for lang in ["en", "de"] {
                ctx.run_with_env(
                    "m6-forms-run-detail-commands-narrow",
                    "narrow",
                    lang,
                    &format!(
                        "target/smoke-artifacts/issue-662-run-detail-commands-narrow-{lang}.png"
                    ),
                    &[],
                    &[("KESTIC_SMOKE_RUN_ID", run.id().as_str())],
                );
            }
            r.rig.daemon.stop();
        },
    );
}
