// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S41 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! what a screen reader gets from the window. Names that contain the visible text, status and
//! date in rows, the status at the default focus of a detail, focus in dialogs, Escape on every
//! popup, choices as state, the restore dialog by keyboard, unique names, field errors and
//! announcements of state changes. The scenes read Qt's accessibility interface, the source of
//! what AT-SPI exports.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{RunConditions, RunStatus};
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

fn no_conditions() -> RunConditions {
    RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    }
}

/// The daemon with the destination «NAS» and the backups «Home» (seven files, run once, so that
/// History holds a run and «Restore» a snapshot) and «Photos».
fn backups_rig(root: &Path) -> Rig {
    let r = start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_conditions();
    });
    let src = root.join("src-Home");
    for i in 1..=6 {
        fs::write(src.join(format!("file-{i}.txt")), "kestic").expect("write source file");
    }
    r.rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = no_conditions();
    });
    r.rig
        .daemon
        .client
        .start_backup(home.id.as_str())
        .expect("start Home");
    wait_for_state(
        &r.rig.daemon.client,
        Duration::from_secs(30),
        "Home ran",
        |s| {
            let summary = backup_summary(s, &home.id);
            summary.active_run.is_none()
                && summary
                    .last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == RunStatus::Ok)
        },
    );
    r
}

/// [`backups_rig`] plus «Broken» on the destination «Damaged», whose repository lost its keys
/// (its runs fail), and «Gone», whose source folder is missing (its start is refused).
fn announce_rig(root: &Path) -> Rig {
    let r = backups_rig(root);
    let damaged = r.rig.add_destination("Damaged", |_| {});
    r.rig.add_backup_to(&damaged, "Broken", |b| {
        b.run_conditions = no_conditions();
    });
    let keys = root.join("repo-Damaged").join("keys");
    fs::remove_dir_all(&keys).expect("remove the keys of «Damaged»");
    fs::create_dir(&keys).expect("empty keys folder");
    add_gone(&r, root);
    r
}

/// Adds «Gone» on «NAS», whose source folder is missing: it cannot run.
fn add_gone(r: &Rig, root: &Path) {
    let nas = r
        .rig
        .daemon
        .client
        .get_state()
        .expect("state")
        .destinations
        .into_iter()
        .find(|d| d.destination.name == "NAS")
        .expect("NAS")
        .destination;
    r.rig.add_backup_to(&nas, "Gone", |b| {
        b.run_conditions = no_conditions();
    });
    fs::remove_dir_all(root.join("src-Gone")).expect("remove the source of «Gone»");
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

/// Runs `scene` against [`backups_rig`] for every pair of `runs`.
fn scene_with_backups(root: &Path, scene: &str, runs: &[(&str, &str)]) {
    let r = backups_rig(root);
    for (layout, lang) in runs {
        smoke(root, scene, layout, lang);
    }
    r.rig.daemon.stop();
}

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// AC-M6-41-1: on every screen (the tabs, the backup detail with each editor, the destination
/// detail with its pages, the run detail, the restore pages, the settings, «About» and the first
/// steps of both assistants), (a) the accessible name of each control contains its visible text;
/// (b) the rows of the backup and destination detail that open a subpage and the start-date
/// button of the schedule carry their effect as accessible description. English and German.
#[test]
fn ac_m6_41_1_names_contain_visible_text() {
    run_isolated_test(
        "ac_m6_41_1_names_contain_visible_text",
        "KESTIC_M6_41_1_INNER",
        |root| scene_with_backups(root, "m6-a11y-names", WIDE_EN_DE),
    );
}

/// AC-M6-41-2: the backup cards of the Overview and the rows of Backups, Destinations, History
/// and the snapshots of a backup (a) carry their status as text in name or description; (b) the
/// emblem on the tabs Backups and Destinations is named «needs attention»; (c) the snapshot and
/// run rows contain their date with the day. English and German.
#[test]
fn ac_m6_41_2_rows_expose_status_and_date() {
    run_isolated_test(
        "ac_m6_41_2_rows_expose_status_and_date",
        "KESTIC_M6_41_2_INNER",
        |root| {
            let r = backups_rig(root);
            // A destination that cannot be reached gives the tab its emblem.
            r.rig.add_destination("Offline", |_| {});
            fs::remove_dir_all(root.join("repo-Offline")).expect("remove «Offline»");
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-a11y-rows", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-41-3: on the detail of a backup (one that can run and «Gone», which cannot, so that its
/// main action is off), a destination and a run, (a) the element that gets the focus when the
/// page opens carries the status of the page as accessible description. English and German.
#[test]
fn ac_m6_41_3_detail_default_focus_has_status() {
    run_isolated_test(
        "ac_m6_41_3_detail_default_focus_has_status",
        "KESTIC_M6_41_3_INNER",
        |root| {
            let r = backups_rig(root);
            add_gone(&r, root);
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-a11y-detail-focus", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-41-4: for each dialog and each step of both assistants, (a) an element inside has the
/// focus once it opened; (b) on a prompt that removes or discards something it is «Cancel»;
/// (c) closing returns the focus to the control that opened it; (d) the progress of the
/// assistant is named «Step n of m». English and German.
#[test]
fn ac_m6_41_4_dialog_focus() {
    run_isolated_test("ac_m6_41_4_dialog_focus", "KESTIC_M6_41_4_INNER", |root| {
        let r = backups_rig(root);
        // Only a destination without backups can be removed.
        r.rig.add_destination("Spare", |_| {});
        for (layout, lang) in WIDE_EN_DE {
            smoke(root, "m6-a11y-dialogs", layout, lang);
        }
        r.rig.daemon.stop();
    });
}

/// AC-M6-41-5: for every popup that `handleGlobalEscape` does not name (the menus of the cards,
/// rows and pages, the selection list of «Restore», the open list of a combo box and the dialogs
/// of the pages), (a) Escape closes only that popup, the top one, and leaves the page and any
/// popup below it open; (b) each of them is checked. English.
#[test]
fn ac_m6_41_5_escape_closes_topmost_popup() {
    run_isolated_test(
        "ac_m6_41_5_escape_closes_topmost_popup",
        "KESTIC_M6_41_5_INNER",
        |root| scene_with_backups(root, "m6-a11y-escape", &[("wide", "en")]),
    );
}

/// AC-M6-41-6: the cards of the destination types, the options of the assistants and editors,
/// the chips of «Restore» and the selected rows of the lists (a) expose the choice as state
/// (checkable and checked, or selected), not only as colour. English.
#[test]
fn ac_m6_41_6_choice_is_state() {
    run_isolated_test(
        "ac_m6_41_6_choice_is_state",
        "KESTIC_M6_41_6_INNER",
        |root| scene_with_backups(root, "m6-a11y-choices", &[("wide", "en")]),
    );
}

/// AC-M6-41-7: the restore dialog of two selected files, worked by keyboard: (a) the current row
/// of the preview list and of the list «Selection» shows a focus ring; (b) a row is named by its
/// path and described by its result and size; (c) the options «New folder» and «Original
/// location» and the confirm button describe folder, reason and consequence. Screenshot.
/// English and German.
#[test]
fn ac_m6_41_7_restore_dialog_keyboard() {
    run_isolated_test(
        "ac_m6_41_7_restore_dialog_keyboard",
        "KESTIC_M6_41_7_INNER",
        |root| scene_with_backups(root, "m6-a11y-restore", WIDE_EN_DE),
    );
}

/// AC-M6-41-8: for every combination of pages the wide window shows (each tab with its detail
/// and the pages opened from it), (a) no name of an enabled control appears twice; (b) each
/// filter field is named for what it filters. English and German.
#[test]
fn ac_m6_41_8_unique_names() {
    run_isolated_test("ac_m6_41_8_unique_names", "KESTIC_M6_41_8_INNER", |root| {
        scene_with_backups(root, "m6-a11y-unique", WIDE_EN_DE);
    });
}

/// AC-M6-41-9: the details of «Add Destination» and the source and schedule editors with invalid
/// fields: (a) each error text is the accessible description of its field; (b) Enter, which
/// chooses «Next» or «Save», moves the focus to the first invalid field while the button stays
/// locked. English and German.
#[test]
fn ac_m6_41_9_field_errors() {
    run_isolated_test("ac_m6_41_9_field_errors", "KESTIC_M6_41_9_INNER", |root| {
        scene_with_backups(root, "m6-a11y-field-errors", WIDE_EN_DE);
    });
}

/// AC-M6-41-10: a run that starts and ends, a run that fails and a start of «Back Up Now» that is
/// refused (a) are each announced through `Accessible.announce`, captured by a test handler of
/// Qt's accessibility updates; (b) the refused start also shows on the page, not only as a
/// passing notification. English and German.
#[test]
fn ac_m6_41_10_state_changes_are_announced() {
    run_isolated_test(
        "ac_m6_41_10_state_changes_are_announced",
        "KESTIC_M6_41_10_INNER",
        |root| {
            let r = announce_rig(root);
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-a11y-announce", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}
