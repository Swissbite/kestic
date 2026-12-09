// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S42: the last successful run per backup in `GetState` (`AC-M6-42-1`) and in the overdue
//! notification (`AC-M6-42-2`). Config and history are seeded before the daemon starts.

use crate::common;

use common::m3::{
    M3DaemonOpts, StdFakes, backup_summary, daemon_paths, latest_variant, notifications_for,
    seed_local_destination, settle, spawn_m3_daemon, wait_for_notifications,
};
use common::run_isolated_test;
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{Backup, Destination, Run, RunStatus, Schedule, Source, TimeOfDay};
use kestic_core::run::history::RunHistory;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;
use time::{Duration as TimeDuration, OffsetDateTime};

/// 2026-12-01 14:00 Europe/Zurich.
const NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

fn days_ago(days: i64) -> OffsetDateTime {
    NOW - TimeDuration::days(days)
}

/// A finished run made by `make` at `started`, ended one minute later with `status`.
fn finished_run(
    started: OffsetDateTime,
    status: RunStatus,
    make: impl FnOnce(&FakeClock) -> Run,
) -> Run {
    let clock = FakeClock::new(started);
    let mut run = make(&clock);
    clock.advance(Duration::from_secs(60));
    match status {
        RunStatus::Ok => run.finish_ok(&clock, Some(0)).expect("ok"),
        RunStatus::Warning => run.finish_warning(&clock, Some(3), None).expect("warning"),
        RunStatus::Error => run.finish_error(&clock, Some(1), None).expect("error"),
        RunStatus::Cancelled => run.finish_cancelled(&clock, None).expect("cancelled"),
        RunStatus::Interrupted => run
            .finish_interrupted(&clock, None, None)
            .expect("interrupted"),
        RunStatus::Pending => run
            .defer_to_pending(&clock, kestic_core::model::PendingReason::Queued, None)
            .expect("pending"),
        RunStatus::Running => {}
    }
    run
}

fn backup_run(backup: &Backup, started: OffsetDateTime, status: RunStatus) -> Run {
    finished_run(started, status, |c| {
        Run::new_backup(c, backup).expect("backup run")
    })
}

struct Seeded {
    docs: Backup,
    photos: Backup,
    /// End of the newest Ok or Warning backup run of `docs`.
    docs_last_success: OffsetDateTime,
}

/// Writes `config.toml` with the backups «Docs» and «Photos» (daily 12:00) on one local
/// destination, and their runs in `history.db`.
fn seed(root: &Path, sub: &str) -> Seeded {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let (dest, _password) =
        seed_local_destination(root, &latest_variant().bin, "Seeded", &repo_dir);
    let daily = |name: &str, dest: &Destination| {
        let mut backup = Backup::new(name, Source::folder(&src_dir), dest.id.clone()).expect("bk");
        backup.schedule = Schedule::Daily {
            time: TimeOfDay::NOON,
        };
        backup
    };
    let docs = daily("Docs", &dest);
    let photos = daily("Photos", &dest);
    let other = daily("Other", &dest);
    let mut cfg = AppConfig::default();
    cfg.destinations.push(dest.clone());
    cfg.backups
        .extend([docs.clone(), photos.clone(), other.clone()]);
    save_config(&cfg_path, &cfg).expect("save config");

    // Ends exactly 3 days before `NOW`.
    let warning_start = days_ago(3) - TimeDuration::minutes(1);
    let runs = vec![
        backup_run(&docs, days_ago(6), RunStatus::Ok),
        // A warning counts: its snapshot was made.
        backup_run(&docs, warning_start, RunStatus::Warning),
        backup_run(&docs, days_ago(2), RunStatus::Error),
        backup_run(
            &docs,
            days_ago(2) + TimeDuration::hours(1),
            RunStatus::Cancelled,
        ),
        backup_run(
            &docs,
            days_ago(2) + TimeDuration::hours(2),
            RunStatus::Interrupted,
        ),
        finished_run(days_ago(1), RunStatus::Ok, |c| {
            Run::new_restore(c, dest.id.clone(), Some(docs.id.clone())).expect("restore run")
        }),
        finished_run(days_ago(1) + TimeDuration::hours(1), RunStatus::Ok, |c| {
            Run::new_maintenance(c, dest.id.clone()).expect("maintenance run")
        }),
        backup_run(&other, days_ago(1) + TimeDuration::hours(2), RunStatus::Ok),
        backup_run(&photos, days_ago(2), RunStatus::Error),
    ];
    let mut history = RunHistory::open(&state_dir).expect("open history");
    for run in &runs {
        history.upsert_run(run, &[]).expect("seed run");
    }
    for backup in [&docs, &photos] {
        let mut state = history
            .get_backup_runtime_state(&backup.id)
            .expect("runtime state");
        state.baseline_at = Some(days_ago(6));
        history
            .upsert_backup_runtime_state(&backup.id, &state)
            .expect("seed baseline");
    }
    Seeded {
        docs,
        photos,
        docs_last_success: warning_start + TimeDuration::minutes(1),
    }
}

/// AC-M6-42-1: `GetState` carries the end of the last Ok or Warning backup run per backup (a),
/// read again from the history after a daemon restart (b).
#[test]
fn ac_m6_42_1_last_success_in_get_state_survives_restart() {
    run_isolated_test(
        "ac_m6_42_1_last_success_in_get_state_survives_restart",
        "KESTIC_M6_42_1_INNER",
        |root| {
            // On battery: no seeded backup starts, the history stays as seeded.
            let _fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let sub = variant.sub("M6S42A");
            let seeded = seed(root, &sub);
            let expected = Some(seeded.docs_last_success.unix_timestamp());
            for round in ["first start", "after restart"] {
                let clock = Arc::new(FakeClock::new(NOW));
                let bus = variant.bus_name("M6S42A");
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::new(&sub, &bus, &variant.bin, clock as _),
                );
                let state = daemon.client.get_state().expect("GetState");
                let (a_or_b, label) = if round == "first start" {
                    ("(a)", "newest Ok or Warning backup run")
                } else {
                    ("(b)", "same value read from the history")
                };
                assert_eq!(
                    backup_summary(&state, &seeded.docs.id).last_success_at_unix,
                    expected,
                    "{a_or_b} {round}: {label}"
                );
                assert_eq!(
                    backup_summary(&state, &seeded.photos.id).last_success_at_unix,
                    None,
                    "{a_or_b} {round}: empty without a successful run"
                );
                daemon.stop();
            }
        },
    );
}

/// The bodies of the overdue notifications of «Docs» and «Photos» in `lang`, with the
/// translated title prefix of each.
fn overdue_bodies(root: &Path, lang: &str) -> (String, String) {
    common::po_translator::set_daemon_language(lang);
    let fakes = StdFakes::start_with_power(true, 40.0);
    let variant = latest_variant();
    let sub = variant.sub(&format!("M6S42N{lang}"));
    let seeded = seed(root, &sub);
    let clock = Arc::new(FakeClock::new(NOW));
    let bus = variant.bus_name(&format!("M6S42N{lang}"));
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts::new(&sub, &bus, &variant.bin, Arc::clone(&clock) as _),
    );
    wait_for_notifications(&fakes.notif, "BackupOverdue", 2, Duration::from_secs(10));
    clock.set(NOW + TimeDuration::hours(2));
    settle();
    let notices = notifications_for(&fakes.notif, "BackupOverdue");
    assert_eq!(
        notices.len(),
        2,
        "{lang}: one overdue notification per backup, none again on a later tick: {notices:?}"
    );
    let body_of = |name: &str| {
        notices
            .iter()
            .find(|n| n.summary.starts_with(name))
            .unwrap_or_else(|| panic!("{lang}: overdue notification of {name}: {notices:?}"))
            .body
            .clone()
    };
    let bodies = (body_of(&seeded.docs.name), body_of(&seeded.photos.name));
    daemon.stop();
    bodies
}

/// AC-M6-42-2: the overdue notification names the last success (a), or that there never was
/// one (b), after the missed scheduled backups; in English and German.
#[test]
fn ac_m6_42_2_overdue_notification_names_last_success() {
    run_isolated_test(
        "ac_m6_42_2_overdue_notification_names_last_success",
        "KESTIC_M6_42_2_INNER",
        |root| {
            let (docs, photos) = overdue_bodies(root, "en");
            assert_eq!(
                docs, "3 scheduled backups missed\nLast successful: 3 days ago",
                "(a) en"
            );
            assert_eq!(
                photos, "6 scheduled backups missed\nNever backed up successfully",
                "(b) en"
            );
            let (docs, photos) = overdue_bodies(root, "de");
            assert_eq!(
                docs, "3 geplante Backups verpasst\nZuletzt erfolgreich: vor 3 Tagen",
                "(a) de"
            );
            assert_eq!(
                photos, "6 geplante Backups verpasst\nNoch nie erfolgreich gesichert",
                "(b) de"
            );
        },
    );
}
