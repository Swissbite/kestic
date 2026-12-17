// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #547 offscreen GUI smoke test: opt-in untagged retention controls on
//! `DestinationMaintenancePage` and guided `ForeignCleanupDialog` on `DestinationDetailPage`
//! across EN/DE and wide/narrow layouts.

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant};
use common::{find_kestic_binary, run_isolated_test};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use std::process::Command;
use time::macros::datetime;

#[test]
fn m8_s547_destination_untagged_and_foreign_cleanup() {
    run_isolated_test(
        "m8_s547_destination_untagged_and_foreign_cleanup",
        "KESTIC_M8_547_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let _fakes = StdFakes::start();
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-14 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let fx = rig.add_backup("Home", |_| {});

                // Seed 2 foreign backup snapshots `kestic:foraaaaa` (exercises plural i18np).
                let foreign_src = sub_root.join("foreign-src");
                fs::create_dir_all(&foreign_src).unwrap();
                for (fname, content) in [("f1.txt", b"foreign1"), ("f2.txt", b"foreign2")] {
                    fs::write(foreign_src.join(fname), content).unwrap();
                    let out = Command::new(&variant.bin)
                        .env("RESTIC_REPOSITORY", &fx.repo_dir)
                        .env("RESTIC_PASSWORD", &fx.password)
                        .args([
                            "backup",
                            foreign_src.to_str().unwrap(),
                            "--host",
                            "other-laptop",
                            "--tag",
                            "kestic:foraaaaa",
                        ])
                        .output()
                        .unwrap();
                    assert!(out.status.success());
                }

                // Seed a foreign snapshot with HTML markup in --host (V-06 PlainText regression).
                let out_evil = Command::new(&variant.bin)
                    .env("RESTIC_REPOSITORY", &fx.repo_dir)
                    .env("RESTIC_PASSWORD", &fx.password)
                    .args([
                        "backup",
                        foreign_src.to_str().unwrap(),
                        "--host",
                        "<b>evil&amp;host</b>",
                        "--tag",
                        "kestic:forbbbbb",
                    ])
                    .output()
                    .unwrap();
                assert!(out_evil.status.success());

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s547-cleanup";
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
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
                rig.daemon.stop();
            }
        },
    );
}
