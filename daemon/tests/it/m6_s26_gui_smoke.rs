// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S26 offscreen GUI smoke tests against an in-process daemon on an isolated session bus: the
//! keys of the main window (Ctrl+Q and Ctrl+W, Alt+1 … Alt+5, Alt+Left, F2, Ctrl+F) and the
//! menus that open at their button, card or row.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

/// The daemon of a test with the destination «NAS» and the backups «Home» and «Photos»; «Home»
/// excludes the two folders of `excluded_folders`, one per line.
struct Keys {
    rig: M3Rig,
    _fakes: StdFakes,
    excluded_folders: String,
}

/// Starts the daemon of a test; with `run_home`, «Home» runs once, which leaves a run in the
/// history and a snapshot to restore from.
fn keys_rig(root: &Path, run_home: bool) -> Keys {
    let fakes = StdFakes::start();
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    let dest = rig.add_destination("NAS", |_| {});
    let excluded: Vec<String> = ["cache", "trash"]
        .iter()
        .map(|name| {
            let dir = root.join("src-Home").join(name);
            fs::create_dir_all(&dir).expect("mkdir excluded folder");
            dir.to_string_lossy().into_owned()
        })
        .collect();
    let no_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
    let home = rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_conditions.clone();
        b.excludes.folders = excluded.clone();
    });
    rig.add_backup_to(&dest, "Photos", |b| b.run_conditions = no_conditions);
    if run_home {
        rig.daemon
            .client
            .start_backup(home.id.as_str())
            .expect("start Home");
        wait_for_state(
            &rig.daemon.client,
            Duration::from_secs(30),
            "Home ran",
            |s| {
                let summary = backup_summary(s, &home.id);
                summary.active_run.is_none()
                    && summary
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
            },
        );
    }
    Keys {
        rig,
        _fakes: fakes,
        excluded_folders: excluded.join("\n"),
    }
}

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, layout, lang, &[], env);
}

/// AC-M6-26-1: Ctrl+Q and Ctrl+W in the main window (a) close the GUI: exactly one enabled
/// shortcut reacts to each key (also counting Kirigami's standard Quit and Close keys, which are
/// Ctrl+Q and Ctrl+W on the desktop), and the scene presses the key and fails unless the GUI
/// process ends by itself within 5 s (the smoke run must end with 0); (b) the daemon keeps
/// running: its D-Bus name stays owned and it still answers.
#[test]
fn ac_m6_26_1_ctrl_q_and_ctrl_w_close_only_the_gui() {
    run_isolated_test(
        "ac_m6_26_1_ctrl_q_and_ctrl_w_close_only_the_gui",
        "KESTIC_M6_26_1_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for key in ["q", "w"] {
                smoke(
                    root,
                    "m6-keys-close",
                    "wide",
                    "en",
                    &[("KESTIC_SMOKE_CLOSE_KEY", key)],
                );
                let client = &keys.rig.daemon.client;
                assert!(
                    client.is_bus_owned().expect("ask the bus for the name"),
                    "(b) Ctrl+{key} ended the daemon: its D-Bus name is free"
                );
                let state = client.get_state();
                assert!(
                    state.is_ok(),
                    "(b) the daemon no longer answers after Ctrl+{key}: {state:?}"
                );
            }
            keys.rig.daemon.stop();
        },
    );
}

/// Consolidated keyboard navigation, back, and F2 rename suite on one shared daemon:
/// - AC-M6-26-2 (a), (b): Alt+5 … Alt+1 select the n-th tab button in wide and narrow windows.
/// - AC-M6-26-3 (a), (b): Alt+Left leaves a subpage like «Back» and does nothing on top pages.
/// - AC-M6-26-4 (a): F2 on the detail of «Photos» opens the rename dialog for «Photos».
/// - AC-M6-26-7 (a): F2 on the focused «Photos» row opens the rename dialog for «Photos».
///
/// Wide/EN and Narrow/DE.
#[test]
fn ac_m6_26_2_3_4_7_navigation_back_and_f2_rename() {
    run_isolated_test(
        "ac_m6_26_2_3_4_7_navigation_back_and_f2_rename",
        "KESTIC_M6_26_2_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                smoke(root, "m6-keys-nav-back-rename", layout, lang, &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}

/// Consolidated menus and Ctrl+F suite on one shared daemon with a snapshot:
/// - AC-M6-26-5 (a)–(d): menus open at their button/card/row with icon-only tooltips and entries.
/// - AC-M6-26-6 (a), (b): exactly one enabled shortcut reacts to Ctrl+F where a search field is
///   shown and focuses it.
///
/// Wide/DE and Narrow/EN.
#[test]
fn ac_m6_26_5_6_menus_and_ctrl_f() {
    run_isolated_test(
        "ac_m6_26_5_6_menus_and_ctrl_f",
        "KESTIC_M6_26_5_INNER",
        |root| {
            let keys = keys_rig(root, true);
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                smoke(
                    root,
                    "m6-keys-menus-and-find",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_EXCLUDED_FOLDERS", &keys.excluded_folders)],
                );
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M7-702-2 (a)–(c): Ctrl+R (`StandardKey.Refresh`) and F5 refresh `RestoreSnapshotsPage`,
/// `RunDetailPage`, and trigger `appBackend.checkAvailability(true)` on other pages.
#[test]
fn ac_m7_702_2_ctrl_r_and_f5_refresh() {
    run_isolated_test(
        "ac_m7_702_2_ctrl_r_and_f5_refresh",
        "KESTIC_M7_702_2_INNER",
        |root| {
            let keys = keys_rig(root, true);
            smoke(root, "m6-keys-refresh", "wide", "en", &[]);
            keys.rig.daemon.stop();
        },
    );
}
