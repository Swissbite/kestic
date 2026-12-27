// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Consolidated offscreen GUI smoke suite for the Overview, welcome, blocking states,
//! overview status/progress/live errors, Back Up All & global pause, missing snapshot,
//! and unreachable destination refresh.

use crate::common;
use common::daemon_rig::{DaemonRig, GuiSmokeRig};
use common::fakes::{FakeSetup, StdFakes};
use common::fixtures::{add_folder_backup, connect_local_repo, connect_rest_repo};
use common::isolation::latest_variant;
use common::restic_spy::restic_cmd;
use common::state_wait::{backup_summary, no_run_conditions, wait_for_state};
use common::{ResticRig, execute_backup, find_kestic_binary, latest_restic, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, ResticProvider, Run, RunId, RunStatus,
    Schedule, Source,
};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{KESTIC_BUS_NAME, RunProgressPhase};
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, DaemonProcessGuard, IsolatedEnv, PrivateDbusGuard, SmokeContext,
    SmokeFixture, assert_smoke_png, set_dark_theme,
};
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::wait_until_within;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::{datetime, format_description};

fn run_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    shot: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, shot, &[], env);
}

fn run_smoke_ephemeral(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], env);
}

fn gui_fakes(on_battery: bool, known_networks: &[&str]) -> StdFakes {
    StdFakes::start_with(FakeSetup {
        on_battery,
        active_network: Some("HomeWifi"),
        known_networks,
        ..FakeSetup::default()
    })
}

fn start_rig(root: &Path, start: OffsetDateTime, enable_scheduler: bool) -> DaemonRig {
    DaemonRig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, start, |o| {
        o.enable_scheduler = enable_scheduler;
    })
}

fn make_source(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(format!("src-{}", name.replace(' ', "-")));
    fs::create_dir_all(&dir).expect("mkdir source");
    fs::write(dir.join("note.txt"), name.as_bytes()).expect("write source file");
    dir
}

fn m3_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m3-{name}-{layout}-{lang}.png")
}

fn setup_populated_fixture(fx: &SmokeFixture) -> (Destination, Backup, Run, PathBuf) {
    let (iso, restic) = (&fx.iso, fx.restic.as_path());
    let repo_dir = iso.root.join("repo-primary");
    let src_dir = iso.root.join("source-docs");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("notes.txt"), b"Hello Kestic M1!").expect("write sample doc");
    let rig = ResticRig::new(&iso.root, restic, datetime!(2026-11-16 12:00:00 UTC));
    let runtime = rig.runtime();
    let (dest, repo_pw) = rig.local_repo("Local Vault", &repo_dir);
    fx.keyring.store_secret(dest.id.as_str(), "repo", &repo_pw);
    let backup = Backup::new("Documents", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    let res = execute_backup(
        &backup,
        &dest,
        &iso.state_kestic_dir(),
        &runtime,
        None,
        &[],
        |_| {},
    )
    .expect("execute backup");
    assert_eq!(res.exit_code, 0);
    let mut run = Run::new_backup(&rig.clock, &backup).expect("run");
    let lp = iso.state_kestic_dir().join("logs").join("sample-run.log");
    fs::create_dir_all(lp.parent().expect("log parent")).expect("mkdir logs");
    fs::write(&lp, "[info] Snapshot created successfully.\n").expect("write log");
    run.set_log_path(Some(lp));
    if let Some(stats) = res.stats {
        run.set_backup_stats(stats).expect("backup stats");
    }
    run.push_command(res.command_record);
    run.finish_ok(&rig.clock, Some(0)).expect("finish ok");
    let mut history = RunHistory::open(&iso.state_kestic_dir()).expect("open history");
    history.upsert_run(&run, &[]).expect("upsert run");
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.to_path_buf(),
        },
        expert_mode: false,
        destinations: vec![dest.clone()],
        backups: vec![backup.clone()],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save config");
    (dest, backup, run, repo_dir)
}

#[test]
fn m1_gui_smoke_welcome_wide_narrow_en_and_de() {
    let fx = SmokeFixture::new("welcome", latest_restic());
    let _daemon = fx.daemon("en");
    let ctx = fx.ctx();
    ctx.run(
        "welcome",
        "wide",
        "en",
        "target/smoke-artifacts/m1-welcome-wide-en.png",
        &[],
    );
    let sidecar_raw = fs::read_to_string(
        kestic_test_support::gui::workspace_root()
            .join("target/smoke-artifacts/m1-welcome-wide-en.json"),
    )
    .expect("AC-M7-509-2 (a): SmokeContext wrote m1-welcome-wide-en.json");
    let sidecar: serde_json::Value =
        serde_json::from_str(&sidecar_raw).expect("AC-M7-509-2 (a): valid sidecar json");
    assert_eq!(sidecar["screen"], "welcome", "AC-M7-509-2 (a) screen");
    assert_eq!(sidecar["theme"], "light", "AC-M7-509-2 (a) theme");
    assert_eq!(sidecar["locale"], "en", "AC-M7-509-2 (a) locale");
    assert_eq!(sidecar["layout"], "wide", "AC-M7-509-2 (a) layout");
    assert!(
        sidecar["viewport"]["width"].as_u64().unwrap_or(0) > 0,
        "AC-M7-509-2 (a) viewport width"
    );
    assert!(
        sidecar["test_name"]
            .as_str()
            .unwrap_or("")
            .contains("m1_gui_smoke_welcome"),
        "AC-M7-509-2 (a) test_name"
    );
    assert_eq!(
        sidecar["dynamic_regions"],
        serde_json::json!([]),
        "AC-M7-509-2 (a) dynamic_regions"
    );
    ctx.run_ephemeral("welcome", "narrow", "en", &[]);
    ctx.run(
        "welcome",
        "narrow",
        "de",
        "target/smoke-artifacts/m1-welcome-narrow-de.png",
        &[],
    );
    ctx.run(
        "destinations-empty",
        "wide",
        "de",
        "target/smoke-artifacts/m1-destinations-empty-de.png",
        &[],
    );
}

#[test]
fn m1_gui_smoke_blocking_states_and_settings() {
    let kestic = find_kestic_binary();
    let restic = latest_restic();
    {
        let fx = SmokeFixture::new("blk-daemon", latest_restic());
        fx.ctx().run(
            "blocking-daemon_unreachable",
            "wide",
            "en",
            "target/smoke-artifacts/m1-blocking-daemon.png",
            &["--no-autostart"],
        );
    }
    {
        let iso = IsolatedEnv::create("blk-secret", Some(&restic));
        let dbus = PrivateDbusGuard::start();
        let _daemon = DaemonProcessGuard::spawn(&kestic, &iso, &dbus.address, "en");
        SmokeContext {
            kestic_bin: &kestic,
            iso: &iso,
            dbus_addr: &dbus.address,
        }
        .run(
            "blocking-secret_store_locked",
            "wide",
            "en",
            "target/smoke-artifacts/m1-blocking-secret.png",
            &[],
        );
    }
    {
        let iso = IsolatedEnv::create("blk-restic", None);
        let cfg = AppConfig {
            restic_provider: ResticProvider::Custom {
                path: PathBuf::from("/nonexistent/kestic-missing-restic"),
            },
            ..AppConfig::default()
        };
        save_config(&iso.config_path(), &cfg).expect("save invalid restic cfg");
        let dbus = PrivateDbusGuard::start();
        let _keyring = iso.start_keyring(&dbus.address);
        let _daemon = DaemonProcessGuard::spawn(&kestic, &iso, &dbus.address, "en");
        let ctx = SmokeContext {
            kestic_bin: &kestic,
            iso: &iso,
            dbus_addr: &dbus.address,
        };
        ctx.run(
            "blocking-restic_unavailable",
            "wide",
            "en",
            "target/smoke-artifacts/m1-blocking-restic.png",
            &[],
        );
        ctx.run(
            "settings",
            "wide",
            "en",
            "target/smoke-artifacts/m1-settings.png",
            &[],
        );
    }
}

#[test]
fn m1_gui_smoke_populated_workflows_show_cmd_history_wizard_quit() {
    let fx = SmokeFixture::new("populated", latest_restic());
    setup_populated_fixture(&fx);
    let _daemon = fx.daemon("en");
    let ctx = fx.ctx();
    for (scene, layout, lang, shot, args) in [
        (
            "overview",
            "wide",
            "en",
            "target/smoke-artifacts/m1-overview.png",
            &[][..],
        ),
        (
            "backups-detail-show-cmd",
            "wide",
            "en",
            "target/smoke-artifacts/m1-backups-show-cmd.png",
            &[][..],
        ),
        (
            "destinations-reassign",
            "wide",
            "en",
            "target/smoke-artifacts/m1-reassign-confirm-wide-en.png",
            &[][..],
        ),
        (
            "destinations-reassign",
            "narrow",
            "de",
            "target/smoke-artifacts/m1-reassign-confirm-narrow-de.png",
            &[][..],
        ),
        (
            "history-run-detail",
            "wide",
            "en",
            "target/smoke-artifacts/m1-history-run-detail.png",
            &[][..],
        ),
    ] {
        ctx.run(scene, layout, lang, shot, args);
    }
    ctx.run_ephemeral("wizard-validation", "wide", "en", &[]);
    ctx.run(
        "quit-dialog",
        "wide",
        "en",
        "target/smoke-artifacts/m1-quit-dialog-wide-en.png",
        &["--confirm-quit"],
    );
    ctx.run(
        "quit-dialog",
        "narrow",
        "de",
        "target/smoke-artifacts/m1-quit-dialog-narrow-de.png",
        &["--confirm-quit"],
    );
    ctx.run_ephemeral("keyboard-navigation", "wide", "en", &[]);
}

#[test]
fn m1_gui_smoke_snapshots_previous_after_reassign() {
    let fx = SmokeFixture::new("snap-prev", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let (dest1, mut backup, _run, _) = setup_populated_fixture(&fx);
    let rig = ResticRig::new(&iso.root, restic, datetime!(2026-11-16 12:30:00 UTC));
    let (dest2, pw2) = rig.local_repo("Archive Drive", &iso.root.join("repo-secondary"));
    fx.keyring.store_secret(dest2.id.as_str(), "repo", &pw2);
    backup.destination_id = dest2.id.clone();
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest1, dest2],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save reassigned cfg");
    let _daemon = fx.daemon("en");
    fx.ctx().run(
        "snapshots-previous",
        "wide",
        "en",
        "target/smoke-artifacts/m1-snapshots-previous.png",
        &[],
    );
}

#[test]
fn m1_gui_smoke_manual_run_blocked_when_source_missing() {
    let fx = SmokeFixture::new("run-blocked", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo");
    let missing_src = iso.root.join("missing-source-folder");
    fs::create_dir_all(&missing_src).expect("mkdir tmp src");
    let rig = ResticRig::new(&iso.root, restic, datetime!(2026-11-16 13:00:00 UTC));
    let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);
    fx.keyring.store_secret(dest.id.as_str(), "repo", &repo_pw);
    let backup =
        Backup::new("MissingSrc", Source::folder(&missing_src), dest.id.clone()).expect("bk");
    fs::remove_dir_all(&missing_src).expect("remove source dir so manual start is blocked");
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save cfg");
    let _daemon = fx.daemon("en");
    fx.ctx()
        .run_ephemeral("manual-run-blocked", "wide", "en", &[]);
}

fn status_rows_env(root: &Path) -> (DaemonRig, StdFakes) {
    let fakes = gui_fakes(true, &["HomeWifi"]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    let dest = rig.add_destination("Status Vault", |_| {});
    let overdue_id = rig
        .add_backup_to(&dest, "Docs Overdue", |b| {
            b.run_conditions = no_run_conditions();
        })
        .id;
    rig.clock.set(datetime!(2026-12-04 10:00:00 UTC));
    let ok_id = rig
        .add_backup_to(&dest, "Docs OK", |b| b.run_conditions = no_run_conditions())
        .id;
    let pending_id = rig.add_backup_to(&dest, "Docs Pending", |_| {}).id;
    rig.clock.set(datetime!(2026-12-04 12:05:00 UTC));
    rig.daemon
        .client
        .start_backup(ok_id.as_str())
        .expect("start Docs OK");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(20),
        "Docs OK done",
        |s| {
            backup_summary(s, &ok_id)
                .last_run
                .as_ref()
                .is_some_and(|r| r.status() == RunStatus::Ok)
                && backup_summary(s, &ok_id).active_run.is_none()
        },
    );
    let state = wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(5),
        "3 states",
        |s| {
            backup_summary(s, &overdue_id).is_overdue
                && backup_summary(s, &pending_id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("on_battery")
        },
    );
    assert!(
        !backup_summary(&state, &pending_id).is_overdue,
        "waiting backup must not be overdue"
    );
    assert!(
        !backup_summary(&state, &ok_id).is_overdue,
        "ok backup must not be overdue"
    );
    (rig, fakes)
}

/// Consolidated `status_rows_env` suite:
/// - AC-M3-08-3: ok / waiting / overdue backups with status, reason and next slot. Keeps
///   `m3-overview-status-wide-en.png` (`packaging/screenshots.tsv`).
/// - AC-M1-13-8 (b): main menu is identical over a configured overview.
/// - AC-M6-13-3: Handbook menu and F1 open offline HTML, web fallback, or copy-URL dialog.
/// - AC-M9-389-4: `de` resolves offline `de/`, `de_CH` resolves offline `de-ch/`, and localized online fallbacks.
#[test]
fn m3_08_3_and_m1_13_8_and_m6_13_3_configured_overview_menu_and_handbook() {
    run_isolated_test(
        "m3_08_3_and_m1_13_8_and_m6_13_3_configured_overview_menu_and_handbook",
        "KESTIC_M3_GUI_STATUS_ROWS_INNER",
        |root| {
            let (rig, _fakes) = status_rows_env(root);
            for (layout, lang) in [("wide", "en"), ("wide", "de")] {
                run_smoke(
                    root,
                    "m3-overview-status-rows",
                    layout,
                    lang,
                    &m3_artifact("overview-status", layout, lang),
                    &[],
                );
            }
            run_smoke_ephemeral(root, "m3-overview-status-rows", "narrow", "en", &[]);
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m3-main-menu-configured", "wide", lang, &[]);
            }
            let offline_dir = root.join("offline-docs");
            for prefix in ["", "de/", "de-ch/"] {
                fs::create_dir_all(offline_dir.join(format!("{prefix}troubleshooting")))
                    .expect("mkdir troubleshooting");
                fs::create_dir_all(offline_dir.join(format!("{prefix}guides/custom-certificate")))
                    .expect("mkdir custom-certificate");
                for rel in [
                    "index.html",
                    "troubleshooting/index.html",
                    "guides/custom-certificate/index.html",
                ] {
                    fs::write(offline_dir.join(format!("{prefix}{rel}")), "<html></html>")
                        .expect("write doc html");
                }
            }
            let offline_str = offline_dir.to_string_lossy().into_owned();
            for (lang, expected_url) in [
                ("en", format!("file://{offline_str}/index.html")),
                ("de", format!("file://{offline_str}/de/index.html")),
                ("de_CH", format!("file://{offline_str}/de-ch/index.html")),
            ] {
                let log_str = root
                    .join(format!("url-log-offline-{lang}.txt"))
                    .to_string_lossy()
                    .into_owned();
                run_smoke_ephemeral(
                    root,
                    "m3-handbook-f1",
                    "wide",
                    lang,
                    &[
                        ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &offline_str),
                        ("KESTIC_SMOKE_URL_LOG", &log_str),
                        ("KESTIC_SMOKE_EXPECTED_URL", &expected_url),
                    ],
                );
            }
            let missing_str = root.join("no-offline-docs").to_string_lossy().into_owned();
            for (lang, web_url) in [
                ("en", "https://swissbite.github.io/kestic/docs/"),
                ("de", "https://swissbite.github.io/kestic/de/docs/"),
                ("de_CH", "https://swissbite.github.io/kestic/de-ch/docs/"),
            ] {
                let log_str = root
                    .join(format!("url-log-web-{lang}.txt"))
                    .to_string_lossy()
                    .into_owned();
                run_smoke_ephemeral(
                    root,
                    "m3-handbook-f1",
                    "wide",
                    lang,
                    &[
                        ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_str),
                        ("KESTIC_SMOKE_URL_LOG", &log_str),
                        ("KESTIC_SMOKE_EXPECTED_URL", web_url),
                    ],
                );
            }
            for (layout, lang, web_url, persistent) in [
                (
                    "wide",
                    "en",
                    "https://swissbite.github.io/kestic/docs/",
                    true,
                ),
                (
                    "wide",
                    "de",
                    "https://swissbite.github.io/kestic/de/docs/",
                    false,
                ),
                (
                    "narrow",
                    "en",
                    "https://swissbite.github.io/kestic/docs/",
                    false,
                ),
            ] {
                let log_str = root
                    .join(format!("url-log-fail-{layout}-{lang}.txt"))
                    .to_string_lossy()
                    .into_owned();
                let env = [
                    ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", missing_str.as_str()),
                    ("KESTIC_SMOKE_URL_LOG", log_str.as_str()),
                    ("KESTIC_SMOKE_EXPECTED_URL", web_url),
                    ("KESTIC_SMOKE_URL_FAIL", "1"),
                ];
                if persistent {
                    run_smoke(
                        root,
                        "m3-handbook-f1",
                        layout,
                        lang,
                        &m3_artifact("handbook-url-dialog", layout, lang),
                        &env,
                    );
                } else {
                    run_smoke_ephemeral(root, "m3-handbook-f1", layout, lang, &env);
                }
            }
            rig.daemon.stop();
        },
    );
}

#[test]
fn overview_shows_no_percentage_while_scanning_and_percentage_afterwards() {
    run_isolated_test(
        "overview_shows_no_percentage_while_scanning_and_percentage_afterwards",
        "KESTIC_M3_GUI_PROGRESS_INNER",
        |root| {
            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
            let wrapper = &rig.wrapper;
            let dest = rig.add_destination("Progress Vault", |_| {});
            let docs_id = rig
                .add_backup_to(&dest, "Docs", |b| b.run_conditions = no_run_conditions())
                .id;
            let scanning_line = concat!(
                r#"{"message_type":"status","percent_done":0.99,"total_files":4000,"#,
                r#""files_done":3500,"total_bytes":5000000000,"bytes_done":4900000000}"#,
                "\n",
            );
            for (phase, scenario, name) in [
                (
                    RunProgressPhase::Scanning,
                    "m3-overview-progress-scanning",
                    "overview-progress-scanning",
                ),
                (
                    RunProgressPhase::ScanFinished,
                    "m3-overview-progress-percent",
                    "overview-progress-percent",
                ),
            ] {
                if phase == RunProgressPhase::Scanning {
                    wrapper.hold_with_output("backup", scanning_line);
                } else {
                    wrapper.hold("backup");
                }
                rig.daemon
                    .client
                    .start_backup(docs_id.as_str())
                    .expect("start Docs");
                wait_for_state(&rig.daemon.client, Duration::from_secs(20), name, |s| {
                    s.overall
                        .active_run_progress
                        .as_ref()
                        .is_some_and(|p| p.phase == phase && p.bytes_done > 0)
                });
                let langs: &[&str] = if phase == RunProgressPhase::ScanFinished {
                    &["en", "de", "de_CH"]
                } else {
                    &["en", "de"]
                };
                for &lang in langs {
                    run_smoke(
                        root,
                        scenario,
                        "wide",
                        lang,
                        &m3_artifact(name, "wide", lang),
                        &[],
                    );
                }
                wrapper.release("backup");
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(30),
                    "run done",
                    |s| backup_summary(s, &docs_id).active_run.is_none(),
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M9-155-3 (b, c, e): running backup with 3 live stderr errors displays «3 errors» /
/// «3 Fehler» on the Overview card and headline in EN/DE, wide/narrow.
#[test]
fn ac_m9_155_3_overview_backup_live_error_count_smoke() {
    run_isolated_test(
        "ac_m9_155_3_overview_backup_live_error_count_smoke",
        "KESTIC_AC_M9_155_3_BACKUP_SMOKE_INNER",
        |root| {
            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
            let wrapper = &rig.wrapper;
            let dest = rig.add_destination("Progress Vault", |_| {});
            let docs_id = rig
                .add_backup_to(&dest, "Docs", |b| b.run_conditions = no_run_conditions())
                .id;
            let stdout_line = concat!(
                r#"{"message_type":"status","percent_done":0.25,"files_done":3,"#,
                r#""bytes_done":1048576,"total_bytes":4194304,"seconds_elapsed":1,"seconds_remaining":30}"#,
                "\n",
            );
            let stderr_lines = concat!(
                r#"{"message_type":"error","error":{"message":"open /a: permission denied"},"during":"archival","item":"/a"}"#,
                "\n",
                r#"{"message_type":"error","error":{"message":"open /b: permission denied"},"during":"archival","item":"/b"}"#,
                "\n",
                r#"{"message_type":"error","error":{"message":"open /c: permission denied"},"during":"archival","item":"/c"}"#,
                "\n",
            );
            wrapper.hold_with_output_and_stderr("backup", stdout_line, stderr_lines);
            rig.daemon
                .client
                .start_backup(docs_id.as_str())
                .expect("start Docs");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "errors == 3",
                |s| {
                    s.overall
                        .active_run_progress
                        .as_ref()
                        .is_some_and(|p| p.errors == 3 && p.phase == RunProgressPhase::ScanFinished)
                },
            );
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                run_smoke(
                    root,
                    "m3-overview-progress-errors",
                    layout,
                    lang,
                    &m3_artifact("overview-progress-errors", layout, lang),
                    &[],
                );
            }
            wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "run done",
                |s| backup_summary(s, &docs_id).active_run.is_none(),
            );
            rig.daemon.stop();
        },
    );
}

#[test]
fn overview_narrow_stays_one_column_and_wraps_progress_text() {
    run_isolated_test(
        "overview_narrow_stays_one_column_and_wraps_progress_text",
        "KESTIC_M3_GUI_NARROW_PROGRESS_INNER",
        |root| {
            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
            let wrapper = &rig.wrapper;
            let dest = rig.add_destination("Progress Vault", |_| {});
            let docs_id = rig
                .add_backup_to(&dest, "Docs", |b| b.run_conditions = no_run_conditions())
                .id;
            let long_dir = root.join(format!("src-{}", "very-long-archive-segment-".repeat(6)));
            let _photos_id =
                add_folder_backup(&rig.daemon.client, &long_dir, &dest.id, "Photos", |b| {
                    b.run_conditions = no_run_conditions();
                })
                .id;
            let long_status_line = concat!(
                r#"{"message_type":"status","percent_done":0.997,"files_done":12000,"#,
                r#""bytes_done":322500000000,"total_bytes":323400000000,"#,
                r#""seconds_elapsed":600,"seconds_remaining":3599}"#,
                "\n",
            );
            wrapper.hold_with_output("backup", long_status_line);
            rig.daemon
                .client
                .start_backup(docs_id.as_str())
                .expect("start Docs");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "narrow-progress",
                |s| {
                    s.overall.active_run_progress.as_ref().is_some_and(|p| {
                        p.phase == RunProgressPhase::ScanFinished && p.bytes_done > 0
                    })
                },
            );
            for lang in ["en", "de"] {
                run_smoke(
                    root,
                    "m3-overview-narrow-progress",
                    "narrow",
                    lang,
                    &m3_artifact("overview-narrow-progress", "narrow", lang),
                    &[],
                );
            }
            wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "run done",
                |s| backup_summary(s, &docs_id).active_run.is_none(),
            );
            rig.daemon.stop();
        },
    );
}

struct PauseAllFixture {
    rig: DaemonRig,
    _fakes: StdFakes,
    docs_id: BackupId,
    locked_id: BackupId,
    locked_run_id: RunId,
}

fn pause_all_fixture(root: &Path) -> PauseAllFixture {
    let start = datetime!(2026-12-01 10:00:00 UTC);
    let seed_clock = FakeClock::new(start);
    let dest = Destination::new(
        "Local Vault",
        DestinationKind::Local {
            path: root.join("repo-local-vault"),
        },
    )
    .expect("dest");
    let locked = Backup::new(
        "Locked Docs",
        Source::folder(make_source(root, "locked")),
        dest.id.clone(),
    )
    .expect("locked");
    let mut err_run = Run::new_backup(&seed_clock, &locked).expect("err run");
    err_run.set_summary_message(Some("wrong password or no key found".to_string()));
    err_run
        .finish_error(&seed_clock, Some(12), None)
        .expect("finish error");
    {
        let mut history =
            RunHistory::open(&root.join("state").join("kestic")).expect("open history");
        history.upsert_run(&err_run, &[]).expect("seed exit 12");
    }
    let fakes = gui_fakes(false, &["HomeWifi"]);
    let rig = start_rig(root, start, false);
    connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
    let docs_id = rig
        .add_backup_to(&dest, "Documents", |b| {
            b.run_conditions = no_run_conditions();
        })
        .id;
    let offline = Backup::new(
        "Offline Media",
        Source::folder(root.join("src-missing")),
        dest.id,
    )
    .expect("offline");
    rig.daemon.client.add_backup(&offline).expect("add offline");
    rig.daemon.client.add_backup(&locked).expect("add locked");
    let locked_id = locked.id;
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(5),
        "locked error",
        |s| backup_summary(s, &locked_id).has_error,
    );
    PauseAllFixture {
        rig,
        _fakes: fakes,
        docs_id,
        locked_id,
        locked_run_id: err_run.id().clone(),
    }
}

/// Consolidated `pause_all_fixture` suite:
/// - AC-M3-08-6 (b): «Back Up All Now» starts only the startable backup and names skipped ones.
/// - AC-M3-14-4 (global): pause menu with four choices, localized pause line and resume button.
#[test]
fn m3_08_6_and_m3_14_4_back_up_all_and_global_pause() {
    run_isolated_test(
        "m3_08_6_and_m3_14_4_back_up_all_and_global_pause",
        "KESTIC_M3_GUI_PAUSE_ALL_INNER",
        |root| {
            let fixture = pause_all_fixture(root);
            let client = &fixture.rig.daemon.client;
            for (lang, persistent) in [("en", true), ("de", false)] {
                if persistent {
                    run_smoke(
                        root,
                        "m3-overview-start-all",
                        "wide",
                        lang,
                        &m3_artifact("overview-start-all", "wide", lang),
                        &[],
                    );
                } else {
                    run_smoke_ephemeral(root, "m3-overview-start-all", "wide", lang, &[]);
                }
                let state = wait_for_state(client, Duration::from_secs(20), "idle", |s| {
                    backup_summary(s, &fixture.docs_id).active_run.is_none()
                        && backup_summary(s, &fixture.docs_id)
                            .last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                let locked_run = backup_summary(&state, &fixture.locked_id).last_run.as_ref();
                assert_eq!(
                    locked_run.map(|r| r.id().clone()),
                    Some(fixture.locked_run_id.clone()),
                    "(a) the permanent-error backup must not start a new run"
                );
            }
            run_smoke(
                root,
                "m3-overview-pause",
                "wide",
                "en",
                &m3_artifact("overview-pause", "wide", "en"),
                &[],
            );
            run_smoke_ephemeral(root, "m3-overview-pause", "wide", "de", &[]);
            fixture.rig.daemon.stop();
        },
    );
}

/// AC-M3-08-5 (overview and detail) and the manual override of unmet run conditions.
#[test]
fn m3_08_5_exit12_replaces_back_up_now_in_overview_and_detail() {
    run_isolated_test(
        "m3_08_5_exit12_replaces_back_up_now_in_overview_and_detail",
        "KESTIC_M3_GUI_EXIT12_INNER",
        |root| {
            let clock_start = datetime!(2026-12-01 10:55:00 UTC);
            let clock = FakeClock::new(clock_start);
            let dest = Destination::new(
                "Locked Vault",
                DestinationKind::Local {
                    path: root.join("repo-locked"),
                },
            )
            .expect("dest");
            let mut b0 = Backup::new(
                "Encrypted Docs",
                Source::folder(make_source(root, "exit12")),
                dest.id.clone(),
            )
            .expect("b0");
            b0.schedule = Schedule::ManualOnly;
            let b0_id = b0.id.clone();
            let mut err_run = Run::new_backup(&clock, &b0).expect("err run");
            err_run.set_summary_message(Some("wrong password or no key found".to_string()));
            err_run
                .finish_error(&clock, Some(12), None)
                .expect("finish error");
            {
                let mut history =
                    RunHistory::open(&root.join("state").join("kestic")).expect("open history");
                history.upsert_run(&err_run, &[]).expect("seed exit 12");
            }
            let _fakes = gui_fakes(true, &["HomeWifi"]);
            let rig = start_rig(root, clock_start, true);
            connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
            rig.daemon.client.add_backup(&b0).expect("add b0");
            let b1_id = rig.add_backup_to(&dest, "Battery Backup", |_| {}).id;
            rig.clock.set(datetime!(2026-12-01 11:05:00 UTC));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(5),
                "exit12 + on_battery",
                |s| {
                    backup_summary(s, &b0_id)
                        .error_action
                        .map(kestic_core::restic::RecoveryAction::as_str)
                        == Some("update_stored_password")
                        && backup_summary(s, &b1_id)
                            .pending_primary_code
                            .map(kestic_i18n::codes::PendingReasonCode::as_str)
                            == Some("on_battery")
                },
            );
            run_smoke(
                root,
                "m3-exit12-and-condition-override",
                "wide",
                "en",
                &m3_artifact("condition-override", "wide", "en"),
                &[],
            );
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "override ran",
                |s| {
                    backup_summary(s, &b1_id).active_run.is_none()
                        && backup_summary(s, &b1_id)
                            .last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            rig.daemon.stop();
        },
    );
}

fn back_up_wait(rig: &DaemonRig, id: &BackupId, what: &str) {
    rig.daemon
        .client
        .start_backup(id.as_str())
        .expect("start backup");
    wait_for_state(&rig.daemon.client, Duration::from_secs(30), what, |s| {
        let summary = backup_summary(s, id);
        summary.active_run.is_none()
            && summary
                .last_run
                .as_ref()
                .is_some_and(|run| run.status() == RunStatus::Ok)
    });
}

fn smoke_wide(root: &Path, scene: &str, shot: &str, lang: &str, env: &[(&str, &str)]) {
    run_smoke(
        root,
        scene,
        "wide",
        lang,
        &format!("target/smoke-artifacts/{shot}-wide-{lang}.png"),
        env,
    );
}

/// AC-M6-43-1: headline names the older successful backup time. English and German.
#[test]
fn ac_m6_43_1_headline_names_when_all_data_was_last_safe() {
    run_isolated_test(
        "ac_m6_43_1_headline_names_when_all_data_was_last_safe",
        "KESTIC_M6_43_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let first = datetime!(2026-12-01 10:00:00 UTC);
            let rig = start_rig(root, first, false);
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
            let photos = rig.add_backup_to(&dest, "Photos", |b| {
                b.run_conditions = no_run_conditions();
            });
            back_up_wait(&rig, &home.id, "Home ran");
            rig.clock.set(datetime!(2026-12-01 10:30:00 UTC));
            back_up_wait(&rig, &photos.id, "Photos ran");
            let oldest = first.unix_timestamp().to_string();
            for lang in ["en", "de"] {
                smoke_wide(
                    root,
                    "m6-overview-last-safe",
                    "m6-overview-last-safe",
                    lang,
                    &[("KESTIC_SMOKE_OLDEST_SUCCESS", &oldest)],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-43-2, AC-M6-43-5: manual-only hint and its threshold in settings. English and German.
#[test]
fn ac_m6_43_2_manual_only_hint_on_the_card_and_its_threshold() {
    run_isolated_test(
        "ac_m6_43_2_manual_only_hint_on_the_card_and_its_threshold",
        "KESTIC_M6_43_2_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
            let dest = rig.add_destination("NAS", |_| {});
            let manual = rig.add_backup_to(&dest, "Manual", |b| {
                b.run_conditions = no_run_conditions();
                b.schedule = Schedule::ManualOnly;
            });
            back_up_wait(&rig, &manual.id, "Manual ran");
            rig.clock.set(datetime!(2026-12-06 10:00:00 UTC));
            for lang in ["en", "de"] {
                smoke_wide(
                    root,
                    "m6-overview-manual-hint",
                    "m6-overview-manual-hint",
                    lang,
                    &[],
                );
            }
            rig.daemon.stop();
        },
    );
}

fn reasons_rig(root: &Path) -> (DaemonRig, StdFakes) {
    let fakes = gui_fakes(true, &["HomeWifi"]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    let dest = rig.add_destination("NAS", |_| {});
    let photos = rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = no_run_conditions();
    });
    rig.clock.set(datetime!(2026-12-04 10:00:00 UTC));
    let laptop = rig.add_backup_to(&dest, "Laptop", |_| {});
    let home = rig.add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
    rig.clock.set(datetime!(2026-12-04 12:05:00 UTC));
    back_up_wait(&rig, &home.id, "Home ran");
    fs::remove_dir_all(root.join("src-Photos")).expect("remove the source of Photos");
    rig.daemon
        .client
        .check_availability(true)
        .expect("check availability");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(10),
        "Photos overdue without its source, Laptop waiting for AC power",
        |s| {
            let p = backup_summary(s, &photos.id);
            p.is_overdue
                && !p.availability.available
                && backup_summary(s, &laptop.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("on_battery")
        },
    );
    (rig, fakes)
}

/// AC-M6-43-4 (a): reasons of waiting backups and disabled buttons as text lines (EN/DE, light & dark).
#[test]
fn ac_m6_43_4_reasons_are_text_lines() {
    run_isolated_test(
        "ac_m6_43_4_reasons_are_text_lines",
        "KESTIC_M6_43_4_INNER",
        |root| {
            let (rig, _fakes) = reasons_rig(root);
            // AC-M9-217-2 (b): renders wide EN + DE light & dark overview screenshots (`1180x740`).
            for lang in ["en", "de"] {
                smoke_wide(
                    root,
                    "m6-overview-reasons",
                    "m6-overview-reasons",
                    lang,
                    &[],
                );
                assert_smoke_png(
                    &format!("target/smoke-artifacts/m6-overview-reasons-wide-{lang}.png"),
                    (1180, 740),
                );
            }
            let cfg_dir = IsolatedEnv::adopt(root).cfg;
            set_dark_theme(&cfg_dir, true);
            for lang in ["en", "de"] {
                smoke_wide(
                    root,
                    "m6-overview-reasons",
                    "m6-overview-reasons-dark",
                    lang,
                    &[DARK_ICON_THEME_ENV],
                );
                assert_smoke_png(
                    &format!("target/smoke-artifacts/m6-overview-reasons-dark-wide-{lang}.png"),
                    (1180, 740),
                );
            }
            set_dark_theme(&cfg_dir, false);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-43-3: «Back Up All Now» names reasons and fixes for skipped backups. English and German.
#[test]
fn ac_m6_43_3_start_all_names_reasons_and_fixes() {
    run_isolated_test(
        "ac_m6_43_3_start_all_names_reasons_and_fixes",
        "KESTIC_M6_43_3_INNER",
        |root| {
            let (rig, _fakes) = reasons_rig(root);
            for lang in ["en", "de"] {
                smoke_wide(
                    root,
                    "m6-overview-start-all",
                    "m6-overview-start-all",
                    lang,
                    &[],
                );
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(30),
                    "no run active",
                    |s| s.backups.iter().all(|b| b.active_run.is_none()),
                );
            }
            rig.daemon.stop();
        },
    );
}

fn opens_on_focus(lines: &[&str], line: usize) -> bool {
    let binding = lines[line];
    if binding.contains("visualFocus") || binding.contains("activeFocus") {
        return true;
    }
    let block_start = lines[..line]
        .iter()
        .rposition(|l| l.trim_end().ends_with('{'))
        .unwrap_or(0);
    lines[block_start..line]
        .iter()
        .any(|l| l.contains("display: Controls.AbstractButton.IconOnly"))
}

/// AC-M6-43-4 (b): every tooltip that opens on hover also opens on keyboard focus.
#[test]
fn ac_m6_43_4_tooltips_open_on_focus() {
    let mut hover_only = Vec::new();
    let mut hover_tooltips = 0;
    for path in files_with_ext(&workspace_root().join("gui/src"), "qml") {
        let text = fs::read_to_string(&path).expect("read QML file");
        let lines: Vec<&str> = text.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            if l.contains("ToolTip.visible:") && l.contains("hovered") {
                hover_tooltips += 1;
                if !opens_on_focus(&lines, i) {
                    hover_only.push(format!("{}:{}: {}", path.display(), i + 1, l.trim()));
                }
            }
        }
    }
    assert!(hover_tooltips > 0, "the scan finds the hover tooltips");
    assert!(
        hover_only.is_empty(),
        "(b) tooltips open on hover only: {hover_only:#?}"
    );
    let shortcuts = fs::read_to_string(workspace_root().join("gui/src/window/WindowShortcuts.qml"))
        .expect("read WindowShortcuts");
    assert!(
        shortcuts.contains("objectName: \"keyboardFocusToolTip\""),
        "(b) the window shows the tooltip of an icon-only button on keyboard focus"
    );
}

/// AC-M6-42-1 (e, f): card of a backup whose last snapshot was forgotten outside Kestic.
#[test]
fn ac_m6_42_1_e_card_names_the_missing_snapshot_and_offers_back_up_now() {
    run_isolated_test(
        "ac_m6_42_1_e_card_names_the_missing_snapshot_and_offers_back_up_now",
        "KESTIC_M6_42_1_E_GUI_INNER",
        |root| {
            let variant = latest_variant();
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-05 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let rig = smoke_rig.rig;
            let repo = root.join("repo-NAS");
            let (dest, password) = common::fixtures::add_local_destination(
                &rig.daemon.client,
                &variant.bin,
                &repo,
                "NAS",
                |_| {},
            );
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
            });
            let client = &rig.daemon.client;
            let nine_days_ago = (datetime!(2026-12-05 10:00:00 UTC) - time::Duration::days(9))
                .format(&format_description!(
                    "[year]-[month]-[day] [hour]:[minute]:[second]"
                ))
                .expect("format snapshot time");
            let out = restic_cmd(&variant.bin, &repo, &password)
                .args([
                    "backup",
                    "--no-cache",
                    "--time",
                    &nine_days_ago,
                    "--tag",
                    &home.tag(),
                ])
                .arg(root.join(&rig.sub).join("src-Home"))
                .output()
                .expect("run restic backup");
            assert!(out.status.success(), "restic backup of the older snapshot");
            client.start_backup(home.id.as_str()).expect("start backup");
            let state = wait_for_state(client, Duration::from_secs(30), "Home ran", |s| {
                backup_summary(s, &home.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == RunStatus::Ok)
            });
            let snapshot = backup_summary(&state, &home.id)
                .last_run
                .as_ref()
                .and_then(|r| r.stats())
                .and_then(|s| s.snapshot_id.clone())
                .expect("the run recorded its snapshot");
            let out = restic_cmd(&variant.bin, &repo, &password)
                .args(["forget", "--no-cache", snapshot.as_str()])
                .output()
                .expect("run restic forget");
            assert!(out.status.success(), "restic forget");
            client
                .list_backup_snapshots(home.id.as_str())
                .expect("ListBackupSnapshots");
            let state = client.get_state().expect("GetState");
            let summary = backup_summary(&state, &home.id);
            assert!(
                summary.last_snapshot_missing,
                "the daemon marked the snapshot missing"
            );
            let shown = summary
                .last_success_at_unix
                .expect("(f) the older snapshot is still there and gives the time");
            assert_eq!(
                shown,
                remaining_snapshot_time(&variant.bin, &repo, &password),
                "(f) the time is that of the older snapshot, still in the destination"
            );
            assert_ne!(
                shown,
                datetime!(2026-12-05 10:00:00 UTC).unix_timestamp(),
                "(f) not that of the run in the history (the daemon's clock)"
            );
            let scene = "m6-overview-snapshot-missing";
            for lang in ["en", "de"] {
                smoke_wide(root, scene, scene, lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

fn remaining_snapshot_time(restic: &Path, repo: &Path, password: &str) -> i64 {
    let out = restic_cmd(restic, repo, password)
        .args(["snapshots", "--json", "--no-cache"])
        .output()
        .expect("run restic snapshots");
    assert!(out.status.success(), "restic snapshots");
    let listed: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).expect("snapshot list JSON");
    assert_eq!(listed.len(), 1, "one snapshot left");
    let time = listed[0]["time"].as_str().expect("snapshot time");
    OffsetDateTime::parse(time, &Rfc3339)
        .expect("RFC 3339 snapshot time")
        .unix_timestamp()
}

/// Issue #555: reachable refresh action on `OverviewPage` when a destination is unreachable.
#[test]
fn m8_s555_overview_unreachable_refresh_smoke() {
    run_isolated_test(
        "m8_s555_overview_unreachable_refresh_smoke",
        "KESTIC_M8_555_GUI_INNER",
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
                let smoke_rig =
                    GuiSmokeRig::start_with(&sub_root, datetime!(2026-12-14 10:00:00 UTC), |o| {
                        o.enable_scheduler = false;
                    });
                let rig = smoke_rig.rig;
                let rest_data = sub_root.join("rest-data");
                let mut rest = RestServerGuard::start_no_auth(&rest_data);
                let rest_port = rest.port;
                let rest_dest = Destination::new(
                    "HomeNAS",
                    DestinationKind::Rest {
                        url: rest.url.clone(),
                        username: None,
                    },
                )
                .expect("rest dest");
                connect_rest_repo(&rig.daemon.client, &variant.bin, &rest, &rest_dest);
                let _bk = rig.add_backup_to(&rest_dest, "Documents", |_| {});
                rest.stop();
                let avail = rig
                    .daemon
                    .client
                    .check_availability(true)
                    .expect("CheckAvailability");
                assert!(avail.destinations.iter().any(|d| !d.reachable));
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(10),
                    "unreachable",
                    |s| s.destinations.iter().any(|d| !d.availability.reachable),
                );
                let restart_req = sub_root.join("restart.req");
                let restart_done = sub_root.join("restart.done");
                let req_bg = restart_req.clone();
                let done_bg = restart_done.clone();
                let restarter = thread::spawn(move || {
                    wait_until_within(Duration::from_secs(20), "restart request", || {
                        req_bg.exists()
                    });
                    let guard = RestServerGuard::start_on_port(&rest_data, rest_port, None);
                    fs::write(&done_bg, b"ok").expect("write restart done");
                    guard
                });
                let scene = "m8-s555-unreachable-refresh";
                let req_str = restart_req.to_string_lossy().into_owned();
                let done_str = restart_done.to_string_lossy().into_owned();
                run_smoke(
                    &sub_root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[
                        ("KESTIC_SMOKE_RESTART_REQ", req_str.as_str()),
                        ("KESTIC_SMOKE_RESTART_DONE", done_str.as_str()),
                    ],
                );
                let _restarted_rest = restarter.join().expect("restarter thread");
                rig.daemon.stop();
            }
        },
    );
}
