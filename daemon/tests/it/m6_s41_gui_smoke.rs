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

use common::m3::{
    M3Rig, StdFakes, backup_summary, latest_variant, no_run_conditions as no_conditions,
    wait_for_state,
};
use common::run_isolated_test;
use kestic_core::model::RunStatus;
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

fn smoke_artifact(root: &Path, scene: &str, layout: &str, lang: &str) {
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

fn smoke_ephemeral(root: &Path, scene: &str, layout: &str, lang: &str) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral(scene, layout, lang, &[]);
}

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// Consolidated M6-S41 page-level screen-reader checks on one shared `backups_rig`:
/// - AC-M6-41-1 (a), (b): accessible name contains visible text; rows/buttons describe effect.
/// - AC-M6-41-6 (a): cards, options, chips and list rows expose choice as state.
/// - AC-M6-41-8 (a), (b): unique accessible names per screen; filter fields named for target.
#[test]
fn ac_m6_41_1_6_8_names_choices_and_unique() {
    run_isolated_test(
        "ac_m6_41_1_6_8_names_choices_and_unique",
        "KESTIC_M6_41_1_INNER",
        |root| {
            let r = backups_rig(root);
            // AC-M6-41-1 and AC-M6-41-8 (EN/DE) in one combined Qt flow.
            for (layout, lang) in WIDE_EN_DE {
                smoke_ephemeral(root, "m6-a11y-pages-suite", layout, lang);
            }
            // AC-M6-41-6 (EN): choice exposed as state.
            smoke_ephemeral(root, "m6-a11y-choices", "wide", "en");
            r.rig.daemon.stop();
        },
    );
}

/// Consolidated M6-S41 dialog, popup, restore keyboard and field-error checks on one shared
/// `backups_rig`:
/// - AC-M6-41-4 (a)–(d): dialog & assistant focus, «Cancel» default on destructive prompts,
///   focus return, and «Step n of m» progress naming.
/// - AC-M6-41-5 (a), (b): Escape closes only the topmost popup.
/// - AC-M6-41-7 (a)–(c): restore dialog keyboard navigation and focus ring (screenshots EN/DE).
/// - AC-M6-41-9 (a), (b): field error text as accessible description; Enter focuses first invalid.
#[test]
fn ac_m6_41_4_5_7_9_dialogs_escape_restore_and_errors() {
    run_isolated_test(
        "ac_m6_41_4_5_7_9_dialogs_escape_restore_and_errors",
        "KESTIC_M6_41_4_INNER",
        |root| {
            let r = backups_rig(root);
            // AC-M6-41-5 (EN): Escape closes topmost popup.
            smoke_ephemeral(root, "m6-a11y-escape", "wide", "en");
            // AC-M6-41-7 (EN/DE): restore dialog keyboard flow (keeps spec screenshots).
            for (layout, lang) in WIDE_EN_DE {
                smoke_artifact(root, "m6-a11y-restore", layout, lang);
            }
            smoke_ephemeral(root, "m6-a11y-restore", "narrow", "de");
            // AC-M6-41-9 (EN/DE): field error descriptions and Enter focus movement.
            for (layout, lang) in WIDE_EN_DE {
                smoke_ephemeral(root, "m6-a11y-field-errors", layout, lang);
            }
            // AC-M6-41-4 (EN/DE): add «Spare» (no backups, removable) and verify dialog focus.
            r.rig.add_destination("Spare", |_| {});
            for (layout, lang) in WIDE_EN_DE {
                smoke_ephemeral(root, "m6-a11y-dialogs", layout, lang);
            }
            smoke_ephemeral(root, "m6-a11y-dialogs", "narrow", "de");
            r.rig.daemon.stop();
        },
    );
}

/// Consolidated M6-S41 status exposure, default detail focus and live announcements on one shared
/// `backups_rig` grown step by step:
/// - AC-M6-41-2 (a)–(c): cards and rows expose status and date; tab emblem named «needs attention».
/// - AC-M6-41-3 (a): default focus on backup, destination and run details describes page status.
/// - AC-M6-41-10 (a), (b): start/end, failure and refused start are announced and shown on page.
#[test]
fn ac_m6_41_2_3_10_status_focus_and_announcements() {
    run_isolated_test(
        "ac_m6_41_2_3_10_status_focus_and_announcements",
        "KESTIC_M6_41_2_INNER",
        |root| {
            let r = backups_rig(root);
            // AC-M6-41-2 (EN/DE): unreachable «Offline» gives the Destinations tab its emblem.
            r.rig.add_destination("Offline", |_| {});
            fs::remove_dir_all(root.join("repo-Offline")).expect("remove «Offline»");
            for (layout, lang) in WIDE_EN_DE {
                smoke_ephemeral(root, "m6-a11y-rows", layout, lang);
            }
            // AC-M6-41-3 (EN/DE): add «Gone» (missing source) for disabled main-action focus.
            add_gone(&r, root);
            for (layout, lang) in WIDE_EN_DE {
                smoke_ephemeral(root, "m6-a11y-detail-focus", layout, lang);
            }
            // AC-M6-41-10 (EN/DE): add «Damaged»/«Broken» (missing keys) for failure announcement.
            let damaged = r.rig.add_destination("Damaged", |_| {});
            r.rig.add_backup_to(&damaged, "Broken", |b| {
                b.run_conditions = no_conditions();
            });
            let keys = root.join("repo-Damaged").join("keys");
            fs::remove_dir_all(&keys).expect("remove the keys of «Damaged»");
            fs::create_dir(&keys).expect("empty keys folder");
            for (layout, lang) in WIDE_EN_DE {
                smoke_ephemeral(root, "m6-a11y-announce", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}
