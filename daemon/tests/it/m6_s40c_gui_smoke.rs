// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40c offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! empty states, the attention emblem of a tab and the side gaps of the assistant's footer and the
//! filter bar of «History». English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{Backup, RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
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

fn no_conditions(b: &mut Backup) {
    b.run_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
}

/// Waits until the last run of `backup` ended with `status`.
fn wait_for_run_end(r: &Rig, backup: &Backup, status: RunStatus) {
    wait_for_state(
        &r.rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &backup.id);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == status)
        },
    );
}

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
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
        env,
    );
}

fn smoke_ephemeral(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, layout, lang, &[], env);
}

/// AC-M6-40-5 & AC-M6-40-6 (a) on one shared daemon:
/// - AC-M6-40-6 (a): every `-symbolic` icon name of the GUI exists in the icon theme.
/// - AC-M6-40-5: (a) «History» without runs shows «No runs yet»; (b) «History» with a filter
///   without hits shows «No matching runs» and «Reset Filter»; (c) empty snapshot list shows
///   «Back Up Now» locked while running; (d) empty «Destinations» names every destination type.
///   Screenshots per state, English and German.
#[test]
fn ac_m6_40_5_6a_empty_states_and_symbolic_icons() {
    run_isolated_test(
        "ac_m6_40_5_6a_empty_states_and_symbolic_icons",
        "KESTIC_M6_40_5_INNER",
        |root| {
            let r = start(root);
            let names: Vec<String> = symbolic_icon_names().into_iter().collect();
            smoke_ephemeral(
                root,
                "m6-forms-icon-names",
                "wide",
                "en",
                &[("KESTIC_SMOKE_ICON_NAMES", names.join(",").as_str())],
            );
            for lang in ["en", "de"] {
                smoke(root, "m6-forms-empty-start", "wide", lang, &[]);
            }
            let dest = r.rig.add_destination("NAS", |_| {});
            // «Back Up Now» starts a run, so each language gets a backup that has not run.
            let home = r.rig.add_backup_to(&dest, "Home", no_conditions);
            let work = r.rig.add_backup_to(&dest, "Work", no_conditions);
            for (lang, backup) in [("en", &home), ("de", &work)] {
                // The held run stays active, so the scene sees «Back Up Now» locked during the run.
                r.rig.wrapper.hold("backup");
                smoke(
                    root,
                    "m6-forms-empty-snapshots",
                    "wide",
                    lang,
                    &[("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())],
                );
                r.rig.wrapper.release("backup");
                wait_for_run_end(&r, backup, RunStatus::Ok);
            }
            for lang in ["en", "de"] {
                smoke(root, "m6-forms-empty-filter", "wide", lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-40-6 (b), (c): (b) the attention emblem of the tab «Backups» (after a failed run) sits
/// on the tab's icon;
/// (c) the footer of the assistant and the filter bar of «History» keep
/// `Kirigami.Units.largeSpacing` to the window's edge. Wide and narrow, English and German.
#[test]
fn ac_m6_40_6_emblem_and_margins() {
    run_isolated_test(
        "ac_m6_40_6_emblem_and_margins",
        "KESTIC_M6_40_6_INNER",
        |root| {
            let r = start(root);
            let dest = r.rig.add_destination("NAS", |_| {});
            let home = r.rig.add_backup_to(&dest, "Home", no_conditions);
            // Without its keys the repository refuses the password: the run fails and «Backups»
            // needs attention.
            fs::remove_dir_all(root.join("repo-NAS").join("keys")).expect("remove the keys");
            r.rig
                .daemon
                .client
                .start_backup(home.id.as_str())
                .expect("start backup");
            wait_for_run_end(&r, &home, RunStatus::Error);
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                smoke(root, "m6-forms-emblem-margins", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// Every icon name literal ending in `-symbolic` in the QML and in the GUI's Rust sources.
fn symbolic_icon_names() -> BTreeSet<String> {
    let root = workspace_root().join("gui/src");
    let mut names = BTreeSet::new();
    for ext in ["qml", "rs"] {
        for path in files_with_ext(&root, ext) {
            let text = fs::read_to_string(&path).expect("read a GUI source");
            for literal in text.split('"').skip(1).step_by(2) {
                let is_name = literal
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if is_name && literal.ends_with("-symbolic") {
                    names.insert(literal.to_string());
                }
            }
        }
    }
    names
}
