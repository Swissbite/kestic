// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S39 offscreen GUI smoke tests against an in-process daemon on an isolated session bus: the
//! page actions in the header of each column (wide) or in the footer (narrow), ☰ in the
//! breadcrumb row, «Back Up Now» once on the backup detail and the file list of «Restore».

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

/// The daemon with the destination «NAS» and the backups «Home» (seven files, run once, so that
/// History holds a run and «Restore» a snapshot), «Photos» and one with a name longer than the
/// breadcrumb row of the narrow window.
fn backups_rig(root: &Path) -> Rig {
    let r = start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let no_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_conditions.clone();
    });
    let src = root.join("src-Home");
    for i in 1..=6 {
        fs::write(src.join(format!("file-{i}.txt")), "kestic").expect("write source file");
    }
    r.rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = no_conditions.clone();
    });
    r.rig
        .add_backup_to(&dest, "Documents of the whole family archive", |b| {
            b.run_conditions = no_conditions;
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

/// AC-M6-39-1: in the wide window, on Overview, Backups (list and detail), the detail with the
/// source editor beside it, Destinations, History, Restore (list and snapshots) and the
/// snapshots with a snapshot open, every page with visible actions shows (a) them in a header
/// bar at the top of its column, spanning the column, right-aligned, each with its text beside
/// the icon; (b) no column shows an action bar below it; (c) a page without visible actions
/// (the lists, the Overview without backups) shows no bar. English and German.
#[test]
fn ac_m6_39_1_actions_in_the_column_header() {
    run_isolated_test(
        "ac_m6_39_1_actions_in_the_column_header",
        "KESTIC_M6_39_1_INNER",
        |root| {
            let empty = start(root);
            for lang in ["en", "de"] {
                smoke(root, "m6-header-empty", "wide", lang);
            }
            empty.rig.daemon.stop();
            let r = backups_rig(root);
            for lang in ["en", "de"] {
                smoke(root, "m6-header-wide", "wide", lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-39-2: in the narrow window, on Overview, the detail of «Home», its snapshots and the
/// retention of the backup with the long name, (a) the actions of the page are in the footer at
/// the bottom of the page, above the tab bar, not in its header; (b) from the second level on ☰
/// sits at the right end of the breadcrumb row, in one row with the crumbs and inside the window
/// also beside a long name, with no row of its own; on the Overview, which has no breadcrumb, it
/// stands alone in the one row above the page. English and German.
#[test]
fn ac_m6_39_2_footer_and_menu_when_narrow() {
    run_isolated_test(
        "ac_m6_39_2_footer_and_menu_when_narrow",
        "KESTIC_M6_39_2_INNER",
        |root| {
            let r = backups_rig(root);
            for lang in ["en", "de"] {
                smoke(root, "m6-header-narrow", "narrow", lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-39-3: the detail of «Home» opened from the Overview shows (a) «Back Up Now» exactly
/// once in the window, as the page action, and (b) opens with the focus on it. Wide and narrow.
#[test]
fn ac_m6_39_3_back_up_now_once_and_default_focus() {
    run_isolated_test(
        "ac_m6_39_3_back_up_now_once_and_default_focus",
        "KESTIC_M6_39_3_INNER",
        |root| {
            let r = backups_rig(root);
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                smoke(root, "m6-header-backup-now", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-39-4: in the narrow window, a snapshot of «Home» open in «Restore» with its files
/// selected (the selection bar shows): (a) the file list takes the whole height between the
/// header and the footer of its column and shows more than two whole rows. English and German.
#[test]
fn ac_m6_39_4_file_list_takes_the_free_height() {
    run_isolated_test(
        "ac_m6_39_4_file_list_takes_the_free_height",
        "KESTIC_M6_39_4_INNER",
        |root| {
            let r = backups_rig(root);
            for lang in ["en", "de"] {
                smoke(root, "m6-header-browse", "narrow", lang);
            }
            r.rig.daemon.stop();
        },
    );
}
