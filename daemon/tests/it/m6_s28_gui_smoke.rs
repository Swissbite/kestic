// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S28 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the retention page as one table without scrolling, the other edit pages at the default size
//! and the window size between starts.

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_core::model::{Destination, DestinationKind};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::tools::RestServerGuard;
use std::fs;
use std::path::Path;
use time::macros::datetime;

fn rig(root: &Path) -> M3Rig {
    M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |_| {},
    )
}

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    smoke_to(root, scene, layout, lang, scene, env);
}

fn smoke_to(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str, env: &[(&str, &str)]) {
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
        &format!("target/smoke-artifacts/{shot}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

/// Runs `scene` in each `(layout, lang)` against a daemon with one folder backup on a local
/// destination; the scene gets the backup's ID in `KESTIC_SMOKE_BACKUP_ID`.
fn smoke_with_backup(root: &Path, scene: &str, runs: &[(&str, &str)]) {
    let _fakes = StdFakes::start_with(FakeSetup::default());
    let rig = rig(root);
    let (dest, _) = common::m3::add_local_destination(
        &rig.daemon.client,
        &rig.variant.bin,
        &root.join("repo"),
        "Disk",
        |_| {},
    );
    let backup = common::m3::add_folder_backup(
        &rig.daemon.client,
        &root.join("Documents"),
        &dest.id,
        "Documents",
        |_| {},
    );
    for (layout, lang) in runs {
        smoke(
            root,
            scene,
            layout,
            lang,
            &[("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())],
        );
    }
    rig.daemon.stop();
}

/// AC-M6-28-1: at the default size the retention page shows (a) every rule of both kinds in its
/// viewport, in English and German, (b) as one table: a row per unit, the count rules and the
/// time rules side by side under «Count, All» and «Amount, Unit», and (c) its content is no
/// higher than the page. The C++ scene `m6-retention-table` measures the items; screenshots.
#[test]
fn ac_m6_28_1_retention_table_without_scrolling() {
    run_isolated_test(
        "ac_m6_28_1_retention_table_without_scrolling",
        "KESTIC_M6_28_1_INNER",
        |root| {
            smoke_with_backup(
                root,
                "m6-retention-table",
                &[("wide", "en"), ("wide", "de")],
            )
        },
    );
}

/// AC-M6-28-2: in the narrow window the retention page (a) stacks «By time period» below «By
/// count», each group with its own unit column, and (b) cuts no label of the table, in English
/// and German. Screenshots of the top and the end of the page. Just above the narrow break the
/// page column is narrower than the table: (b) no rule, field or label reaches past it there
/// either (scene `m6-retention-between`).
#[test]
fn ac_m6_28_2_retention_narrow_stacked() {
    run_isolated_test(
        "ac_m6_28_2_retention_narrow_stacked",
        "KESTIC_M6_28_2_INNER",
        |root| {
            smoke_with_backup(
                root,
                "m6-retention-narrow",
                &[("narrow", "en"), ("narrow", "de")],
            );
        },
    );
}

/// AC-M6-28-2 (b) just above the narrow break (35 grid units + 2 px), in English and German.
#[test]
fn ac_m6_28_2_retention_just_above_the_break() {
    run_isolated_test(
        "ac_m6_28_2_retention_just_above_the_break",
        "KESTIC_M6_28_2_BETWEEN_INNER",
        |root| {
            smoke_with_backup(
                root,
                "m6-retention-between",
                &[("wide", "en"), ("wide", "de")],
            );
        },
    );
}

/// AC-M6-28-3: with every rule switched on, Tab walks the retention table (a) row by row and
/// left to right in the wide window, and group by group in the narrow one.
#[test]
fn ac_m6_28_3_retention_tab_order() {
    run_isolated_test(
        "ac_m6_28_3_retention_tab_order",
        "KESTIC_M6_28_3_INNER",
        |root| {
            smoke_with_backup(
                root,
                "m6-retention-tab",
                &[("wide", "en"), ("narrow", "en")],
            )
        },
    );
}

/// AC-M6-28-4: three starts of the window against one state folder. The first starts (d) at the
/// default size without a file and (a) writes the size and position it is given to
/// `$XDG_STATE_HOME/kestic/window.toml`; the second starts (b) at that size and (c) position
/// (the offscreen platform lets windows place themselves; Wayland is the unit test in core);
/// after the test writes a size below the minimum, and after it writes a file that does not
/// parse, the window starts (d) at the default size.
#[test]
fn ac_m6_28_4_window_size_remembered() {
    run_isolated_test(
        "ac_m6_28_4_window_size_remembered",
        "KESTIC_M6_28_4_INNER",
        |root| {
            let rig = rig(root);
            let file = root.join("state").join("kestic").join("window.toml");
            smoke_to(
                root,
                "m6-window-size",
                "wide",
                "en",
                "m6-window-size-first",
                &[("KESTIC_SMOKE_WINDOW_STEP", "first")],
            );
            let saved = fs::read_to_string(&file).expect("(a) window.toml in the state folder");
            assert!(
                saved.contains("width = 1000") && saved.contains("height = 800"),
                "(a) the saved size: {saved}"
            );
            smoke_to(
                root,
                "m6-window-size",
                "wide",
                "en",
                "m6-window-size-second",
                &[("KESTIC_SMOKE_WINDOW_STEP", "second")],
            );
            fs::write(&file, "width = 200\nheight = 150\n").expect("write small size");
            smoke_to(
                root,
                "m6-window-size",
                "wide",
                "en",
                "m6-window-size-small",
                &[("KESTIC_SMOKE_WINDOW_STEP", "unusable")],
            );
            fs::write(&file, "width = \"wide\"\n").expect("write unreadable file");
            smoke_to(
                root,
                "m6-window-size",
                "wide",
                "en",
                "m6-window-size-unreadable",
                &[("KESTIC_SMOKE_WINDOW_STEP", "unusable")],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-28-5: at the default size the schedule page (every frequency) and the run-conditions
/// page of a backup on a REST destination (network conditions and two known networks) show (a)
/// all their fields without scrolling, in English and German; the exclude rules (a growing list)
/// get a screenshot only.
#[test]
fn ac_m6_28_5_edit_pages_without_scrolling() {
    run_isolated_test(
        "ac_m6_28_5_edit_pages_without_scrolling",
        "KESTIC_M6_28_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi", "OfficeWifi"],
                ..FakeSetup::default()
            });
            let rig = rig(root);
            let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
            let dest = Destination::new(
                "Network Vault",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: None,
                },
            )
            .expect("rest destination");
            common::m3::connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &server, &dest);
            let backup = common::m3::add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |_| {},
            );
            for lang in ["en", "de"] {
                smoke(
                    root,
                    "m6-edit-pages-height",
                    "wide",
                    lang,
                    &[("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())],
                );
            }
            rig.daemon.stop();
        },
    );
}
