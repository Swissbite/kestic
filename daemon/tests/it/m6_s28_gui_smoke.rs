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

/// Consolidated M6-S28 retention and edit-page layout suite on one shared REST daemon:
/// - AC-M6-28-1 (a)–(c): at default size the retention page shows every rule of both kinds in its
///   viewport as one table without scrolling (screenshots DE/EN).
/// - AC-M6-28-2 (a), (b): in the narrow window and just above the narrow break the retention page
///   stacks groups and cuts no label (EN/DE).
/// - AC-M6-28-3 (a): with every rule switched on, Tab walks row by row in wide and group by group
///   in narrow.
/// - AC-M6-28-5 (a): schedule and run-conditions edit pages fit without scrolling (screenshots of
///   each page, DE/EN).
#[test]
fn ac_m6_28_1_2_3_5_retention_and_edit_pages_layout() {
    run_isolated_test(
        "ac_m6_28_1_2_3_5_retention_and_edit_pages_layout",
        "KESTIC_M6_28_1_INNER",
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
            let env = [("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())];

            // AC-M6-28-1 (wide table + screenshots DE/EN) + AC-M6-28-2 (b) just above break +
            // AC-M6-28-3 (a) wide tab order.
            for lang in ["en", "de"] {
                smoke_to(
                    root,
                    "m6-retention-wide-suite",
                    "wide",
                    lang,
                    "m6-retention-table",
                    &env,
                );
            }
            // AC-M6-28-2 (a), (b) narrow stacked (EN/DE) + AC-M6-28-3 (a) narrow tab order.
            for lang in ["en", "de"] {
                smoke_ephemeral(root, "m6-retention-narrow-suite", "narrow", lang, &env);
            }
            // AC-M6-28-5 (a) schedule, run-conditions and excludes edit pages (DE/EN screenshots).
            for lang in ["en", "de"] {
                smoke_to(
                    root,
                    "m6-edit-pages-height",
                    "wide",
                    lang,
                    "m6-edit-pages-height",
                    &env,
                );
            }
            rig.daemon.stop();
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
            smoke_ephemeral(
                root,
                "m6-window-size",
                "wide",
                "en",
                &[("KESTIC_SMOKE_WINDOW_STEP", "first")],
            );
            let saved = fs::read_to_string(&file).expect("(a) window.toml in the state folder");
            assert!(
                saved.contains("width = 1000") && saved.contains("height = 800"),
                "(a) the saved size: {saved}"
            );
            smoke_ephemeral(
                root,
                "m6-window-size",
                "wide",
                "en",
                &[("KESTIC_SMOKE_WINDOW_STEP", "second")],
            );
            fs::write(&file, "width = 200\nheight = 150\n").expect("write small size");
            smoke_ephemeral(
                root,
                "m6-window-size",
                "wide",
                "en",
                &[("KESTIC_SMOKE_WINDOW_STEP", "unusable")],
            );
            fs::write(&file, "width = \"wide\"\n").expect("write unreadable file");
            smoke_ephemeral(
                root,
                "m6-window-size",
                "wide",
                "en",
                &[("KESTIC_SMOKE_WINDOW_STEP", "unusable")],
            );
            rig.daemon.stop();
        },
    );
}

/// #659: At narrow window width (~432 px, German and English, both with and without a vertical
/// scrollbar), `BackupExcludesEditPage` keeps its content width and all controls (header + add
/// button, excluded folder rows + remove buttons, size-limit SpinBox + ComboBox, marker-file
/// field, path-tester field + button) strictly inside the viewport with zero right-edge clipping.
#[test]
fn backup_excludes_narrow_no_horizontal_overflow() {
    run_isolated_test(
        "backup_excludes_narrow_no_horizontal_overflow",
        "KESTIC_659_EXCLUDES_NARROW_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = rig(root);
            rig.daemon
                .client
                .set_expert_mode(true)
                .expect("enable expert mode");
            let (dest, _pw) = common::m3::add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Local Vault",
                |_| {},
            );
            let backup = common::m3::add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |b| {
                    b.excludes.folders = vec![
                        "node_modules".to_owned(),
                        "/home/user/Documents/projects/very-long-excluded-folder-name-for-narrow-elide-check/build".to_owned(),
                    ];
                    b.excludes.exclude_larger_than = Some("100M".to_owned());
                    b.excludes.exclude_if_present = vec![".nobackup".to_owned()];
                    let long_token =
                        "unbroken_exclude_directory_token_0123456789_abcdefghijklmnopqrstuvwxyz_long";
                    b.excludes.lines = vec![
                        "*.tmp".to_owned(),
                        long_token.to_owned(),
                        format!("!{long_token}/keep"),
                    ];
                },
            );
            let env = [("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())];
            for lang in ["de", "en"] {
                smoke_to(
                    root,
                    "m6-edit-pages-excludes-narrow",
                    "narrow",
                    lang,
                    "m6-excludes-narrow",
                    &env,
                );
            }
            rig.daemon.stop();
        },
    );
}
