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
    .run_with_env(
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        &[],
        env,
    );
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

/// AC-M6-26-2: Alt+5 … Alt+1 each select (a) the n-th tab button of the tab bar as it is shown,
/// its tab and page; (b) in the wide window and in the narrow one.
#[test]
fn ac_m6_26_2_alt_digits_select_the_navigation_entry() {
    run_isolated_test(
        "ac_m6_26_2_alt_digits_select_the_navigation_entry",
        "KESTIC_M6_26_2_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for (layout, lang) in [("wide", "en"), ("narrow", "en"), ("wide", "de")] {
                smoke(root, "m6-keys-nav", layout, lang, &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M6-26-3: on a subpage (the full configuration of «Home») Alt+Left (a) leaves the same page
/// and depth as a click on «Back»; (b) on the top page of «Backups», where «Back» is not shown,
/// it changes neither the pages, the tab nor the focus. Wide and narrow.
#[test]
fn ac_m6_26_3_alt_left_goes_back() {
    run_isolated_test(
        "ac_m6_26_3_alt_left_goes_back",
        "KESTIC_M6_26_3_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for layout in ["wide", "narrow"] {
                smoke(root, "m6-keys-back", layout, "en", &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M6-26-4: F2 with the focus on the detail of «Photos» opens (a) the rename dialog for
/// «Photos», the same dialog that ⋮ «Rename…» of that detail opens. Wide and narrow.
#[test]
fn ac_m6_26_4_f2_renames_on_the_backup_detail() {
    run_isolated_test(
        "ac_m6_26_4_f2_renames_on_the_backup_detail",
        "KESTIC_M6_26_4_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for layout in ["wide", "narrow"] {
                smoke(root, "m6-keys-rename-detail", layout, "en", &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M6-26-5: (a) «Pause Schedules…», «Pause…», the page's ⋮, ☰ and the ⋮ of a card open their
/// menu at the button (click and Enter), Menu key and Shift+F10 at the focused card or row;
/// (b) the card's ⋮ has its name as text, an icon only, a tooltip under the pointer and with the
/// keyboard focus, the role of a menu button; the page's ⋮ a name, the role and the tooltip with
/// the keyboard focus; (c) Menu key and Shift+F10 open the menu of a focused card, snapshot row
/// and row of «Backups» (the entries of ⋮ in the detail; its «Rename…» renames that backup);
/// (d) the remove buttons of the excluded folders name them as text, show an icon only and a
/// tooltip, with the keyboard focus at the focused one. Wide and narrow, English and German.
#[test]
fn ac_m6_26_5_menus_open_at_their_button() {
    run_isolated_test(
        "ac_m6_26_5_menus_open_at_their_button",
        "KESTIC_M6_26_5_INNER",
        |root| {
            let keys = keys_rig(root, true);
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                smoke(
                    root,
                    "m6-keys-menus",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_EXCLUDED_FOLDERS", &keys.excluded_folders)],
                );
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M6-26-6: on «Overview», in «History» (the list, the run detail on «Result» and on «Log»)
/// and in «Restore» (the backup list, the snapshots, a snapshot open for browsing), wide and
/// narrow: (a) exactly one enabled shortcut reacts to Ctrl+F where a search field is shown, none
/// elsewhere; (b) Ctrl+F focuses the search field of the page with the focus, else that of the
/// frontmost column; the empty search field still shows Ctrl+F under the pointer.
#[test]
fn ac_m6_26_6_one_target_for_ctrl_f() {
    run_isolated_test(
        "ac_m6_26_6_one_target_for_ctrl_f",
        "KESTIC_M6_26_6_INNER",
        |root| {
            let keys = keys_rig(root, true);
            for layout in ["wide", "narrow"] {
                smoke(root, "m6-keys-find", layout, "en", &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M6-26-7: in «Backups», with the focus moved by the arrow key to the row of «Photos» (wide,
/// the detail beside it still shows «Home»), F2 opens (a) the rename dialog for «Photos». Wide
/// and narrow.
#[test]
fn ac_m6_26_7_f2_renames_the_focused_row() {
    run_isolated_test(
        "ac_m6_26_7_f2_renames_the_focused_row",
        "KESTIC_M6_26_7_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for layout in ["wide", "narrow"] {
                smoke(root, "m6-keys-rename-row", layout, "en", &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}
