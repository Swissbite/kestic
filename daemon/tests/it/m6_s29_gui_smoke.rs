// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S29 offscreen GUI smoke tests against an in-process daemon on an isolated session bus: the
//! retention timeline on the retention page (the example) and in its preview (the destination's
//! snapshots), in Breeze light and dark.

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_core::model::Backup;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{DARK_ICON_THEME_ENV, IsolatedEnv, set_dark_theme};
use std::path::Path;
use std::process::Command;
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

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str, backup: &Backup) {
    let dark = shot.contains("-dark");
    let iso = IsolatedEnv::adopt(root);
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
        &[
            ("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str()),
            if dark {
                DARK_ICON_THEME_ENV
            } else {
                ("KESTIC_SMOKE_ICON_THEME", "")
            },
        ],
    );
}

/// Breeze Dark for the next runs of the window (`dark`), or the default Breeze light.
fn set_dark(root: &Path, dark: bool) {
    set_dark_theme(&IsolatedEnv::adopt(root).cfg, dark);
}

/// AC-M6-29-1 (b), AC-M6-29-4, AC-M6-29-5: the retention page of a backup with the standard
/// rules shows the timeline of one backup a day over two years. The C++ scene
/// `m6-timeline-example` checks (AC-M6-29-4) the compressed axis with «now» at the right edge, a
/// lane per rule with the colour and tick height of its unit, the bands, the top lane with every
/// snapshot and the details on keyboard focus and hover; (AC-M6-29-5) the sentence below the
/// chart, «Show as List…» and that the chart is no part of the accessibility tree;
/// (AC-M6-29-1 (b)) that switching rules on and off changes lanes and sentence. Screenshots in
/// Breeze light and dark, English and German.
#[test]
fn ac_m6_29_4_timeline_example() {
    run_isolated_test(
        "ac_m6_29_4_timeline_example",
        "KESTIC_M6_29_4_INNER",
        |root| {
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
            // AC-M9-217-2 (b): renders wide EN + DE light & dark retention timeline screenshots (`1180x740`).
            for (dark, lang) in [(false, "en"), (false, "de"), (true, "en"), (true, "de")] {
                set_dark(root, dark);
                let shot = if dark {
                    "m6-timeline-example-dark"
                } else {
                    "m6-timeline-example"
                };
                smoke(root, "m6-timeline-example", "wide", lang, shot, &backup);
            }
            set_dark(root, false);
            smoke(
                root,
                "m6-timeline-example",
                "narrow",
                "de",
                "m6-timeline-example",
                &backup,
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-29-4 (b): the retention page with eight rules, among them «7 daily» and «daily within
/// 14d». The C++ scene `m6-timeline-units` checks that the unit gives each lane its colour and
/// tick height and the kind its band (filled by time period, outlined by count, without gaps),
/// the order of the lanes, the sample of the band before every lane name and the help text.
/// Screenshots in Breeze light and dark, wide and narrow, English and German.
#[test]
fn ac_m6_29_4_b_timeline_units() {
    run_isolated_test(
        "ac_m6_29_4_b_timeline_units",
        "KESTIC_M6_29_4_B_INNER",
        |root| {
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
            for (dark, layout, lang) in [
                (false, "wide", "en"),
                (false, "wide", "de"),
                (true, "wide", "en"),
                (true, "wide", "de"),
                (false, "narrow", "de"),
                (true, "narrow", "en"),
            ] {
                set_dark(root, dark);
                let shot = if dark {
                    "m6-timeline-units-dark"
                } else {
                    "m6-timeline-units"
                };
                smoke(root, "m6-timeline-units", layout, lang, shot, &backup);
            }
            set_dark(root, false);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-29-3: a backup with backdated snapshots on its destination; the retention page switches
/// weekly and monthly off and opens «Preview…». The C++ scene `m6-timeline-preview` checks (a)
/// that the preview shows the same timeline from `forget --dry-run --json`: every removed
/// snapshot dashed, every kept one solid with restic's reasons, the sentence naming the removed
/// ones, and (b) that nothing was saved. Screenshots light and dark.
#[test]
fn ac_m6_29_3_timeline_preview() {
    run_isolated_test(
        "ac_m6_29_3_timeline_preview",
        "KESTIC_M6_29_3_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = rig(root);
            let repo = root.join("repo");
            let (dest, password) = common::m3::add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &repo,
                "Disk",
                |_| {},
            );
            let src = root.join("Documents");
            let backup = common::m3::add_folder_backup(
                &rig.daemon.client,
                &src,
                &dest.id,
                "Documents",
                |_| {},
            );
            let times = [
                "2026-12-01 09:00:00",
                "2026-11-30 12:00:00",
                "2026-11-29 12:00:00",
                "2026-11-27 12:00:00",
                "2026-11-22 12:00:00",
                "2026-11-15 12:00:00",
                "2026-10-31 12:00:00",
                "2026-09-30 12:00:00",
                "2026-06-30 12:00:00",
                "2025-12-31 12:00:00",
            ];
            for time in times {
                let out = Command::new(&rig.variant.bin)
                    .arg("-r")
                    .arg(&repo)
                    .args(["backup", "--quiet", "--no-cache", "--time", time, "--tag"])
                    .arg(backup.tag())
                    .arg(&src)
                    .env("RESTIC_PASSWORD", &password)
                    .env("TZ", "UTC")
                    .output()
                    .expect("spawn restic backup");
                assert!(
                    out.status.success(),
                    "restic backup --time {time}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            for (dark, lang) in [(false, "en"), (false, "de"), (true, "en")] {
                set_dark(root, dark);
                let shot = if dark {
                    "m6-timeline-preview-dark"
                } else {
                    "m6-timeline-preview"
                };
                smoke(root, "m6-timeline-preview", "wide", lang, shot, &backup);
            }
            set_dark(root, false);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-29-6: a 2-hourly backup with `keep_within_hourly: 24h` shows 12 hourly ticks and the
/// updated schedule-aware sentence on `BackupRetentionPage` in EN and DE.
#[test]
fn ac_m6_29_6_hourly_timeline() {
    run_isolated_test(
        "ac_m6_29_6_hourly_timeline",
        "KESTIC_M6_29_6_INNER",
        |root| {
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
                |b| {
                    b.schedule = kestic_core::model::Schedule::EveryNHours { interval_hours: 2 };
                    b.retention = kestic_core::model::RetentionPolicy {
                        keep_within_hourly: Some(
                            kestic_core::model::ResticDuration::parse("24h").expect("24h"),
                        ),
                        ..kestic_core::model::RetentionPolicy::empty()
                    };
                },
            );
            for lang in ["en", "de"] {
                smoke(
                    root,
                    "m6-timeline-hourly",
                    "wide",
                    lang,
                    "m6-timeline-hourly",
                    &backup,
                );
            }
            rig.daemon.stop();
        },
    );
}
