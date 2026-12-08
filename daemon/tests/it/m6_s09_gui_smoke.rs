// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S09 offscreen GUI smoke tests: destructive actions (AC-M6-09-1), remove-from-Kestic
//! (AC-M6-09-4), Tab focus chain (AC-M6-09-2), and Accessible.name + non-color status (AC-M6-09-3).

use crate::common;

use common::m3::{
    M3Rig, StdFakes, add_local_destination, backup_summary, latest_variant, wait_for_state,
};
use common::run_isolated_test;
use kestic_core::model::{Backup, RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::macros::datetime;

fn no_conditions() -> RunConditions {
    RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    }
}

fn run_home_once(r: &M3Rig, home: &Backup) {
    let before = backup_summary(&r.daemon.client.get_state().expect("state"), &home.id)
        .last_run
        .as_ref()
        .map(|run| run.id.clone());
    r.daemon
        .client
        .start_backup(home.id.as_str())
        .expect("start Home");
    wait_for_state(&r.daemon.client, Duration::from_secs(30), "Home ran", |s| {
        let summary = backup_summary(s, &home.id);
        summary.active_run.is_none()
            && summary
                .last_run
                .as_ref()
                .is_some_and(|run| run.status == RunStatus::Ok && Some(run.id.clone()) != before)
    });
}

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

/// AC-M6-09-1 (a), (b): Destructive MVP actions (overwrite restore, retention save with removals,
/// maintenance prune schedule) show preview/dry-run and clear consequence; cancelling changes nothing.
#[test]
fn ac_m6_09_1_destructive_actions_preview_and_cancel() {
    run_isolated_test(
        "ac_m6_09_1_destructive_actions_preview_and_cancel",
        "KESTIC_M6_09_1_INNER",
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
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
            });
            let src = root.join("src-Home");
            fs::write(src.join("file-1.txt"), "original-content").expect("write file-1");
            run_home_once(&rig, &home);
            fs::write(src.join("file-2.txt"), "second-snapshot").expect("write file-2");
            run_home_once(&rig, &home);

            // Overwrite file-1.txt locally to verify cancelled overwrite restore leaves it intact.
            fs::write(src.join("file-1.txt"), "local-modified").expect("modify file-1");

            let before_state = rig.daemon.client.get_state().expect("state before");
            let before_retention = before_state
                .backups
                .iter()
                .find(|b| b.backup.id == home.id)
                .expect("Home")
                .backup
                .retention
                .clone();
            let before_maint = before_state
                .destinations
                .iter()
                .find(|d| d.destination.id == dest.id)
                .expect("NAS")
                .destination
                .maintenance
                .clone();

            for lang in ["en", "de"] {
                smoke(root, "m6-s09-destructive", "wide", lang);
            }

            assert_eq!(
                fs::read_to_string(src.join("file-1.txt")).expect("read file-1"),
                "local-modified",
                "(b) cancelled overwrite restore must not modify target file"
            );
            let after_state = rig.daemon.client.get_state().expect("state after");
            let after_retention = after_state
                .backups
                .iter()
                .find(|b| b.backup.id == home.id)
                .expect("Home")
                .backup
                .retention
                .clone();
            let after_maint = after_state
                .destinations
                .iter()
                .find(|d| d.destination.id == dest.id)
                .expect("NAS")
                .destination
                .maintenance
                .clone();
            assert_eq!(
                after_retention, before_retention,
                "(b) cancelled retention dialog must not change retention"
            );
            assert_eq!(
                after_maint, before_maint,
                "(b) cancelled prune dialog must not change maintenance schedule"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-09-4 (a), (b), (c): Removing backup or destination from Kestic shows confirmation-only
/// dialog stating snapshots remain, cancelling keeps config, confirming removes only config.
#[test]
fn ac_m6_09_4_remove_from_kestic_keeps_repo_and_snapshots() {
    run_isolated_test(
        "ac_m6_09_4_remove_from_kestic_keeps_repo_and_snapshots",
        "KESTIC_M6_09_4_INNER",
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
            let repo_dir = root.join("repo-NAS");
            let (dest, password) = add_local_destination(
                &rig.daemon.client,
                &latest_variant().bin,
                &repo_dir,
                "NAS",
                |_| {},
            );
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
            });
            fs::write(root.join("src-Home").join("file-1.txt"), "keep-me").expect("write file-1");
            run_home_once(&rig, &home);

            smoke(root, "m6-s09-remove-config", "wide", "en");

            let state = rig.daemon.client.get_state().expect("state after removal");
            assert!(
                state.backups.is_empty(),
                "(b) backup must be removed from Kestic config"
            );
            assert!(
                state.destinations.is_empty(),
                "(b) destination must be removed from Kestic config"
            );

            // Verify repo and snapshot on disk are untouched via restic snapshots.
            let pw_file = root.join("repo-pw.txt");
            fs::write(&pw_file, format!("{password}\n")).expect("write pw");
            let out = Command::new(&latest_variant().bin)
                .args([
                    "-r",
                    repo_dir.to_str().expect("utf8"),
                    "--password-file",
                    pw_file.to_str().expect("utf8"),
                    "snapshots",
                    "--json",
                ])
                .output()
                .expect("run restic snapshots");
            assert!(
                out.status.success(),
                "(b) restic repo must remain readable after removing destination from Kestic: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("src-Home"),
                "(b) snapshot in repo must remain unchanged:\n{stdout}"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-09-2 (a), (b): Tab traverses every activatable control in visible order across every
/// MVP screen, and Enter/Space triggers controls.
#[test]
fn ac_m6_09_2_tab_chain_all_screens() {
    run_isolated_test(
        "ac_m6_09_2_tab_chain_all_screens",
        "KESTIC_M6_09_2_INNER",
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
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
            });
            let src = root.join("src-Home");
            fs::write(src.join("file-1.txt"), "one").expect("write file-1");
            run_home_once(&rig, &home);
            fs::write(src.join("file-2.txt"), "two").expect("write file-2");
            run_home_once(&rig, &home);

            smoke(root, "m6-s09-tab-chain", "wide", "en");
            rig.daemon.stop();
        },
    );
}

/// AC-M6-09-3 (a), (b): Every activatable control on every MVP screen has a non-empty
/// Accessible.name (including IconOnly buttons and ComboBoxes).
#[test]
fn ac_m6_09_3_accessible_names_all_screens() {
    run_isolated_test(
        "ac_m6_09_3_accessible_names_all_screens",
        "KESTIC_M6_09_3_INNER",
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
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
            });
            let src = root.join("src-Home");
            fs::write(src.join("file-1.txt"), "one").expect("write file-1");
            run_home_once(&rig, &home);
            fs::write(src.join("file-2.txt"), "two").expect("write file-2");
            run_home_once(&rig, &home);

            for lang in ["en", "de"] {
                smoke(root, "m6-s09-names", "wide", lang);
            }
            rig.daemon.stop();
        },
    );
}
