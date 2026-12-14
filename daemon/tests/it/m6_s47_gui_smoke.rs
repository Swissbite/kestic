// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S47 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the checkbox «Only this file system», the notice of the path test and the mount points in the
//! preview. English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{RunConditions, RunStatus};
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
fn rig_with_backups(root: &Path, one_file_system: bool) -> (Rig, PathBuf) {
    let r = start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_conditions();
        b.excludes.one_file_system = one_file_system;
    });
    let src = home.source.path.clone();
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
    (r, src)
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

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// Runs `scene` against [`rig_with_backups`] for every pair of `runs`.
fn scene_with_backups(root: &Path, scene: &str, runs: &[(&str, &str)]) {
    let (r, source) = rig_with_backups(root, true);
    let source = source.to_string_lossy().into_owned();
    for (layout, lang) in runs {
        smoke(
            root,
            scene,
            layout,
            lang,
            &[("KESTIC_SMOKE_SOURCE", source.as_str())],
        );
    }
    r.rig.daemon.stop();
}

/// AC-M6-47-1 (a), AC-M6-47-3 (a): the excludes page shows «Only this file system» with its help
/// line, and a path test names the options it does not look at. English and German.
#[test]
fn ac_m6_47_1_checkbox_and_path_test_notice() {
    run_isolated_test(
        "ac_m6_47_1_checkbox_and_path_test_notice",
        "KESTIC_M6_47_1_INNER",
        |root| {
            let (r, _) = rig_with_backups(root, false);
            // The path test belongs to the expert part of the page.
            r.rig
                .daemon
                .client
                .set_expert_mode(true)
                .expect("SetExpertMode");
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-forms-one-file-system", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-47-2 (a): the preview lists the mount points below the source and whether each is
/// backed up. English and German.
#[test]
fn ac_m6_47_2_preview_lists_mount_points() {
    run_isolated_test(
        "ac_m6_47_2_preview_lists_mount_points",
        "KESTIC_M6_47_2_INNER",
        |root| scene_with_backups(root, "m6-forms-preview-mounts", WIDE_EN_DE),
    );
}

/// AC-M6-47b-3 (a)(b): the wizard summary names mounts below the source as not backed up with a
/// fixed mountinfo, and shows no such line when there are none.
#[test]
fn ac_m6_47b_3_wizard_summary_names_excluded_mounts() {
    run_isolated_test(
        "ac_m6_47b_3_wizard_summary_names_excluded_mounts",
        "KESTIC_M6_47B_3_INNER",
        |root| {
            let fakes = StdFakes::start();
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: String::new(),
                device_uuids: HashMap::new(),
                empty_dirs: HashMap::new(),
            }));
            let mounts_for_rig = Arc::clone(&mounts);
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                move |o| {
                    o.enable_scheduler = false;
                    o.mount_inspector = Some(mounts_for_rig);
                },
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
                b.excludes.one_file_system = true;
            });
            let source = home.source.path.clone();
            fs::write(source.join("file-1.txt"), "kestic").expect("write source file");
            let real_source = fs::canonicalize(&source).expect("canonical source");
            let nas_str = real_source.join("NAS").to_string_lossy().into_owned();
            let source_str = source.to_string_lossy().into_owned();

            // (a) With a mount below the source on another device, the wizard summary names it.
            mounts.update(|st| {
                st.mountinfo = format!(
                    "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
                     35 20 8:17 / {nas_str} rw,relatime shared:2 - fuse.sshfs nas:/share rw\n"
                );
            });
            for (layout, lang) in &[("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                smoke(
                    root,
                    "m6-forms-wizard-mounts",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_SOURCE", source_str.as_str()),
                        ("KESTIC_SMOKE_EXPECT_MOUNT", "NAS"),
                    ],
                );
            }

            // (b) With no mount below the source, no such line is shown.
            mounts.update(|st| {
                st.mountinfo =
                    "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n".to_string();
            });
            smoke(
                root,
                "m6-forms-wizard-mounts",
                "wide",
                "en",
                &[
                    ("KESTIC_SMOKE_SOURCE", source_str.as_str()),
                    ("KESTIC_SMOKE_EXPECT_MOUNT", ""),
                ],
            );

            rig.daemon.stop();
            drop(fakes);
        },
    );
}
