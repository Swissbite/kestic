// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S64 (#384) offscreen GUI smoke tests: non-blocking hint when hourly retention rules meet
//! a less-than-hourly schedule on `BackupRetentionPage` and `BackupScheduleEditPage`.

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_core::model::{Backup, KeepCount, RetentionPolicy, Schedule};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::IsolatedEnv;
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

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str, backup: &Backup) {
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
        &[("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())],
    );
}

/// Issue #384 (M6-S64): BackupRetentionPage shows a non-blocking hint when an hourly retention
/// rule is active and the backup runs less than hourly (DE and EN, wide and narrow), and hides it
/// when the schedule is EveryNHours(1).
#[test]
fn m6_s64_retention_hourly_hint() {
    run_isolated_test(
        "m6_s64_retention_hourly_hint",
        "KESTIC_M6_64_RETENTION_INNER",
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
            for (layout, lang) in [
                ("wide", "de"),
                ("wide", "en"),
                ("narrow", "de"),
                ("narrow", "en"),
            ] {
                smoke(
                    root,
                    "m6-s64-retention-hourly-hint",
                    layout,
                    lang,
                    "m6-s64-retention-hint",
                    &backup,
                );
            }

            let hourly_backup = common::m3::add_folder_backup(
                &rig.daemon.client,
                &root.join("HourlyDocs"),
                &dest.id,
                "HourlyDocs",
                |b| {
                    b.schedule = Schedule::EveryNHours { interval_hours: 1 };
                    b.retention = RetentionPolicy {
                        keep_hourly: Some(KeepCount::Count(24)),
                        ..RetentionPolicy::standard()
                    };
                },
            );
            smoke(
                root,
                "m6-s64-retention-hourly-ok",
                "wide",
                "en",
                "m6-s64-retention-hourly-ok",
                &hourly_backup,
            );
        },
    );
}

/// Issue #384 (M6-S64): BackupScheduleEditPage shows a non-blocking counterpart hint when changing
/// a backup with hourly retention to a less-than-hourly schedule (DE and EN, wide and narrow),
/// and keeps it hidden when no hourly retention rule is configured.
#[test]
fn m6_s64_schedule_hourly_hint() {
    run_isolated_test(
        "m6_s64_schedule_hourly_hint",
        "KESTIC_M6_64_SCHEDULE_INNER",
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
                    b.schedule = Schedule::EveryNHours { interval_hours: 1 };
                    b.retention = RetentionPolicy {
                        keep_hourly: Some(KeepCount::Count(24)),
                        ..RetentionPolicy::standard()
                    };
                },
            );
            for (layout, lang) in [
                ("wide", "de"),
                ("wide", "en"),
                ("narrow", "de"),
                ("narrow", "en"),
            ] {
                smoke(
                    root,
                    "m6-s64-schedule-hourly-hint",
                    layout,
                    lang,
                    "m6-s64-schedule-hint",
                    &backup,
                );
            }

            let standard_backup = common::m3::add_folder_backup(
                &rig.daemon.client,
                &root.join("StandardDocs"),
                &dest.id,
                "StandardDocs",
                |_| {},
            );
            smoke(
                root,
                "m6-s64-schedule-non-hourly-retention",
                "wide",
                "en",
                "m6-s64-schedule-non-hourly-retention",
                &standard_backup,
            );
        },
    );
}
