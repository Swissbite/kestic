// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S43 offscreen GUI smoke tests against an in-process daemon on an isolated session bus: the
//! Overview names when all data was last safe, the hint of a manual-only backup and its
//! threshold in the settings, the reasons of waiting backups and disabled buttons as text, and
//! the banner of the backups «Back Up All Now» skipped. A scan of the QML files checks that
//! tooltips also open on keyboard focus.

use crate::common;

use common::m3::{
    FakeSetup, M3Rig, StdFakes, backup_summary, latest_variant, no_run_conditions as no_conditions,
    wait_for_state,
};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{BackupId, RunStatus, Schedule};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, SmokeContext, assert_smoke_png, set_dark_theme,
};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

fn start(root: &Path, at: time::OffsetDateTime) -> M3Rig {
    M3Rig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, at, |o| {
        o.enable_scheduler = false;
    })
}

/// Starts `id` and waits until its run ended successfully.
fn back_up(rig: &M3Rig, id: &BackupId, what: &str) {
    rig.daemon
        .client
        .start_backup(id.as_str())
        .expect("start backup");
    wait_for_state(&rig.daemon.client, Duration::from_secs(30), what, |s| {
        let summary = backup_summary(s, id);
        summary.active_run.is_none()
            && summary
                .last_run
                .as_ref()
                .is_some_and(|run| run.status() == RunStatus::Ok)
    });
}

fn smoke(root: &Path, scene: &str, lang: &str, env: &[(&str, &str)]) {
    smoke_shot(root, scene, scene, lang, env);
}

fn smoke_shot(root: &Path, scene: &str, shot: &str, lang: &str, env: &[(&str, &str)]) {
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &IsolatedEnv::adopt(root),
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        "wide",
        lang,
        &format!("target/smoke-artifacts/{shot}-wide-{lang}.png"),
        &[],
        env,
    );
}

/// AC-M6-43-1: «Home» backed up at 10:00 and «Photos» at 10:30; (a) the headline of the
/// Overview names the older of the two, «All data backed up · last today 10:00» (local time).
/// English and German.
#[test]
fn ac_m6_43_1_headline_names_when_all_data_was_last_safe() {
    run_isolated_test(
        "ac_m6_43_1_headline_names_when_all_data_was_last_safe",
        "KESTIC_M6_43_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let first = datetime!(2026-12-01 10:00:00 UTC);
            let rig = start(root, first);
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| b.run_conditions = no_conditions());
            let photos = rig.add_backup_to(&dest, "Photos", |b| b.run_conditions = no_conditions());
            back_up(&rig, &home.id, "Home ran");
            rig.clock.set(datetime!(2026-12-01 10:30:00 UTC));
            back_up(&rig, &photos.id, "Photos ran");
            let oldest = first.unix_timestamp().to_string();
            for lang in ["en", "de"] {
                smoke(
                    root,
                    "m6-overview-last-safe",
                    lang,
                    &[("KESTIC_SMOKE_OLDEST_SUCCESS", &oldest)],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-43-2, AC-M6-43-5: «Manual» (manual only) was last backed up five days ago. (a) The
/// field «Manual only: hint after days» in the settings holds the default 7, and below it the
/// card shows the last backup; set to 3, (b) the daemon saves it and (c) the card reads «Not
/// backed up for 5 days», not «overdue», and the headline names nothing overdue. English and
/// German.
#[test]
fn ac_m6_43_2_manual_only_hint_on_the_card_and_its_threshold() {
    run_isolated_test(
        "ac_m6_43_2_manual_only_hint_on_the_card_and_its_threshold",
        "KESTIC_M6_43_2_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = start(root, datetime!(2026-12-01 10:00:00 UTC));
            let dest = rig.add_destination("NAS", |_| {});
            let manual = rig.add_backup_to(&dest, "Manual", |b| {
                b.run_conditions = no_conditions();
                b.schedule = Schedule::ManualOnly;
            });
            back_up(&rig, &manual.id, "Manual ran");
            rig.clock.set(datetime!(2026-12-06 10:00:00 UTC));
            for lang in ["en", "de"] {
                smoke(root, "m6-overview-manual-hint", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// The daemon on battery with «Home» (backed up), «Laptop» (waits for AC power) and «Photos»
/// (overdue, its source folder gone) on «NAS». Keep the fakes alive with the rig.
fn reasons_rig(root: &Path) -> (M3Rig, StdFakes) {
    let fakes = StdFakes::start_with(FakeSetup {
        on_battery: true,
        active_network: Some("HomeWifi"),
        known_networks: &["HomeWifi"],
        ..FakeSetup::default()
    });
    let rig = start(root, datetime!(2026-12-01 10:00:00 UTC));
    let dest = rig.add_destination("NAS", |_| {});
    let photos = rig.add_backup_to(&dest, "Photos", |b| b.run_conditions = no_conditions());
    rig.clock.set(datetime!(2026-12-04 10:00:00 UTC));
    let laptop = rig.add_backup_to(&dest, "Laptop", |_| {});
    let home = rig.add_backup_to(&dest, "Home", |b| b.run_conditions = no_conditions());
    rig.clock.set(datetime!(2026-12-04 12:05:00 UTC));
    back_up(&rig, &home.id, "Home ran");
    fs::remove_dir_all(root.join("src-Photos")).expect("remove the source of Photos");
    rig.daemon
        .client
        .check_availability(true)
        .expect("check availability");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "Photos overdue without its source, Laptop waiting for AC power",
        |s| {
            let p = backup_summary(s, &photos.id);
            p.is_overdue
                && !p.availability.available
                && backup_summary(s, &laptop.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("on_battery")
        },
    );
    (rig, fakes)
}

/// AC-M6-43-4 (a): «Laptop» waits for AC power, «Back Up Now» of «Photos» is disabled because
/// its source is gone, and «Remove Destination…» of «NAS» is disabled because it holds
/// backups; each reason is a line of text on the card and the page. English and German.
#[test]
fn ac_m6_43_4_reasons_are_text_lines() {
    run_isolated_test(
        "ac_m6_43_4_reasons_are_text_lines",
        "KESTIC_M6_43_4_INNER",
        |root| {
            let (rig, _fakes) = reasons_rig(root);
            // AC-M9-217-2 (b): renders wide EN + DE light & dark overview screenshots (`1180x740`).
            for lang in ["en", "de"] {
                smoke(root, "m6-overview-reasons", lang, &[]);
                assert_smoke_png(
                    &format!("target/smoke-artifacts/m6-overview-reasons-wide-{lang}.png"),
                    (1180, 740),
                );
            }
            let cfg_dir = IsolatedEnv::adopt(root).cfg;
            set_dark_theme(&cfg_dir, true);
            for lang in ["en", "de"] {
                smoke_shot(
                    root,
                    "m6-overview-reasons",
                    "m6-overview-reasons-dark",
                    lang,
                    &[DARK_ICON_THEME_ENV],
                );
                assert_smoke_png(
                    &format!("target/smoke-artifacts/m6-overview-reasons-dark-wide-{lang}.png"),
                    (1180, 740),
                );
            }
            set_dark_theme(&cfg_dir, false);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-43-3: of «Home», «Laptop» and «Photos» only «Home» can start; (a) «Only 1 of 3 backups
/// can start now.» stands by «Back Up All Now», and (b) after it the banner names for
/// «Laptop» and «Photos» the reason and the action that fixes it. English and German.
#[test]
fn ac_m6_43_3_start_all_names_reasons_and_fixes() {
    run_isolated_test(
        "ac_m6_43_3_start_all_names_reasons_and_fixes",
        "KESTIC_M6_43_3_INNER",
        |root| {
            let (rig, _fakes) = reasons_rig(root);
            for lang in ["en", "de"] {
                smoke(root, "m6-overview-start-all", lang, &[]);
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(30),
                    "no run active",
                    |s| s.backups.iter().all(|b| b.active_run.is_none()),
                );
            }
            rig.daemon.stop();
        },
    );
}

/// Whether the tooltip binding starting at `line` of a QML file also opens on keyboard focus,
/// or belongs to an icon-only button, which the window shows a tooltip for while it has the
/// keyboard focus.
fn opens_on_focus(lines: &[&str], line: usize) -> bool {
    let binding = lines[line];
    if binding.contains("visualFocus") || binding.contains("activeFocus") {
        return true;
    }
    let block_start = lines[..line]
        .iter()
        .rposition(|l| l.trim_end().ends_with('{'))
        .unwrap_or(0);
    lines[block_start..line]
        .iter()
        .any(|l| l.contains("display: Controls.AbstractButton.IconOnly"))
}

/// AC-M6-43-4 (b): every tooltip that opens on hover also opens on keyboard focus.
#[test]
fn ac_m6_43_4_tooltips_open_on_focus() {
    let mut hover_only = Vec::new();
    let mut hover_tooltips = 0;
    for path in files_with_ext(&workspace_root().join("gui/src"), "qml") {
        let text = fs::read_to_string(&path).expect("read QML file");
        let lines: Vec<&str> = text.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if l.contains("ToolTip.visible:") && l.contains("hovered") {
                hover_tooltips += 1;
                if !opens_on_focus(&lines, i) {
                    hover_only.push(format!("{}:{}: {}", path.display(), i + 1, l.trim()));
                }
            }
        }
    }
    assert!(hover_tooltips > 0, "the scan finds the hover tooltips");
    assert!(
        hover_only.is_empty(),
        "(b) tooltips open on hover only: {hover_only:#?}"
    );
    let shortcuts = fs::read_to_string(workspace_root().join("gui/src/window/WindowShortcuts.qml"))
        .expect("read WindowShortcuts");
    assert!(
        shortcuts.contains("objectName: \"keyboardFocusToolTip\""),
        "(b) the window shows the tooltip of an icon-only button on keyboard focus"
    );
}
