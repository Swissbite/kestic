// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S43: a manual-only backup is never overdue and never notified (`AC-M6-43-2`); the hint
//! threshold is saved by `UpdateSettings` and read at the next start (`AC-M6-43-5`).

use crate::common;

use common::m3::{
    M3DaemonOpts, StdFakes, backup_summary, daemon_paths, latest_variant, notifications_for,
    seed_local_destination, settle, spawn_m3_daemon, wait_for_notifications,
};
use common::run_isolated_test;
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, load_optional_config, save_config};
use kestic_core::model::{Backup, NotificationSettings, Run, Schedule, Source, TimeOfDay};
use kestic_core::run::history::RunHistory;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;
use time::{Duration as TimeDuration, OffsetDateTime};

const NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

struct Seeded {
    manual: Backup,
    daily: Backup,
}

/// Writes «Manual» (manual only) and «Daily» (daily 12:00), both last backed up ten days ago.
fn seed(root: &Path, sub: &str) -> Seeded {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let (dest, _password) =
        seed_local_destination(root, &latest_variant().bin, "Seeded", &repo_dir);
    let mut manual =
        Backup::new("Manual", Source::folder(&src_dir), dest.id.clone()).expect("manual");
    manual.schedule = Schedule::ManualOnly;
    let mut daily = Backup::new("Daily", Source::folder(&src_dir), dest.id.clone()).expect("daily");
    daily.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    let mut cfg = AppConfig::default();
    cfg.destinations.push(dest);
    cfg.backups.extend([manual.clone(), daily.clone()]);
    save_config(&cfg_path, &cfg).expect("save config");

    let ten_days_ago = NOW - TimeDuration::days(10);
    let mut history = RunHistory::open(&state_dir).expect("open history");
    for backup in [&manual, &daily] {
        let clock = FakeClock::new(ten_days_ago);
        let mut run = Run::new_backup(&clock, backup).expect("run");
        clock.advance(Duration::from_secs(60));
        run.finish_ok(&clock, Some(0)).expect("ok");
        history.upsert_run(&run, &[]).expect("seed run");
        let mut state = history
            .get_backup_runtime_state(&backup.id)
            .expect("runtime state");
        state.baseline_at = Some(ten_days_ago);
        history
            .upsert_backup_runtime_state(&backup.id, &state)
            .expect("seed baseline");
    }
    Seeded { manual, daily }
}

/// AC-M6-43-2: a manual-only backup last saved ten days ago is not overdue (a), not counted in
/// the overall status (b) and gets no overdue notification (c), while a daily backup with the
/// same history does (control).
#[test]
fn ac_m6_43_2_manual_only_not_overdue_no_notification() {
    run_isolated_test(
        "ac_m6_43_2_manual_only_not_overdue_no_notification",
        "KESTIC_M6_43_2_INNER",
        |root| {
            // On battery: no seeded backup starts.
            let fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let sub = variant.sub("M6S43N");
            let seeded = seed(root, &sub);
            let clock = Arc::new(FakeClock::new(NOW));
            let bus = variant.bus_name("M6S43N");
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::new(&sub, &bus, &variant.bin, Arc::clone(&clock) as _),
            );
            wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(10));
            clock.set(NOW + TimeDuration::hours(2));
            settle();
            let state = daemon.client.get_state().expect("GetState");
            assert!(
                !backup_summary(&state, &seeded.manual.id).is_overdue,
                "(a) manual-only backup is not overdue"
            );
            assert!(
                backup_summary(&state, &seeded.daily.id).is_overdue,
                "control: daily backup with the same history is overdue"
            );
            assert_eq!(
                state.overall.overdue_count, 1,
                "(b) only the daily backup counts as overdue"
            );
            let notices = notifications_for(&fakes.notif, "BackupOverdue");
            assert_eq!(
                notices.len(),
                1,
                "(c) one overdue notification in total: {notices:?}"
            );
            assert!(
                notices[0].summary.starts_with("Daily"),
                "(c) the only overdue notification is the daily backup's: {notices:?}"
            );
            daemon.stop();
        },
    );
}

/// AC-M6-43-5: `UpdateSettings` saves the hint threshold in `config.toml` (a) and the daemon
/// reports it again after a restart (b).
#[test]
fn ac_m6_43_5_update_settings_persists_threshold() {
    run_isolated_test(
        "ac_m6_43_5_update_settings_persists_threshold",
        "KESTIC_M6_43_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let sub = variant.sub("M6S43T");
            seed(root, &sub);
            let (cfg_path, _) = daemon_paths(root, &sub);
            let bus = variant.bus_name("M6S43T");
            let start = || {
                spawn_m3_daemon(
                    root,
                    M3DaemonOpts::new(&sub, &bus, &variant.bin, Arc::new(FakeClock::new(NOW)) as _),
                )
            };
            let daemon = start();
            let before = daemon.client.get_state().expect("GetState");
            assert_eq!(
                before.config.manual_only_hint_days, 7,
                "default threshold before the change"
            );
            daemon
                .client
                .update_settings(2, 3, &NotificationSettings::default())
                .expect("UpdateSettings");
            daemon.stop();
            let saved = load_optional_config(&cfg_path)
                .expect("load config")
                .expect("config file");
            assert_eq!(
                saved.manual_only_hint_days, 3,
                "(a) threshold saved in config.toml"
            );
            let daemon = start();
            let after = daemon.client.get_state().expect("GetState");
            assert_eq!(
                after.config.manual_only_hint_days, 3,
                "(b) threshold read again after a restart"
            );
            daemon.stop();
        },
    );
}
