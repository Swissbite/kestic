// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Consolidated offscreen GUI smoke suite for run history, readable logs, Breeze Light vs. Dark
//! error contrast, clean-up tables, snapshot run detail, maintenance filter/autofollow,
//! maintenance run detail, and diagnostic export.

use crate::common;
use common::daemon_rig::{DaemonRig, GuiSmokeRig as Rig};
use common::fakes::{FakeSetup, StdFakes};
use common::fixtures::connect_local_repo;
use common::isolation::latest_variant;
use common::state_wait::wait_for_state;
use common::{find_kestic_binary, isolated_secret_store, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::generic::EnvVar;
use kestic_core::diagnostics::{JournalOutput, JournalReader};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, CheckSummary, CommandRecord, Destination, DestinationKind, KeepCount,
    MaintenanceForget, MaintenanceStats, RetentionPolicy, Run, RunConditions, RunKind, RunStatus,
    Source,
};
use kestic_core::run::history::RunHistory;
use kestic_core::run::log::timed_line;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{DaemonStateDto, KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, RunDetailDto};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, SmokeContext, assert_smoke_png, set_dark_theme,
};
use kestic_test_support::password::{
    assert_no_markerless_secret, assert_no_secret, s3_key, strong_password,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;
use zbus::block_on;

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
            .write_redacted_log(run.id(), &log, &[])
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
fn s12_smoke(root: &Path, scene: &str, shot: &str, layout: &str, lang: &str, seeded: &Seeded) {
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
fn s12_run_scene(root: &Path, scene: &str, shot: &str, runs: &[(&str, &str)]) {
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
    let rig = DaemonRig::start_on(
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
        s12_smoke(root, scene, shot, layout, lang, &seeded);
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
            s12_run_scene(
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
            s12_run_scene(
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
            let rig = DaemonRig::start_on(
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

fn start(root: &Path) -> Rig {
    Rig::start(root)
}

/// Starts a backup run and waits until it has ended.
fn run_to_end(r: &Rig, backup_id: &str) -> Run {
    let client = &r.rig.daemon.client;
    let run_id = client.start_backup(backup_id).expect("StartBackup");
    let state = wait_for_state(client, Duration::from_secs(30), "run ended", |s| {
        s.recent_runs.iter().any(|run| {
            run.id().as_str() == run_id
                && matches!(
                    run.status(),
                    RunStatus::Ok | RunStatus::Warning | RunStatus::Error
                )
        })
    });
    state
        .recent_runs
        .into_iter()
        .find(|run| run.id().as_str() == run_id)
        .expect("ended run")
}

/// The backup «Docs» on «NAS» that keeps its last snapshot only, run twice: the second run
/// creates a snapshot and removes the first. Returns the second run and the removed snapshot ID.
fn two_runs(r: &Rig) -> (Run, String) {
    let dest = r.rig.add_destination("NAS", |_| {});
    let backup = r.rig.add_backup_to(&dest, "Docs", |b| {
        b.run_conditions = RunConditions {
            require_ac_power: false,
            require_network: false,
            ..RunConditions::default()
        };
        b.retention = RetentionPolicy {
            keep_last: Some(KeepCount::Count(1)),
            ..RetentionPolicy::empty()
        };
    });
    let first = run_to_end(r, backup.id.as_str());
    assert_eq!(first.status(), RunStatus::Ok, "first run {first:?}");
    let removed = first
        .stats()
        .as_ref()
        .and_then(|s| s.snapshot_id.as_ref())
        .map(|id| id.as_str().to_owned())
        .expect("first snapshot ID");
    fs::write(backup.source.path.join("second.txt"), "second").expect("change source");
    let second = run_to_end(r, backup.id.as_str());
    assert_eq!(second.status(), RunStatus::Ok, "second run {second:?}");
    (second, removed)
}

fn s50_smoke(root: &Path, scene: &str, lang: &str, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, "wide", lang, &[], env);
}

/// Consolidated M6-S50 smoke flow on one shared daemon and backup setup:
/// - AC-M6-50-1 (a), (b), (c): the run detail of a backup run with retention names the created
///   snapshot, the removed one, and the start time of each command; the daemon records the
///   snapshot ID and `forget` arguments.
/// - AC-M6-50-2 (a), (b): the browse page opens with the snapshot header (date, size, duration,
///   host; ID and tags only in expert mode).
/// - AC-M6-50-3 (a): «Copy Snapshot ID» in the snapshot menu puts the full ID on the clipboard.
///
/// English and German.
#[test]
fn ac_m6_50_1_2_3_snapshots_detail_header_and_copy() {
    run_isolated_test(
        "ac_m6_50_1_2_3_snapshots_detail_header_and_copy",
        "KESTIC_M6_50_1_INNER",
        |root| {
            let r = start(root);
            let (run, removed) = two_runs(&r);
            let created = run
                .stats()
                .as_ref()
                .and_then(|s| s.snapshot_id.clone())
                .expect("second snapshot ID");
            let detail = r
                .rig
                .daemon
                .client
                .get_run_detail(run.id().as_str())
                .expect("GetRunDetail");
            let forgot: Vec<&String> = detail
                .run
                .commands()
                .iter()
                .filter(|c| !c.args.iter().any(|a| a == "--dry-run"))
                .flat_map(|c| c.args.iter())
                .filter(|a| a.len() == 64 && a.bytes().all(|b| b.is_ascii_hexdigit()))
                .collect();
            assert_eq!(
                forgot,
                vec![&removed],
                "AC-M6-50-1 (b) `forget` names the first snapshot"
            );
            assert_ne!(
                created.as_str(),
                removed.as_str(),
                "AC-M6-50-1 (a) a new snapshot"
            );

            // AC-M6-50-2 (a) without expert mode: ID and tags remain hidden.
            s50_smoke(
                root,
                "m6-forms-browse-header",
                "en",
                &[("KESTIC_SMOKE_EXPERT_OFF", "1")],
            );

            // Enable expert mode once and verify AC-M6-50-1, -2, -3 in EN and DE.
            r.rig
                .daemon
                .client
                .set_expert_mode(true)
                .expect("SetExpertMode");
            for lang in ["en", "de"] {
                s50_smoke(
                    root,
                    "m6-forms-s50-snapshots",
                    lang,
                    &[
                        ("KESTIC_SMOKE_RUN_ID", run.id().as_str()),
                        ("KESTIC_SMOKE_SNAPSHOT_ID", created.as_str()),
                        ("KESTIC_SMOKE_REMOVED_ID", removed.as_str()),
                    ],
                );
            }
            r.rig.daemon.stop();
        },
    );
}

/// Issue #662: At 432 px narrow width (EN & DE), every command card, its right border, and its
/// Copy button in RunDetailPage -> Commands tab fit inside the viewport with zero clipping.
#[test]
fn issue_662_run_detail_commands_narrow_no_clipping() {
    run_isolated_test(
        "issue_662_run_detail_commands_narrow_no_clipping",
        "KESTIC_ISSUE_662_INNER",
        |root| {
            let r = start(root);
            let (run, _removed) = two_runs(&r);
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let bin = common::find_kestic_binary();
            let ctx = kestic_test_support::gui::SmokeContext {
                kestic_bin: &bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for lang in ["en", "de"] {
                ctx.run_with_env(
                    "m6-forms-run-detail-commands-narrow",
                    "narrow",
                    lang,
                    &format!(
                        "target/smoke-artifacts/issue-662-run-detail-commands-narrow-{lang}.png"
                    ),
                    &[],
                    &[("KESTIC_SMOKE_RUN_ID", run.id().as_str())],
                );
            }
            r.rig.daemon.stop();
        },
    );
}

fn seed_history_runs(root: &std::path::Path, dest: &Destination, backup: &Backup) {
    let state = root.join("state").join("kestic");
    let mut history = RunHistory::open(&state).expect("open history");
    let clock = FakeClock::new(datetime!(2026-12-10 09:00:00 UTC));

    let mut backup_ok = Run::new_backup(&clock, backup).expect("backup run");
    clock.advance(Duration::from_secs(10));
    backup_ok.finish_ok(&clock, Some(0)).expect("finish backup");
    history.upsert_run(&backup_ok, &[]).expect("upsert backup");

    clock.advance(Duration::from_secs(60));
    let mut backup_err = Run::new_backup(&clock, backup).expect("backup err run");
    clock.advance(Duration::from_secs(10));
    backup_err
        .finish_error(&clock, Some(1), Some(ErrorKind::WrongPassword))
        .expect("finish backup err");
    history
        .upsert_run(&backup_err, &[])
        .expect("upsert backup err");

    clock.advance(Duration::from_secs(60));
    let mut restore_ok =
        Run::new_restore(&clock, dest.id.clone(), Some(backup.id.clone())).expect("restore run");
    clock.advance(Duration::from_secs(10));
    restore_ok
        .finish_ok(&clock, Some(0))
        .expect("finish restore");
    history
        .upsert_run(&restore_ok, &[])
        .expect("upsert restore");

    clock.advance(Duration::from_secs(60));
    let mut maint_ok = Run::new_maintenance(&clock, dest.id.clone()).expect("maint ok");
    clock.advance(Duration::from_secs(10));
    maint_ok
        .finish_ok(&clock, Some(0))
        .expect("finish maint ok");
    history.upsert_run(&maint_ok, &[]).expect("upsert maint ok");

    clock.advance(Duration::from_secs(60));
    let mut maint_err = Run::new_maintenance(&clock, dest.id.clone()).expect("maint err");
    clock.advance(Duration::from_secs(10));
    maint_err
        .finish_error(&clock, Some(1), Some(ErrorKind::WrongPassword))
        .expect("finish maint err");
    history
        .upsert_run(&maint_err, &[])
        .expect("upsert maint err");
}

#[test]
fn m7_700_history_maintenance_filter() {
    run_isolated_test(
        "m7_700_history_maintenance_filter",
        "KESTIC_M7_700_HIST_INNER",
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
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-10 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |_| {});
                let state = rig.daemon.client.get_state().expect("get_state");
                let dest = state.destinations[0].destination.clone();
                let backup = state.backups[0].backup.clone();
                rig.daemon.stop();

                seed_history_runs(&sub_root, &dest, &backup);
                let rig2 = DaemonRig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-10 10:05:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let _ = alpha;

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m7-700-history-maintenance";
                let shot_path = format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png");
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run(scene, layout, lang, &shot_path, &[]);
                let expected_size = if layout == "wide" {
                    (1180, 740)
                } else {
                    (468, 432)
                };
                assert_smoke_png(&shot_path, expected_size);
                rig2.daemon.stop();
            }
        },
    );
}

struct ActiveRunMockServer {
    state_json: String,
    active_run: Run,
    finished_run: Run,
    finish_marker: std::path::PathBuf,
    dest_name: String,
    backup_name: String,
    detail_calls: Arc<AtomicUsize>,
}

#[zbus::interface(name = "net.daester.Kestic1")]
impl ActiveRunMockServer {
    fn daemon_version(&self) -> String {
        "0.9.0".to_string()
    }

    fn get_state(&self) -> String {
        self.state_json.clone()
    }

    fn get_run_detail(&self, _run_id: &str) -> String {
        let call = self.detail_calls.fetch_add(1, Ordering::SeqCst);
        let line_count = 40 + call * 5;
        let base = datetime!(2026-12-10 10:00:00 UTC);
        let log_lines: Vec<String> = (1..=line_count)
            .map(|i| {
                let raw = format!(
                    r#"{{"message_type":"verbose_status","action":"new","item":"/home/anna/docs/very/deep/nested/folder/structure/for/wrapping/tests/file-{i:03}.txt","data_size":{i}}}"#
                );
                let secs = i64::try_from(i).expect("line index fits in i64");
                timed_line(base + time::Duration::seconds(secs), &raw)
            })
            .collect();

        let run = if self.finish_marker.exists() {
            self.finished_run.clone()
        } else {
            self.active_run.clone()
        };
        let dto = RunDetailDto {
            run,
            backup_name: Some(self.backup_name.clone()),
            destination_name: self.dest_name.clone(),
            log_lines,
            transparent_commands: Vec::new(),
            error_action: None,
            error_kind: None,
            error_exit_code: None,
            error_raw_detail: None,
            unreadable_files: Vec::new(),
        };
        serde_json::to_string(&dto).expect("serialize RunDetailDto")
    }

    fn set_ui_language(&self, _lang: &str) {}

    fn confirm_quit(&self) {}
}

#[test]
fn m7_700_active_run_log_autofollow() {
    run_isolated_test(
        "m7_700_active_run_log_autofollow",
        "KESTIC_M7_700_LOG_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let clock = FakeClock::new(datetime!(2026-12-10 10:00:00 UTC));
            let dest = Destination::new(
                "NAS",
                DestinationKind::Local {
                    path: root.join("nas"),
                },
            )
            .expect("dest");
            let backup = Backup::new("Alpha", Source::folder("/home/u/alpha"), dest.id.clone())
                .expect("backup");
            let active_run = Run::new_backup(&clock, &backup).expect("active run");
            assert_eq!(
                active_run.kind(),
                RunKind::Backup {
                    backup_id: backup.id.clone()
                }
            );
            let mut finished_run = active_run.clone();
            clock.advance(Duration::from_secs(60));
            finished_run.finish_ok(&clock, Some(0)).expect("finish ok");
            let finish_marker = root.join("finish-run.marker");

            let state: DaemonStateDto = serde_json::from_value(serde_json::json!({
                "daemon_version": "0.9.0",
                "daemon_build_commit": "",
                "has_config_file": true,
                "config_load_error": null,
                "config": AppConfig::default(),
                "restic_status": {
                    "valid": true,
                    "binary_path": "/usr/bin/restic",
                    "version": "0.18.0",
                    "error_kind": null,
                    "found_version": null,
                    "detail": null,
                    "path_problem": null,
                    "source": "automatic",
                    "system": null,
                    "app_managed": null,
                    "offer_switch_to_system": false,
                    "install_id": null
                },
                "secret_store_status": {
                    "available": true,
                    "locked": false,
                    "detail": null
                },
                "blocking": null,
                "overall": {
                    "kind": "running",
                    "tray_status": "Active",
                    "overlay_icon": "",
                    "failed_count": 0,
                    "warning_count": 0,
                    "overdue_count": 0,
                    "running_count": 1,
                    "waiting_count": 0,
                    "paused": false,
                    "now_unix": 1796896800,
                    "paused_since_unix": null,
                    "paused_until_unix": null,
                    "next_scheduled_backup_name": null,
                    "next_scheduled_at_unix": null,
                    "active_run_progress": null,
                    "backups_have_attention": false,
                    "destinations_have_attention": false
                },
                "backups": [],
                "destinations": [],
                "recent_runs": [active_run],
                "active_mounts": []
            }))
            .expect("DaemonStateDto");

            let server = ActiveRunMockServer {
                state_json: serde_json::to_string(&state).expect("serialize state"),
                active_run,
                finished_run,
                finish_marker: finish_marker.clone(),
                dest_name: dest.name,
                backup_name: backup.name,
                detail_calls: Arc::new(AtomicUsize::new(0)),
            };

            let _conn = block_on(async move {
                zbus::connection::Builder::session()
                    .name(KESTIC_BUS_NAME)
                    .serve_at(KESTIC_OBJECT_PATH, server)
                    .build()
                    .await
                    .expect("build zbus connection")
            });

            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
            let scene = "m7-700-active-log-autofollow";
            let shot_path = format!("target/smoke-artifacts/{scene}-wide-en.png");
            let finish_marker_str = finish_marker.to_string_lossy().into_owned();
            SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &IsolatedEnv::adopt(root),
                dbus_addr: &dbus_addr,
            }
            .run_with_env(
                scene,
                "wide",
                "en",
                &shot_path,
                &[],
                &[("KESTIC_SMOKE_FINISH_RUN", finish_marker_str.as_str())],
            );
            assert_smoke_png(&shot_path, (1180, 740));
        },
    );
}

struct FakeJournal {
    result: Result<JournalOutput, String>,
    recorded_since: Mutex<Option<OffsetDateTime>>,
}

impl FakeJournal {
    fn ok(lines: Vec<String>) -> Self {
        Self {
            result: Ok(JournalOutput {
                lines,
                truncated: false,
            }),
            recorded_since: Mutex::new(None),
        }
    }
}

impl JournalReader for FakeJournal {
    fn read_lines(
        &self,
        since: OffsetDateTime,
        _max_lines: usize,
    ) -> Result<JournalOutput, String> {
        *self.recorded_since.lock().expect("lock since") = Some(since);
        self.result.clone()
    }
}

struct SeededSecrets {
    repo_pw: String,
    rest_pw: String,
    s3_access: String,
    s3_secret: String,
    generic_secret: String,
    kit_str: String,
}

fn seed_destinations_and_history(
    config_path: &std::path::Path,
    state_dir: &std::path::Path,
    restic_bin: &std::path::Path,
    clock: &FakeClock,
) -> SeededSecrets {
    let repo_pw = strong_password();
    let rest_pw = strong_password();
    let s3_access = s3_key(20);
    let s3_secret = strong_password();
    let generic_secret = strong_password();
    let kit_phrase = new_kit_passphrase().expect("passphrase");
    let kit_str = kit_phrase.as_str().to_string();

    let rest_dest = Destination::new(
        "REST Backup",
        DestinationKind::Rest {
            url: "https://nas.local:8000/repo".to_string(),
            username: Some("alice".to_string()),
        },
    )
    .expect("rest dest");
    let s3_dest = Destination::new(
        "S3 Bucket",
        DestinationKind::S3 {
            endpoint: "https://s3.example.org:9000".to_string(),
            bucket: "kestic-bucket".to_string(),
            path: Some("daily".to_string()),
            region: Some("eu-central-1".to_string()),
        },
    )
    .expect("s3 dest");
    let generic_dest = Destination::new(
        "Generic B2",
        DestinationKind::Generic {
            url: "b2:kestic-b2:sub".to_string(),
            env: vec![EnvVar {
                name: "B2_ACCOUNT_KEY".to_string(),
                secret: true,
                value: None,
            }],
        },
    )
    .expect("generic dest");

    let store = isolated_secret_store();
    for (id, kind, val) in [
        (&rest_dest.id, SecretKind::Repo, repo_pw.as_str()),
        (&rest_dest.id, SecretKind::Rest, rest_pw.as_str()),
        (&s3_dest.id, SecretKind::S3AccessKey, s3_access.as_str()),
        (&s3_dest.id, SecretKind::S3SecretKey, s3_secret.as_str()),
    ] {
        store
            .set_secret(id, &kind, &SecretValue::from_str_secret(val))
            .expect("store secret");
    }
    store
        .set_secret(
            &generic_dest.id,
            &SecretKind::generic_env("B2_ACCOUNT_KEY").expect("var"),
            &SecretValue::from_str_secret(&generic_secret),
        )
        .expect("generic secret");

    let backup = Backup::new(
        "Docs",
        Source::folder("/home/alice/docs"),
        rest_dest.id.clone(),
    )
    .expect("backup");
    let mut cfg = kestic_core::config::AppConfig::default();
    cfg.destinations.push(rest_dest);
    cfg.destinations.push(s3_dest);
    cfg.destinations.push(generic_dest);
    cfg.backups.push(backup.clone());
    save_config(config_path, &cfg).expect("save config");

    let mut history = RunHistory::open(state_dir).expect("history");
    let mut run = Run::new_backup(clock, &backup).expect("run");
    run.push_command(CommandRecord {
        executable: restic_bin.to_string_lossy().into_owned(),
        args: vec![
            "-r".to_string(),
            "rest:https://nas.local:8000/repo".to_string(),
            "backup".to_string(),
        ],
        env_keys: vec!["RESTIC_PASSWORD_COMMAND".to_string()],
        started_at: datetime!(2026-12-09 12:00:00 UTC),
        duration_ms: 850,
        exit_code: 12,
    });
    run.finish_error(clock, Some(12), None)
        .expect("finish error");
    history.upsert_run(&run, &[]).expect("upsert run");

    SeededSecrets {
        repo_pw,
        rest_pw,
        s3_access,
        s3_secret,
        generic_secret,
        kit_str,
    }
}

struct DelayedJournal {
    delay: std::time::Duration,
    lines: Vec<String>,
}

impl JournalReader for DelayedJournal {
    fn read_lines(
        &self,
        _since: OffsetDateTime,
        _max_lines: usize,
    ) -> Result<JournalOutput, String> {
        // quiet window: intentional slow JournalReader delay
        std::thread::sleep(self.delay);
        Ok(JournalOutput {
            lines: self.lines.clone(),
            truncated: false,
        })
    }
}

/// AC-M7-425-5 (a) & AC-M7-425-2: clicking Export Diagnostics… in the main menu opens the dialog,
/// loads diagnostics asynchronously across DE/EN × wide/narrow, renders literal `<b>diag</b> & test`
/// paths safely, refuses overwrite, saves with mode 0600, and passes secret assertions over the saved file.
#[test]
fn ac_m7_425_5_gui_diagnostic_export_and_secret_check() {
    run_isolated_test(
        "ac_m7_425_5_gui_diagnostic_export_and_secret_check",
        "KESTIC_M7_425_GUI_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi"],
                ..FakeSetup::default()
            });
            let _fakes = fakes;

            let v = latest_variant();
            let now = datetime!(2026-12-09 14:32:10 UTC);
            let clock = FakeClock::new(now);
            let (config_path, state_dir) = common::daemon_rig::daemon_paths(root, "");
            let seeds = seed_destinations_and_history(&config_path, &state_dir, &v.bin, &clock);

            let rig = DaemonRig::start_on(root, &v, "", KESTIC_BUS_NAME, now, |o| {
                o.enable_scheduler = false;
                o.secret_store = Some(Arc::new(isolated_secret_store()));
                o.journal_reader = Some(Arc::new(FakeJournal::ok(vec![
                    format!(
                        "2026-12-09T12:00:00+00:00 h kestic[1]: starting backup with {}",
                        seeds.repo_pw
                    ),
                    format!(
                        "2026-12-09T12:01:00+00:00 h kestic[1]: rest={} kit={} ok",
                        seeds.rest_pw, seeds.kit_str
                    ),
                ])));
            });

            let existing = root.join("existing-diagnostics.txt");
            fs::write(&existing, "keep-existing-content\n").expect("write existing");
            let existing_str = existing.to_string_lossy().into_owned();

            let iso = IsolatedEnv::adopt(root);
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("session bus");
            let kestic_bin = find_kestic_binary();

            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let out_dir = root.join(format!("diag-out-{layout}-{lang}"));
                fs::create_dir_all(&out_dir).expect("mkdir out");
                let diag_out = out_dir.join("<b>diag & test.txt");
                let diag_out_str = diag_out.to_string_lossy().into_owned();
                let shot_rel =
                    format!("target/smoke-artifacts/m7-425-diagnostics-{layout}-{lang}.png");

                SmokeContext {
                    kestic_bin: &kestic_bin,
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m7-diagnostic-export",
                    layout,
                    lang,
                    &shot_rel,
                    &[],
                    &[
                        ("KESTIC_SMOKE_DIAG_OUT", &diag_out_str),
                        ("KESTIC_SMOKE_DIAG_EXISTS", &existing_str),
                    ],
                );

                let saved = fs::read_to_string(&diag_out).expect("read gui diagnostic export");
                let mode = fs::metadata(&diag_out).expect("meta").permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "GUI saved diagnostic file must have mode 0600");
                assert!(saved.contains("## restic"), "missing restic section");
                assert!(
                    saved.contains("## Recent Runs"),
                    "missing recent runs section"
                );
                assert!(saved.contains("/home/alice/docs"), "benign path stripped");
                assert_no_secret(&saved, &seeds.repo_pw, "gui export repo password");
                assert_no_secret(&saved, &seeds.rest_pw, "gui export rest password");
                assert_no_secret(&saved, &seeds.s3_secret, "gui export s3 secret key");
                assert_no_secret(&saved, &seeds.generic_secret, "gui export generic secret");
                assert_no_markerless_secret(&saved, &seeds.s3_access, "gui export s3 access key");
                assert_no_markerless_secret(&saved, &seeds.kit_str, "gui export kit passphrase");
            }

            assert_eq!(
                fs::read_to_string(&existing).expect("read existing"),
                "keep-existing-content\n",
                "overwrite refusal must leave existing file untouched"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M7-425-5 (a): closing DiagnosticExportDialog mid-call calls `forgetDaemonCall` so the
/// delayed D-Bus answer does not mutate or reopen the closed dialog.
#[test]
fn ac_m7_425_5_mid_call_close_cancels_cleanly() {
    run_isolated_test(
        "ac_m7_425_5_mid_call_close_cancels_cleanly",
        "KESTIC_M7_425_CANCEL_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi"],
                ..FakeSetup::default()
            });
            let _fakes = fakes;

            let v = latest_variant();
            let now = datetime!(2026-12-09 14:32:10 UTC);
            let rig = DaemonRig::start_on(root, &v, "", KESTIC_BUS_NAME, now, |o| {
                o.enable_scheduler = false;
                o.journal_reader = Some(Arc::new(DelayedJournal {
                    delay: std::time::Duration::from_millis(800),
                    lines: vec!["2026-12-09T12:00:00+00:00 h kestic[1]: delayed line".to_string()],
                }));
            });

            let iso = IsolatedEnv::adopt(root);
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("session bus");
            let kestic_bin = find_kestic_binary();
            SmokeContext {
                kestic_bin: &kestic_bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            }
            .run_with_env(
                "m7-diagnostic-export-cancel",
                "wide",
                "en",
                &root.join("m7-425-cancel.png").to_string_lossy(),
                &[],
                &[],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M3-05-9: the run detail page of a maintenance run shows (a) the title «Maintenance on …»,
/// (b) the status line «Cleaned up and verified · …», (c) the destination below it, and in the
/// «Result» tab (d) the removed snapshots per backup, (e) the freed space and (f) the check
/// result; the C++ scenario checks each statement. Screenshots in English and German, German
/// also narrow.
#[test]
fn ac_m3_05_9_maintenance_run_detail_shows_steps_freed_space_and_check_result() {
    run_isolated_test(
        "ac_m3_05_9_maintenance_run_detail_shows_steps_freed_space_and_check_result",
        "KESTIC_AC_M3_05_9_INNER",
        |root| {
            let start = datetime!(2026-11-21 15:25:00 UTC);
            let seed_clock = FakeClock::new(start);
            let dest = Destination::new(
                "Restic Synology",
                DestinationKind::Local {
                    path: root.join("repo-synology"),
                },
            )
            .expect("dest");
            let docs = Backup::new(
                "Documents",
                Source::folder({
                    let dir = root.join("src-docs");
                    fs::create_dir_all(&dir).expect("mkdir source");
                    fs::write(dir.join("note.txt"), b"docs").expect("write source file");
                    dir
                }),
                dest.id.clone(),
            )
            .expect("backup");
            let mut run = Run::new_maintenance(&seed_clock, dest.id.clone()).expect("run");
            run.set_maintenance_stats(MaintenanceStats {
                forgets: vec![MaintenanceForget {
                    backup_id: docs.id.clone(),
                    removed_snapshots: Some(2),
                }],
                pruned: true,
                freed_bytes: Some(1_262_485),
                checked: true,
                check: Some(CheckSummary::default()),
            })
            .expect("maintenance stats");
            seed_clock.advance(Duration::from_secs(6));
            run.finish_ok(&seed_clock, Some(0)).expect("finish ok");
            RunHistory::open(&root.join("state").join("kestic"))
                .expect("open history")
                .upsert_run(&run, &[])
                .expect("seed maintenance run");

            let _fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi"],
                ..FakeSetup::default()
            });
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                start + Duration::from_secs(60),
                |o| o.enable_scheduler = false,
            );
            connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
            rig.daemon.client.add_backup(&docs).expect("add backup");
            let iso = IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let smoke_ctx = SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                smoke_ctx.run_with_env(
                    "m3-maintenance-run-detail",
                    layout,
                    lang,
                    &format!(
                        "target/smoke-artifacts/m3-maintenance-run-detail-{layout}-{lang}.png"
                    ),
                    &[],
                    &[],
                );
            }
            rig.daemon.stop();
        },
    );
}
