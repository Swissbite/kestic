// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40a offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the order of the dialog buttons, the form layout of the pages and the switches of the
//! notifications. English and German.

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

/// The destinations «NAS» and «Spare» (no backups, so it can be removed) and the backups «Home»
/// (run once, so that History holds a run) and «Photos» on «NAS».
fn rig_with_backups(root: &Path) -> Rig {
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
    r.rig.add_destination("Spare", |_| {});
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

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// Runs `scene` against [`rig_with_backups`] for every pair of `runs`.
fn scene_with_backups(root: &Path, scene: &str, runs: &[(&str, &str)]) {
    let r = rig_with_backups(root);
    for (layout, lang) in runs {
        smoke(root, scene, layout, lang);
    }
    r.rig.daemon.stop();
}

/// AC-M6-40-11: in each dialog with two or more buttons, (a) every button of the footer has a
/// role in the button box; (b) where the platform puts the confirming button first (KDE layout)
/// it lies left of «Cancel»; (c) where it puts it last (macOS layout) it lies right of «Cancel»;
/// (d) in the assistants the footer shows «Back», the next step and «Cancel» in this order at
/// the trailing edge. English and German.
#[test]
fn ac_m6_40_11_dialog_button_order() {
    run_isolated_test(
        "ac_m6_40_11_dialog_button_order",
        "KESTIC_M6_40_11_INNER",
        |root| scene_with_backups(root, "m6-a11y-dialog-order", WIDE_EN_DE),
    );
}

/// AC-M6-40-12: in «Configure Kestic», the section Notifications shows (a) the switches
/// «Errors», «Warnings», «Overdue backups» and «Failed maintenance» under the label
/// «Notify on:», and (b) in the default size a form of two columns (label, switch). English and
/// German.
#[test]
fn ac_m6_40_12_notification_switches() {
    run_isolated_test(
        "ac_m6_40_12_notification_switches",
        "KESTIC_M6_40_12_INNER",
        |root| scene_with_backups(root, "m6-settings-notifications", WIDE_EN_DE),
    );
}

/// AC-M6-40-1 (d): the restore dialog shows the label «Where to:» next to the first option and
/// «Existing files:» next to the choice for existing files. English and German.
#[test]
fn ac_m6_40_1_restore_dialog_labels() {
    run_isolated_test(
        "ac_m6_40_1_restore_dialog_labels",
        "KESTIC_M6_40_1_RESTORE_INNER",
        |root| scene_with_backups(root, "m6-a11y-restore-form", WIDE_EN_DE),
    );
}

/// AC-M6-40-1 (a) to (c): on the edit pages of a backup the fields of the forms start at one left
/// edge, and messages stand above the form in its full width. English and German.
#[test]
fn ac_m6_40_1_edit_page_forms() {
    run_isolated_test(
        "ac_m6_40_1_edit_page_forms",
        "KESTIC_M6_40_1_EDIT_INNER",
        |root| scene_with_backups(root, "m6-forms-edit-pages", WIDE_EN_DE),
    );
}
