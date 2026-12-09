// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S12 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the readable log of a run (tab «Log») and the clean-up table of a maintenance run (tab
//! «Result»). The runs and their logs are seeded into the run history before the daemon
//! starts.

use crate::common;

use common::m3::{M3Rig, StdFakes, connect_local_repo, latest_variant};
use common::run_isolated_test;
use kestic_core::clock::FakeClock;
use kestic_core::model::{
    Backup, CheckSummary, Destination, DestinationKind, MaintenanceForget, MaintenanceStats, Run,
    RunStatus, Source,
};
use kestic_core::run::history::RunHistory;
use kestic_core::run::log::timed_line;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{DARK_ICON_THEME_ENV, assert_smoke_png, set_dark_theme};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::macros::datetime;

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/fixtures")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The log of a backup run with an `error` message: many file lines (so the list scrolls),
/// progress of both phases, a read error, a warning, a message type Kestic does not know, a
/// redacted secret, the summary, the retention plan and the exit error. Line `i` was read
/// `i` seconds after the run started.
fn backup_log() -> Vec<String> {
    let mut lines: Vec<String> = (1..=30)
        .map(|i| {
            format!(
                r#"{{"message_type":"verbose_status","action":"new","item":"/home/anna/docs/file-{i:02}.txt","data_size":{i}}}"#
            )
        })
        .collect();
    lines.extend(
        [
            r#"{"message_type":"status","seconds_elapsed":1,"percent_done":0.1,"total_files":10,"files_done":3,"total_bytes":5000,"bytes_done":1500}"#,
            r#"{"message_type":"status","seconds_elapsed":2,"percent_done":0.2,"total_files":20,"files_done":6,"total_bytes":9000,"bytes_done":2500}"#,
            r#"{"message_type":"status","seconds_elapsed":4,"seconds_remaining":3,"percent_done":0.5,"total_files":30,"files_done":15,"total_bytes":12000,"bytes_done":6000}"#,
            r#"{"message_type":"error","error":{"message":"open /home/anna/docs/locked.txt: permission denied"},"during":"archival","item":"/home/anna/docs/locked.txt"}"#,
            r#"{"message_type":"status","seconds_elapsed":7,"seconds_remaining":1,"percent_done":0.9,"total_files":30,"files_done":27,"total_bytes":12000,"bytes_done":10800}"#,
            r#"{"message_type":"brand_new","count":3}"#,
            "Fatal: login failed for ***REDACTED***",
            r#"{"message_type":"summary","files_new":30,"files_changed":0,"files_unmodified":0,"data_added":12000,"total_duration":8.4,"snapshot_id":"1a2b3c4d5e6f7a8b"}"#,
            r#"[{"tags":["kestic:x"],"keep":[{"id":"a"},{"id":"b"}],"remove":[{"id":"c"}],"reasons":[]}]"#,
            "Warning: at least one source file could not be read",
            r#"{"message_type":"exit_error","code":3,"message":"Warning: at least one source file could not be read"}"#,
        ]
        .map(ToOwned::to_owned),
    );
    let first = datetime!(2026-11-30 09:00:00 UTC);
    lines
        .iter()
        .zip(0..)
        .map(|(line, i)| timed_line(first + time::Duration::seconds(i), line))
        .collect()
}

struct Seeded {
    backup_run: String,
    clean_up_run: String,
    text_clean_up_run: String,
    json_dark_run: String,
}

/// Seeds a backup run and two maintenance runs (with `prune --json` of restic 0.20.0 and with
/// the text output of 0.19.1) into the history below `root`, each with its log file.
fn seed_runs(root: &Path, dest: &Destination, backup: &Backup) -> Seeded {
    let state = root.join("state").join("kestic");
    let mut history = RunHistory::open(&state).expect("open history");
    let clock = FakeClock::new(datetime!(2026-11-30 09:00:00 UTC));
    let mut write = |mut run: Run, log: Vec<String>, status: RunStatus, exit: i32| -> String {
        let path = history
            .write_redacted_log(&run.id(), &log, &[])
            .expect("write log");
        run.set_log_path(Some(path));
        clock.advance(Duration::from_secs(9));
        match status {
            RunStatus::Ok => run.finish_ok(&clock, Some(exit)).expect("ok"),
            RunStatus::Warning => run
                .finish_warning(&clock, Some(exit), None)
                .expect("warning"),
            RunStatus::Error => run.finish_error(&clock, Some(exit), None).expect("error"),
            RunStatus::Cancelled => run.finish_cancelled(&clock, Some(exit)).expect("cancelled"),
            RunStatus::Interrupted => run
                .finish_interrupted(&clock, Some(exit), None)
                .expect("interrupted"),
            RunStatus::Pending => run
                .defer_to_pending(
                    &clock,
                    kestic_core::model::PendingReason::Queued,
                    Some(exit),
                )
                .expect("pending"),
            RunStatus::Running => {}
        }
        history.upsert_run(&run, &[]).expect("seed run");
        clock.advance(Duration::from_secs(60));
        run.id().as_str().to_string()
    };
    let backup_run = write(
        Run::new_backup(&clock, backup).expect("run"),
        backup_log(),
        RunStatus::Warning,
        3,
    );
    let stats = |freed: u64| MaintenanceStats {
        forgets: vec![MaintenanceForget {
            backup_id: backup.id.clone(),
            removed_snapshots: Some(2),
        }],
        pruned: true,
        freed_bytes: Some(freed),
        checked: true,
        check: Some(CheckSummary::default()),
    };
    let check = r#"{"message_type":"summary","num_errors":0,"broken_packs":null,"suggest_repair_index":false,"suggest_prune":false}"#;
    let mut json_log: Vec<String> = fixture("prune_restic_0.20.0.json")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    json_log.push(check.to_string());
    let mut run = Run::new_maintenance(&clock, dest.id.clone()).expect("run");
    run.set_maintenance_stats(stats(400_983))
        .expect("maintenance stats");
    let clean_up_run = write(run, json_log, RunStatus::Ok, 0);
    let mut text_log: Vec<String> = fixture("prune_restic_0.19.1.txt")
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    text_log.push(check.to_string());
    let mut run = Run::new_maintenance(&clock, dest.id.clone()).expect("run");
    run.set_maintenance_stats(stats(1_003_857))
        .expect("maintenance stats");
    let text_clean_up_run = write(run, text_log, RunStatus::Ok, 0);
    let first = datetime!(2026-11-30 09:00:00 UTC);
    let json_dark_log: Vec<String> = [
        r#"[{"time":"2026-11-30T09:00:00Z","tree":"abcd1234","paths":["/home/anna/<b>tag</b>/R&D backup"],"hostname":"h","id":"1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b","short_id":"1a2b3c4d"},{"time":"2026-11-30T09:05:00Z","tree":"efgh5678","paths":["/home/anna/docs"],"hostname":"h","id":"2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c","short_id":"2b3c4d5e"}]"#,
        r#"["0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"]"#,
        "[]",
        r#"{"message_type":"exit_error","code":11,"message":"Unable to create lock in backend: repository is already locked exclusively"}"#,
    ]
    .iter()
    .zip(0..)
    .map(|(line, i)| timed_line(first + time::Duration::seconds(i), line))
    .collect();
    let json_dark_run = write(
        Run::new_backup(&clock, backup).expect("run"),
        json_dark_log,
        RunStatus::Error,
        11,
    );
    Seeded {
        backup_run,
        clean_up_run,
        text_clean_up_run,
        json_dark_run,
    }
}

fn source(root: &Path) -> PathBuf {
    let dir = root.join("src-docs");
    fs::create_dir_all(&dir).expect("mkdir source");
    fs::write(dir.join("note.txt"), b"docs").expect("write source file");
    dir
}

/// Runs `scene` in `layout` and `lang`; the screenshot is
/// `target/smoke-artifacts/<shot>-<layout>-<lang>.png`.
fn smoke(root: &Path, scene: &str, shot: &str, layout: &str, lang: &str, seeded: &Seeded) {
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
        &[
            ("KESTIC_SMOKE_RUN_ID", &seeded.backup_run),
            ("KESTIC_SMOKE_CLEAN_UP_RUN_ID", &seeded.clean_up_run),
            (
                "KESTIC_SMOKE_TEXT_CLEAN_UP_RUN_ID",
                &seeded.text_clean_up_run,
            ),
        ],
    );
}

/// Starts the daemon with a destination, a backup and the seeded runs, then runs `scene` for
/// each `(layout, lang)`.
fn run_scene(root: &Path, scene: &str, shot: &str, runs: &[(&str, &str)]) {
    let dest = Destination::new(
        "Restic Synology",
        DestinationKind::Local {
            path: root.join("repo-synology"),
        },
    )
    .expect("dest");
    let backup =
        Backup::new("Documents", Source::folder(source(root)), dest.id.clone()).expect("backup");
    let seeded = seed_runs(root, &dest, &backup);
    let _fakes = StdFakes::start();
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-11-30 10:00:00 UTC),
        |_| {},
    );
    connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
    rig.daemon.client.add_backup(&backup).expect("add backup");
    for (layout, lang) in runs {
        smoke(root, scene, shot, layout, lang, &seeded);
    }
    rig.daemon.stop();
}

/// AC-M6-12-1 to -3, -5 and -6 in the tab «Log» of a backup run with a read error: (1a) the
/// rows are translated sentences without JSON, (1b) an unknown message type reads as its
/// values, (1c) a redacted secret stays redacted; (2a) «Errors» and «Warnings» filter by
/// severity and the search by the shown text, (2b) a word of the raw JSON finds nothing; (3a)
/// «Copy Log» copies readable lines without JSON, (3b) «Open Log File» is enabled; (5a) each
/// row shows time, severity and text, (5b) progress is one row per phase, (5c) warnings and
/// errors show an icon and their severity as a word, (5d) scrolled to the end the last row is
/// whole inside the list; (6a) the accessible name of a warning or error row begins with its
/// severity. The C++ scene checks each statement; screenshots in English and German, wide and
/// narrow.
#[test]
fn ac_m6_12_log_view_reads_filters_and_copies() {
    run_isolated_test(
        "ac_m6_12_log_view_reads_filters_and_copies",
        "KESTIC_M6_12_LOG_INNER",
        |root| {
            run_scene(
                root,
                "m6-log-view",
                "m6-log-view",
                &[("wide", "en"), ("wide", "de"), ("narrow", "de")],
            );
        },
    );
}

/// AC-M6-12-4 in the tab «Result» of maintenance runs: (a) with `prune --json` a table with
/// the rows repacked, removed, deleted, total freed, remaining and unused after clean up and
/// the columns blobs and size; (b) the removed snapshots and the check result stay as text;
/// (c) with the text output of restic 0.19.1 no table, the text as before. The C++ scene checks
/// each statement; screenshots in English and German, wide and narrow.
#[test]
fn ac_m6_12_4_clean_up_table_in_the_result() {
    run_isolated_test(
        "ac_m6_12_4_clean_up_table_in_the_result",
        "KESTIC_M6_12_4_INNER",
        |root| {
            run_scene(
                root,
                "m6-log-clean-up",
                "m6-clean-up-table",
                &[("wide", "en"), ("wide", "de"), ("narrow", "de")],
            );
        },
    );
}

/// AC-M7-510-1 and AC-M7-510-2: raw JSON arrays are summarized in `Info` rows and error lines
/// use `Kirigami.Theme.negativeTextColor` with readable contrast in both Breeze Light and Breeze
/// Dark (DE and EN).
#[test]
fn ac_m7_510_log_json_and_dark_error_contrast() {
    run_isolated_test(
        "ac_m7_510_log_json_and_dark_error_contrast",
        "KESTIC_M7_510_INNER",
        |root| {
            let dest = Destination::new(
                "Restic Synology",
                DestinationKind::Local {
                    path: root.join("repo-synology"),
                },
            )
            .expect("dest");
            let backup = Backup::new("Documents", Source::folder(source(root)), dest.id.clone())
                .expect("backup");
            let seeded = seed_runs(root, &dest, &backup);
            let _fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-11-30 10:00:00 UTC),
                |_| {},
            );
            connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
            rig.daemon.client.add_backup(&backup).expect("add backup");
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let ctx = kestic_test_support::gui::SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for (lang, dark) in [("en", false), ("de", false), ("en", true), ("de", true)] {
                set_dark_theme(&iso.cfg, dark);
                let theme = if dark { "dark" } else { "light" };
                let out = format!("target/smoke-artifacts/m7-510-log-{theme}-wide-{lang}.png");
                let extra_env: Vec<(&str, &str)> = if dark {
                    vec![
                        ("KESTIC_SMOKE_RUN_ID", &seeded.json_dark_run),
                        DARK_ICON_THEME_ENV,
                    ]
                } else {
                    vec![("KESTIC_SMOKE_RUN_ID", &seeded.json_dark_run)]
                };
                ctx.run_with_env("m6-log-json-dark", "wide", lang, &out, &[], &extra_env);
                set_dark_theme(&iso.cfg, false);
                assert_smoke_png(&out, (1180, 740));
            }
            rig.daemon.stop();
        },
    );
}
