// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Comprehensive offscreen GUI smoke suite for Milestone M3 (`M3-S01`–`M3-S14`).
//!
//! Each test runs isolated via [`common::run_isolated_test`] with its own private
//! `dbus-daemon` with a headless keyring, `XDG_*` directories, injectable D-Bus system
//! fakes (`FakeUPowerHandle`, `FakeNetworkManagerHandle`), `FakeClock`, and `kestic --smoke-m1`,
//! verifying UI state, keyboard navigation, accessibility labels, screenshots in EN/DE and
//! wide/narrow layouts, and persisted `config.toml` / daemon behavior.

use crate::common;

use common::revision::UpdateNow;

use common::m3::{
    FakeSetup, M3Rig, StdFakes, add_folder_backup, backup_summary, connect_local_repo,
    connect_rest_repo, latest_variant, no_run_conditions as no_conditions, wait_for_state,
};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::model::{
    Backup, BackupId, CheckSummary, Destination, DestinationKind, MaintenanceEntrySchedule,
    MaintenanceForget, MaintenanceSchedule, MaintenanceStats, Run, RunConditions, RunId, RunStatus,
    Schedule, Source, TimeOfDay,
};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_BUS_NAME, RunProgressPhase};
use kestic_test_support::config::load_config;
use kestic_test_support::tools::RestServerGuard;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use time::macros::datetime;

fn run_m3_gui_smoke(root: &Path, scenario: &str, layout: &str, lang: &str, screenshot_rel: &str) {
    run_m3_gui_smoke_with_env(root, scenario, layout, lang, screenshot_rel, &[]);
}

fn run_m3_gui_smoke_with_env(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, screenshot_rel, &[], extra_env);
}

fn run_m3_gui_smoke_ephemeral(root: &Path, scenario: &str, layout: &str, lang: &str) {
    run_m3_gui_smoke_ephemeral_with_env(root, scenario, layout, lang, &[]);
}

fn run_m3_gui_smoke_ephemeral_with_env(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], extra_env);
}

/// Notification, StatusNotifierWatcher, UPower and NetworkManager fakes (active network
/// `HomeWifi`) every GUI smoke daemon needs on the session bus.
fn gui_fakes(on_battery: bool, known_networks: &[&str]) -> StdFakes {
    StdFakes::start_with(FakeSetup {
        on_battery,
        active_network: Some("HomeWifi"),
        known_networks,
        ..FakeSetup::default()
    })
}

/// Daemon on the real bus name the GUI process connects to, in the sandbox `root` itself.
fn start_rig(root: &Path, start: time::OffsetDateTime, enable_scheduler: bool) -> M3Rig {
    M3Rig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, start, |o| {
        o.enable_scheduler = enable_scheduler;
    })
}

fn make_source(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(format!("src-{}", name.replace(' ', "-")));
    fs::create_dir_all(&dir).expect("mkdir source");
    fs::write(dir.join("note.txt"), name.as_bytes()).expect("write source file");
    dir
}

fn smoke_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m3-{name}-{layout}-{lang}.png")
}

fn saved_backup(rig: &M3Rig, id: &BackupId) -> Backup {
    load_config(&rig.daemon.config_path)
        .expect("load config")
        .backups
        .into_iter()
        .find(|b| &b.id == id)
        .expect("saved backup present")
}

/// Overview with three backups on one destination: «Docs OK» backed up, «Docs Pending» waiting
/// for AC power (on battery) and «Docs Overdue» overdue. Keep the fakes alive with the rig.
fn status_rows_env(root: &Path) -> (M3Rig, StdFakes) {
    let fakes = gui_fakes(true, &["HomeWifi"]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    let dest = rig.add_destination("Status Vault", |_| {});
    let overdue_id = rig
        .add_backup_to(&dest, "Docs Overdue", |b| {
            b.run_conditions = no_conditions();
        })
        .id;

    rig.clock.set(datetime!(2026-12-04 10:00:00 UTC));
    let ok_id = rig
        .add_backup_to(&dest, "Docs OK", |b| b.run_conditions = no_conditions())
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
                run_m3_gui_smoke(
                    root,
                    "m3-overview-status-rows",
                    layout,
                    lang,
                    &smoke_artifact("overview-status", layout, lang),
                );
            }
            run_m3_gui_smoke_ephemeral(root, "m3-overview-status-rows", "narrow", "en");

            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral(root, "m3-main-menu-configured", "wide", lang);
            }

            let offline_dir = root.join("offline-docs");
            for prefix in ["", "de/", "de-ch/"] {
                fs::create_dir_all(offline_dir.join(format!("{prefix}troubleshooting")))
                    .expect("mkdir troubleshooting");
                fs::create_dir_all(offline_dir.join(format!("{prefix}guides/custom-certificate")))
                    .expect("mkdir custom-certificate");
                fs::write(
                    offline_dir.join(format!("{prefix}index.html")),
                    "<html></html>",
                )
                .expect("write index");
                fs::write(
                    offline_dir.join(format!("{prefix}troubleshooting/index.html")),
                    "<html></html>",
                )
                .expect("write troubleshooting");
                fs::write(
                    offline_dir.join(format!("{prefix}guides/custom-certificate/index.html")),
                    "<html></html>",
                )
                .expect("write custom-certificate");
            }

            let offline_str = offline_dir.to_string_lossy().into_owned();
            for (lang, expected_offline_url) in [
                ("en", format!("file://{offline_str}/index.html")),
                ("de", format!("file://{offline_str}/de/index.html")),
                ("de_CH", format!("file://{offline_str}/de-ch/index.html")),
            ] {
                let log_offline = root.join(format!("url-log-offline-{lang}.txt"));
                let log_offline_str = log_offline.to_string_lossy().into_owned();
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-handbook-f1",
                    "wide",
                    lang,
                    &[
                        ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &offline_str),
                        ("KESTIC_SMOKE_URL_LOG", &log_offline_str),
                        ("KESTIC_SMOKE_EXPECTED_URL", &expected_offline_url),
                    ],
                );
            }

            let missing_dir = root.join("no-offline-docs");
            let missing_str = missing_dir.to_string_lossy().into_owned();
            for (lang, web_url) in [
                ("en", "https://swissbite.github.io/kestic/docs/"),
                ("de", "https://swissbite.github.io/kestic/de/docs/"),
                ("de_CH", "https://swissbite.github.io/kestic/de-ch/docs/"),
            ] {
                let log_web = root.join(format!("url-log-web-{lang}.txt"));
                let log_web_str = log_web.to_string_lossy().into_owned();
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-handbook-f1",
                    "wide",
                    lang,
                    &[
                        ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_str),
                        ("KESTIC_SMOKE_URL_LOG", &log_web_str),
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
                let log_fail = root.join(format!("url-log-fail-{layout}-{lang}.txt"));
                let log_fail_str = log_fail.to_string_lossy().into_owned();
                let env = [
                    ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", missing_str.as_str()),
                    ("KESTIC_SMOKE_URL_LOG", log_fail_str.as_str()),
                    ("KESTIC_SMOKE_EXPECTED_URL", web_url),
                    ("KESTIC_SMOKE_URL_FAIL", "1"),
                ];
                if persistent {
                    run_m3_gui_smoke_with_env(
                        root,
                        "m3-handbook-f1",
                        layout,
                        lang,
                        &smoke_artifact("handbook-url-dialog", layout, lang),
                        &env,
                    );
                } else {
                    run_m3_gui_smoke_ephemeral_with_env(root, "m3-handbook-f1", layout, lang, &env);
                }
            }

            rig.daemon.stop();
        },
    );
}

/// Overview of a running backup (`docs/spec/ui/hauptbereiche.md`, restic-integration
/// «Fortschritt beim Sichern»): while restic still finds files, (a) the card shows a bar without
/// end point and the amount looked through and (b) the headline names no percentage; after the
/// search (c) the card shows percentage, amount and time left and (d) the headline the
/// percentage. The C++ scenarios check each text; screenshots in English and German.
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
                .add_backup_to(&dest, "Docs", |b| b.run_conditions = no_conditions())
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
                    run_m3_gui_smoke(
                        root,
                        scenario,
                        "wide",
                        lang,
                        &smoke_artifact(name, "wide", lang),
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
                .add_backup_to(&dest, "Docs", |b| b.run_conditions = no_conditions())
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
                run_m3_gui_smoke(
                    root,
                    "m3-overview-progress-errors",
                    layout,
                    lang,
                    &smoke_artifact("overview-progress-errors", layout, lang),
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

/// #652: In a tall narrow window (no vertical scrollbar) with >=2 backups, Overview stays
/// 1-column and `cardActiveProgressLabel` wraps inside its card without overflowing; in compact
/// 2-column mode (~680x900) the long progress text wraps without overflowing the card.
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
                .add_backup_to(&dest, "Docs", |b| b.run_conditions = no_conditions())
                .id;
            let long_dir = root.join(format!("src-{}", "very-long-archive-segment-".repeat(6)));
            let _photos_id =
                add_folder_backup(&rig.daemon.client, &long_dir, &dest.id, "Photos", |b| {
                    b.run_conditions = no_conditions();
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
                run_m3_gui_smoke(
                    root,
                    "m3-overview-narrow-progress",
                    "narrow",
                    lang,
                    &smoke_artifact("overview-narrow-progress", "narrow", lang),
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

/// Overview with a seeded permanent-error backup (Exit 12), an unavailable-source backup and a
/// startable backup; «Back Up All Now» must skip the first two.
struct PauseAllFixture {
    rig: M3Rig,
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
    // Backup with a permanent error (Exit 12): seeded in the run history BEFORE the
    // daemon starts so it loads `has_error` cleanly; «Back Up All Now» must skip it.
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
        .add_backup_to(&dest, "Documents", |b| b.run_conditions = no_conditions())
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
                    run_m3_gui_smoke(
                        root,
                        "m3-overview-start-all",
                        "wide",
                        lang,
                        &smoke_artifact("overview-start-all", "wide", lang),
                    );
                } else {
                    run_m3_gui_smoke_ephemeral(root, "m3-overview-start-all", "wide", lang);
                }
                // (a) only the third backup (`Documents`) was started, the skipped ones were not.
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
            run_m3_gui_smoke(
                root,
                "m3-overview-pause",
                "wide",
                "en",
                &smoke_artifact("overview-pause", "wide", "en"),
            );
            run_m3_gui_smoke_ephemeral(root, "m3-overview-pause", "wide", "de");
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
            // Seed the Exit-12 run BEFORE the daemon starts so it loads `has_error` cleanly.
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

            // On battery at 100%: Backup 1 (default conditions) is waiting for AC power.
            let _fakes = gui_fakes(true, &["HomeWifi"]);
            let rig = start_rig(root, clock_start, true);
            connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
            rig.daemon.client.add_backup(&b0).expect("add b0");
            let b1_id = rig.add_backup_to(&dest, "Battery Backup", |_| {}).id;
            // Past 12:00 CET (11:00 UTC) so b1 evaluates as waiting (`on_battery`).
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

            run_m3_gui_smoke(
                root,
                "m3-exit12-and-condition-override",
                "wide",
                "en",
                &smoke_artifact("condition-override", "wide", "en"),
            );
            // The manual override really ran Backup 1.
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

/// One editor fixture: a single default backup (daily 12:00, AC power + network) on a vault
/// with the known networks `HomeWifi` and `OfficeWifi`.
/// Editor fixture on a REST destination (local `rest-server`): network run conditions only
/// apply to network destinations, so the run-condition editor tests use one.
fn network_editor_env(root: &Path) -> (M3Rig, StdFakes, RestServerGuard, BackupId) {
    let fakes = gui_fakes(false, &["HomeWifi", "OfficeWifi"]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
    let dest = Destination::new(
        "Network Vault",
        DestinationKind::Rest {
            url: server.url.clone(),
            username: None,
        },
    )
    .expect("rest dest");
    connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &server, &dest);
    let id = rig.add_backup_to(&dest, "Documents", |_| {}).id;
    (rig, fakes, server, id)
}

fn editor_env(root: &Path) -> (M3Rig, StdFakes, Destination, BackupId) {
    let fakes = gui_fakes(false, &["HomeWifi", "OfficeWifi"]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    let dest = rig.add_destination("Editor Vault", |_| {});
    let id = rig.add_backup_to(&dest, "Documents", |_| {}).id;
    (rig, fakes, dest, id)
}

/// Consolidated schedule editor suite on one shared `editor_env`:
/// - AC-M3-14-1: preselects daily 12:00 and offers all frequencies (keeps canonical
///   `m3-schedule-defaults-wide-en.png` referenced by `packaging/screenshots.tsv`).
/// - AC-M3-14-2, AC-M3-14-6, AC-M6-34-3 (a): blocks invalid input (no weekday / every 0 days),
///   keyboard-operable, core's default/range; invalid input never reaches `config.toml`.
/// - AC-M3-14-8 (d), AC-M3-14-9, AC-M6-34-2 (c), AC-M6-34-4 (b): asks before leaving, discard
///   keeps config, save persists `EveryNDays(4)`.
#[test]
fn m3_14_1_2_6_8_9_schedule_editor_suite() {
    run_isolated_test(
        "m3_14_1_2_6_8_9_schedule_editor_suite",
        "KESTIC_M3_GUI_SCHED_DEFAULTS_INNER",
        |root| {
            let (rig, _fakes, _dest, id) = editor_env(root);
            assert_eq!(
                saved_backup(&rig, &id).schedule,
                Schedule::Daily {
                    time: TimeOfDay::NOON,
                },
                "AC-M3-14-1: a new backup starts with daily 12:00"
            );
            // AC-M3-14-1 defaults (EN screenshot is canonical in packaging/screenshots.tsv).
            for lang in ["en", "de"] {
                run_m3_gui_smoke(
                    root,
                    "m3-schedule-editor-defaults",
                    "wide",
                    lang,
                    &smoke_artifact("schedule-defaults", "wide", lang),
                );
            }
            // AC-M3-14-2, AC-M3-14-6, AC-M6-34-3 (a) validation.
            let before = fs::read(&rig.daemon.config_path).expect("read config");
            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral(root, "m3-schedule-editor-validation", "wide", lang);
            }
            assert_eq!(
                fs::read(&rig.daemon.config_path).expect("read config"),
                before,
                "AC-M3-14-2: invalid or unsaved input must never reach config.toml"
            );
            assert!(matches!(
                saved_backup(&rig, &id).schedule,
                Schedule::Daily { .. }
            ));
            // AC-M3-14-8 (d), AC-M3-14-9 unsaved prompt & save persistence.
            run_m3_gui_smoke_ephemeral(root, "m3-schedule-editor-unsaved", "wide", "en");
            let saved = saved_backup(&rig, &id);
            assert!(
                matches!(
                    saved.schedule,
                    Schedule::EveryNDays {
                        interval_days: 4,
                        time: TimeOfDay::NOON,
                        ..
                    }
                ),
                "AC-M3-14-9: expected EveryNDays(4) persisted: {:?}",
                saved.schedule
            );
            // German pass with the same prompt (labels «Speichern» / «Verwerfen»).
            let mut reset = saved;
            reset.schedule = Schedule::Daily {
                time: TimeOfDay::NOON,
            };
            rig.daemon
                .client
                .update_backup_now(&reset)
                .expect("reset backup");
            run_m3_gui_smoke_ephemeral(root, "m3-schedule-editor-unsaved", "wide", "de");
            assert!(matches!(
                saved_backup(&rig, &id).schedule,
                Schedule::EveryNDays {
                    interval_days: 4,
                    ..
                }
            ));
            rig.daemon.stop();
        },
    );
}

/// Consolidated run-conditions editor suite on one shared daemon:
/// - AC-M3-14-3, AC-M3-14-6: defaults to AC power and network on a network destination.
/// - AC-M3-14-9: asks before leaving, discard keeps config, save persists metered + allowed WiFi.
/// - Acceptance: on a local destination, network conditions are hidden with a hint and not dirty.
#[test]
fn m3_14_3_6_9_conditions_editor_suite() {
    run_isolated_test(
        "m3_14_3_6_9_conditions_editor_suite",
        "KESTIC_M3_GUI_COND_DEFAULTS_INNER",
        |root| {
            let (rig, _fakes, _server, id) = network_editor_env(root);
            assert_eq!(
                saved_backup(&rig, &id).run_conditions,
                RunConditions::default(),
                "AC-M3-14-3: a new backup starts with the default run conditions"
            );
            for lang in ["en", "de"] {
                run_m3_gui_smoke(
                    root,
                    "m3-conditions-editor-defaults",
                    "wide",
                    lang,
                    &smoke_artifact("conditions-defaults", "wide", lang),
                );
            }
            // AC-M3-14-9 unsaved prompt & save persistence.
            run_m3_gui_smoke_ephemeral(root, "m3-conditions-editor-unsaved", "wide", "en");
            let saved = saved_backup(&rig, &id);
            assert!(
                saved.run_conditions.skip_on_metered_network,
                "AC-M3-14-9: expected skip_on_metered_network=true persisted"
            );
            assert_eq!(
                saved.run_conditions.allowed_networks,
                vec!["HomeWifi".to_string()],
                "AC-M3-14-9: expected HomeWifi persisted"
            );
            let mut reset = saved;
            reset.run_conditions = RunConditions::default();
            rig.daemon
                .client
                .update_backup_now(&reset)
                .expect("reset backup");
            run_m3_gui_smoke_ephemeral(root, "m3-conditions-editor-unsaved", "wide", "de");
            assert!(
                saved_backup(&rig, &id)
                    .run_conditions
                    .skip_on_metered_network
            );
            // Local destination check: remove the REST backup and add a single local backup so
            // index 0 is local.
            rig.daemon
                .client
                .remove_backup(id.as_str())
                .expect("remove REST backup");
            let local_dest = rig.add_destination("Local Editor Vault", |_| {});
            rig.add_backup_to(&local_dest, "Local Documents", |_| {});
            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral(root, "m3-conditions-editor-local", "wide", lang);
            }
            rig.daemon.stop();
        },
    );
}

/// Consolidated `editor_env` behavioral/a11y suite on one shared `editor_env`:
/// - AC-M3-14-4 / AC-M3-14-6: backup pause menu offers four choices and works by keyboard.
/// - Finding 2.3: singular list headers (`1 Backup`, `1 Destination`) and remove hint.
/// - Settings dialog: monitoring and notification controls persist.
/// - Editor guard: covers pages above the editor and window close (`[Save]` persists excludes).
/// - AC-M0-11-8: Ctrl+Shift+B in backup detail starts «Back Up Now» (overview starts nothing).
#[test]
fn m3_editor_env_menu_settings_guard_and_shortcut_suite() {
    run_isolated_test(
        "m3_editor_env_menu_settings_guard_and_shortcut_suite",
        "KESTIC_M3_GUI_PAUSE_MENU_INNER",
        |root| {
            let (rig, _fakes, _dest, id) = editor_env(root);

            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral(root, "m3-pause-menu-keyboard", "wide", lang);
                run_m3_gui_smoke_ephemeral(
                    root,
                    "m3-singular-counts-and-remove-hint",
                    "wide",
                    lang,
                );
            }

            run_m3_gui_smoke_ephemeral(root, "m3-settings-monitoring", "wide", "en");
            let saved = load_config(&rig.daemon.config_path).expect("load config");
            assert_eq!(saved.default_overdue_threshold, 4);
            assert!(!saved.notifications.on_overdue);

            run_m3_gui_smoke_ephemeral(root, "m3-editor-guard-paths", "wide", "en");
            assert!(
                saved_backup(&rig, &id).excludes.exclude_caches,
                "(b) [Save] in the prompt persisted the edited exclude rules"
            );

            run_m3_gui_smoke_ephemeral(root, "m3-backup-now-shortcut", "wide", "en");
            rig.daemon.stop();
        },
    );
}

fn saved_maintenance_of(rig: &M3Rig, dest: &Destination) -> MaintenanceSchedule {
    load_config(&rig.daemon.config_path)
        .expect("load config")
        .destinations
        .into_iter()
        .find(|d| d.id == dest.id)
        .expect("saved dest")
        .maintenance
}

/// Consolidated maintenance editor suite on one shared `editor_env`:
/// - AC-M3-14-6 (a)–(c): every control is keyboard-reachable and has an accessible name; a
///   discarded check-frequency and clean-up change is not persisted.
/// - AC-M3-14-5, AC-M3-05-7 (a), AC-M6-34-2 (c), AC-M6-34-4 (b): shows prune preview before
///   confirming; confirmed prune schedule `Daily` is persisted (EN/DE).
#[test]
fn m3_14_5_14_6_05_7_maintenance_editor_suite() {
    run_isolated_test(
        "m3_14_5_14_6_05_7_maintenance_editor_suite",
        "KESTIC_M3_GUI_MAINT_INNER",
        |root| {
            let (rig, _fakes, dest, _id) = editor_env(root);
            // AC-M3-14-6: keyboard navigation, accessible names, and discard leaves config intact.
            let before = saved_maintenance_of(&rig, &dest);
            run_m3_gui_smoke_ephemeral(root, "m3-maintenance-editor-discard", "wide", "en");
            let after = saved_maintenance_of(&rig, &dest);
            assert_eq!(
                after.check, before.check,
                "AC-M3-14-6 (c): discarded check frequency change must NOT be persisted"
            );
            assert_eq!(
                after.prune, before.prune,
                "AC-M3-14-6 (c): discarded clean-up change must NOT be persisted"
            );
            // AC-M3-14-5, AC-M3-05-7 (a): prune preview confirmation persists Daily.
            run_m3_gui_smoke(
                root,
                "m3-maintenance-editor-prune-confirm",
                "wide",
                "en",
                &smoke_artifact("prune-confirm", "wide", "en"),
            );
            let saved = saved_maintenance_of(&rig, &dest);
            assert!(
                matches!(saved.prune, MaintenanceEntrySchedule::Daily { .. }),
                "AC-M3-14-5: expected confirmed prune schedule Daily persisted: {:?}",
                saved.prune
            );
            // German pass on the default schedule.
            rig.daemon
                .client
                .update_destination_maintenance(&dest.id.to_string(), &Default::default())
                .expect("reset maintenance");
            run_m3_gui_smoke_ephemeral(root, "m3-maintenance-editor-prune-confirm", "wide", "de");
            rig.daemon.stop();
        },
    );
}

#[path = "../../../i18n/tests/it/common/language.rs"]
mod language;

/// Every page, editor, wizard, the settings window and «About Kestic», opened in English and in
/// German: (a) the German window shows no English text that has a German translation, (b) every
/// visible text in both languages has short sentences and (c) no technical words. The visible texts per page are
/// kept as review lists (`target/smoke-artifacts/m3-all-pages-texts-<lang>.tsv`). The smoke also
/// checks that the backups list shows exactly the rows of the Rust list model (AC-M0-04-1).
#[test]
fn every_page_shows_simple_texts_in_the_gui_language() {
    run_isolated_test(
        "every_page_shows_simple_texts_in_the_gui_language",
        "KESTIC_M3_GUI_ALL_PAGES_INNER",
        |root| {
            let (rig, _fakes, _dest, _id) = editor_env(root);
            let catalog =
                kestic_test_support::po::catalog(&kestic_test_support::workspace::workspace_root());
            let english_with_translation: std::collections::HashSet<&str> = catalog
                .iter()
                .filter(|e| !e.msgid().is_empty())
                .filter(|e| e.german().iter().any(|de| !e.english().contains(de)))
                .flat_map(|e| e.english().iter().map(String::as_str))
                .collect();
            for lang in ["en", "de"] {
                let dump = root.join(format!("texts-{lang}.tsv"));
                run_m3_gui_smoke_with_env(
                    root,
                    "m3-all-pages-texts",
                    "wide",
                    lang,
                    &smoke_artifact("all-pages", "wide", lang),
                    &[("KESTIC_SMOKE_TEXT_DUMP", dump.to_str().expect("utf-8 path"))],
                );
                let raw = fs::read_to_string(&dump).expect("read text dump");
                fs::copy(
                    &dump,
                    kestic_test_support::workspace::workspace_root().join(format!(
                        "target/smoke-artifacts/m3-all-pages-texts-{lang}.tsv"
                    )),
                )
                .expect("keep text dump as artifact");
                let texts: Vec<(&str, String)> = raw
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(page, t)| (page, t.replace("\\n", "\n")))
                    .collect();
                let pages: std::collections::HashSet<&str> =
                    texts.iter().map(|(p, _)| *p).collect();
                assert_eq!(pages.len(), 21, "{lang}: every page recorded: {pages:?}");
                if lang == "de" {
                    let english: Vec<_> = texts
                        .iter()
                        .filter(|(_, t)| english_with_translation.contains(t.as_str()))
                        .collect();
                    assert!(
                        english.is_empty(),
                        "(a) English texts in the German window: {english:#?}"
                    );
                }
                let long: Vec<_> = texts
                    .iter()
                    .filter(|(_, t)| !language::long_sentences(t).is_empty())
                    .collect();
                assert!(
                    long.is_empty(),
                    "(b) {lang}: sentences longer than {} words: {long:#?}",
                    language::MAX_WORDS_PER_SENTENCE
                );
                let jargon: Vec<_> = texts
                    .iter()
                    .filter(|(_, t)| !language::jargon(t).is_empty())
                    .collect();
                assert!(
                    jargon.is_empty(),
                    "(c) {lang}: technical words: {jargon:#?}"
                );
            }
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
                Source::folder(make_source(root, "docs")),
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

            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, start + Duration::from_secs(60), false);
            connect_local_repo(&rig.daemon.client, &rig.variant.bin, &dest);
            rig.daemon.client.add_backup(&docs).expect("add backup");
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                run_m3_gui_smoke(
                    root,
                    "m3-maintenance-run-detail",
                    layout,
                    lang,
                    &smoke_artifact("maintenance-run-detail", layout, lang),
                );
            }
            rig.daemon.stop();
        },
    );
}

/// The destination detail page shows «Maintenance running» while a scheduled maintenance run is
/// active (its `prune` is held) and resets it after the run has ended, without any action in the
/// GUI.
#[test]
fn finding4_destination_page_resets_maintenance_running_after_the_run() {
    run_isolated_test(
        "finding4_destination_page_resets_maintenance_running_after_the_run",
        "KESTIC_FINDING4_INNER",
        |root| {
            // Friday 2026-12-04 11:59:30 and Sunday 2026-12-06 12:00:05 Europe/Zurich: prune
            // (every Sunday) and check (first Sunday) are due on Sunday.
            let friday = datetime!(2026-12-04 10:59:30 UTC);
            let sunday_1200 = datetime!(2026-12-06 11:00:05 UTC);
            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, friday, true);
            let dest = rig.add_destination("Status Vault", |_| {});
            // One whole scheduler tick records the maintenance baseline.
            rig.clock.wait_ticks(2);
            rig.wrapper.hold("prune");
            rig.clock.set(sunday_1200);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "maintenance running",
                |s| {
                    s.destinations
                        .iter()
                        .any(|d| d.destination.id == dest.id && d.maintenance_running)
                },
            );
            let marker = root.join("maintenance-running-seen");
            let scene_ended = AtomicBool::new(false);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    while !marker.exists() && !scene_ended.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    rig.wrapper.release("prune");
                });
                // Ends the helper thread also when the scene fails before writing the marker.
                let _end_helper = SetOnDrop(&scene_ended);
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-maintenance-status-reset",
                    "wide",
                    "en",
                    &[("KESTIC_SMOKE_MARKER", marker.to_str().expect("utf-8 path"))],
                );
            });
            rig.daemon.stop();
        },
    );
}

/// Version and build commit of this build, for the About page checks of the smoke scenes.
fn build_env() -> [(&'static str, &'static str); 2] {
    [
        ("KESTIC_SMOKE_VERSION", kestic_daemon::daemon_version()),
        ("KESTIC_SMOKE_COMMIT", kestic_daemon::build_commit()),
    ]
}

/// GUI with a daemon that has neither a destination nor a backup.
fn empty_env(root: &Path) -> (M3Rig, StdFakes) {
    let fakes = gui_fakes(false, &[]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    (rig, fakes)
}

/// AC-M1-13-8: the ☰ button of the main menu, in the wide and the narrow window, (a) is
/// visible at the right end of the header with a name for screen readers; (b) a mouse click
/// opens the menu with «Configure Kestic…», «Handbook», «Export Diagnostics…», and
/// «About Kestic»; (c) «About Kestic» opens the About page; (d) with the
/// keyboard alone Tab reaches the button, Space opens the menu, the arrow keys reach «About
/// Kestic» and Return opens it; (e) Escape closes the menu; (f) Ctrl+Shift+, opens the
/// settings. The C++ scene checks each statement; screenshots of the open menu and the About
/// page per layout and language.
#[test]
fn ac_m1_13_8_main_menu_button_works_with_mouse_and_keyboard() {
    run_isolated_test(
        "ac_m1_13_8_main_menu_button_works_with_mouse_and_keyboard",
        "KESTIC_M1_MAIN_MENU_INNER",
        |root| {
            let (rig, _fakes) = empty_env(root);
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                run_m3_gui_smoke_with_env(
                    root,
                    "m3-main-menu",
                    layout,
                    lang,
                    &smoke_artifact("main-menu", layout, lang),
                    &build_env(),
                );
                let about_sidecar_path = kestic_test_support::gui::workspace_root().join(format!(
                    "target/smoke-artifacts/m3-about-{layout}-{lang}.json"
                ));
                let about_raw = std::fs::read_to_string(&about_sidecar_path)
                    .expect("AC-M7-509-2 (b): m3-about sibling sidecar json exists");
                let about_val: serde_json::Value =
                    serde_json::from_str(&about_raw).expect("AC-M7-509-2 (b): valid about json");
                assert!(
                    about_val["dynamic_regions"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|r| r["name"] == "commit_sha")),
                    "AC-M7-509-2 (b): m3-about sibling annotates commit_sha: {about_val}"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M1-13-9: «About Kestic» with a background service of another build shows (a) the hint
/// to reopen Kestic, (b) a clean commit as a link to its GitHub page and (c) a `-dirty` commit
/// as text without a link. Started from the tray (`--show-about`), (d) the About window opens and
/// (e) in German shows Kirigami's own texts in German too (the menu path is checked by the
/// AC-M1-13-8 scene).
#[test]
fn ac_m1_13_9_about_page_links_commits_and_flags_another_build() {
    run_isolated_test(
        "ac_m1_13_9_about_page_links_commits_and_flags_another_build",
        "KESTIC_M1_ABOUT_BUILDS_INNER",
        |root| {
            let (rig, _fakes) = empty_env(root);
            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-about-builds-differ",
                    "wide",
                    lang,
                    &build_env(),
                );
            }
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let kestic_bin = find_kestic_binary();
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &kestic_bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for lang in ["en", "de"] {
                smoke.run_with_env(
                    "m3-show-about-on-start",
                    "wide",
                    lang,
                    &smoke_artifact("show-about-on-start", "wide", lang),
                    &["--show-about"],
                    &build_env(),
                );
                let sidecar_path = kestic_test_support::gui::workspace_root().join(format!(
                    "target/smoke-artifacts/m3-show-about-on-start-wide-{lang}.json"
                ));
                let sidecar_raw = std::fs::read_to_string(&sidecar_path)
                    .expect("AC-M7-509-2 (b): about sidecar json exists");
                let sidecar: serde_json::Value =
                    serde_json::from_str(&sidecar_raw).expect("AC-M7-509-2 (b): valid json");
                assert!(
                    sidecar["dynamic_regions"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|r| r["name"] == "commit_sha")),
                    "AC-M7-509-2 (b): AboutWindow scenario annotates commit_sha: {sidecar}"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// Sets the flag when dropped, also while unwinding from a failed assertion.
struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Changes made by a second D-Bus client while the smoke `m3-revision-conflict` runs: for each
/// file `change-<n>` the smoke writes, step 1 renames the backup and switches «skip on metered
/// networks» on, steps 2–5 rename the backup and step 6 renames the destination to `dest_name`.
/// Returns how many changes it made.
fn change_elsewhere_on_request(
    sync: &Path,
    backup: &BackupId,
    dest: &Destination,
    dest_name: &str,
    stop: &AtomicBool,
) -> usize {
    let client = kestic_daemon::dbus_api::KesticClient::connect(
        KESTIC_BUS_NAME,
        kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
    )
    .expect("second D-Bus client");
    let mut done = 0;
    for step in 1..=6 {
        while !sync.join(format!("change-{step}")).exists() {
            if stop.load(Ordering::SeqCst) {
                return done;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if step == 1 {
            let mut current = load_backup(&client, backup);
            current.name = "Documents 1".to_string();
            current.run_conditions.skip_on_metered_network = true;
            client
                .update_backup_now(&current)
                .expect("change backup elsewhere");
        } else if step <= 5 {
            client
                .rename_backup(backup.as_str(), &format!("Documents {step}"))
                .expect("rename backup elsewhere");
        } else {
            let mut current = load_destination(&client, &dest.id);
            current.name = dest_name.to_string();
            client
                .update_destination_now(&current, "connect", "", &BackendSecrets::default(), false)
                .expect("rename destination elsewhere");
        }
        done += 1;
    }
    done
}

/// AC-M6-36-10 (a)–(e): every backup editor page and the form «Ziel bearbeiten» keep the revision
/// of their opening; a change a second D-Bus client made meanwhile ends the save in `Conflict`,
/// the page says so and shows the current state; the window's own saves right after another
/// and a page opened right after a save do not conflict.
#[test]
fn ac_m6_36_10_editor_pages_refuse_to_overwrite_a_change_made_elsewhere() {
    run_isolated_test(
        "ac_m6_36_10_editor_pages_refuse_to_overwrite_a_change_made_elsewhere",
        "KESTIC_M6_36_10_INNER",
        |root| {
            let (rig, _fakes, dest, id) = editor_env(root);
            for lang in ["en", "de"] {
                let dest_name = format!("Vault elsewhere {lang}");
                let sync = root.join(format!("revision-sync-{lang}"));
                fs::create_dir_all(&sync).expect("mkdir sync");
                let stop = AtomicBool::new(false);
                let changes = std::thread::scope(|scope| {
                    let changer = scope.spawn(|| {
                        change_elsewhere_on_request(&sync, &id, &dest, &dest_name, &stop)
                    });
                    // Also when the smoke fails, so the changer ends and the failure shows.
                    let stop_changer = SetOnDrop(&stop);
                    run_m3_gui_smoke_with_env(
                        root,
                        "m3-revision-conflict",
                        "wide",
                        lang,
                        &smoke_artifact("revision-conflict", "wide", lang),
                        &[("KESTIC_SMOKE_SYNC_DIR", &sync.to_string_lossy())],
                    );
                    drop(stop_changer);
                    changer.join().expect("changer thread")
                });
                assert_eq!(changes, 6, "every change elsewhere was asked for ({lang})");
                // The changes made elsewhere stay: the refused saves overwrote nothing.
                assert_eq!(saved_backup(&rig, &id).name, "Documents 5", "({lang})");
                let saved_dest = load_config(&rig.daemon.config_path)
                    .expect("config")
                    .destinations
                    .into_iter()
                    .find(|d| d.id == dest.id)
                    .expect("destination");
                assert_eq!(saved_dest.name, dest_name, "({lang})");
            }
            rig.daemon.stop();
        },
    );
}

fn load_backup(client: &kestic_daemon::dbus_api::KesticClient, id: &BackupId) -> Backup {
    client
        .get_state()
        .expect("state")
        .config
        .backup(id)
        .cloned()
        .expect("backup")
}

fn load_destination(
    client: &kestic_daemon::dbus_api::KesticClient,
    id: &kestic_core::model::DestinationId,
) -> Destination {
    client
        .get_state()
        .expect("state")
        .config
        .destination(id)
        .cloned()
        .expect("destination")
}

/// AC-M6-13-5 (c): Error banners on RunDetailPage and BackupDetailPage (Error + Exit 3 Warning,
/// AC-M6-11-1, AC-M6-11-4) and DestinationDetailsForm (AddDestinationWizard) open the matching
/// troubleshooting anchor or custom-certificate guide via their UI Help actions.
#[test]
fn ac_m6_13_5_c_error_help_actions_open_matching_doc_targets() {
    run_isolated_test(
        "ac_m6_13_5_c_error_help_actions_open_matching_doc_targets",
        "KESTIC_M6_13_5_C_ERROR_HELP_INNER",
        |root| {
            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
            let cert_bk = rig.add_backup("ErrCertBk", |b| b.schedule = Schedule::ManualOnly);
            let cert_id = cert_bk.backup.id;
            rig.wrapper.fail(
                "backup",
                1,
                "Fatal: x509: certificate signed by unknown authority",
            );
            rig.daemon
                .client
                .start_backup(cert_id.as_str())
                .expect("start cert-failed backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "cert error",
                |s| {
                    backup_summary(s, &cert_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                },
            );

            rig.clock.set(datetime!(2026-12-01 10:05:00 UTC));
            let warn_bk = rig.add_backup("WarnExit3Bk", |b| b.schedule = Schedule::ManualOnly);
            let warn_id = warn_bk.backup.id;
            rig.wrapper
                .fail("backup", 3, "Warning: some files could not be read");
            rig.daemon
                .client
                .start_backup(warn_id.as_str())
                .expect("start exit-3 warning backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "exit 3 warning",
                |s| {
                    backup_summary(s, &warn_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Warning)
                },
            );

            let missing_dir = root.join("no-offline-docs");
            let missing_str = missing_dir.to_string_lossy().into_owned();
            let log_file = root.join("url-log-error-help.txt");
            let log_str = log_file.to_string_lossy().into_owned();
            run_m3_gui_smoke_with_env(
                root,
                "m3-error-help-actions",
                "wide",
                "en",
                &smoke_artifact("error-help-actions", "wide", "en"),
                &[
                    ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_str),
                    ("KESTIC_SMOKE_URL_LOG", &log_str),
                    (
                        "KESTIC_SMOKE_EXPECTED_BASE",
                        "https://swissbite.github.io/kestic/docs/",
                    ),
                ],
            );

            run_m3_gui_smoke_with_env(
                root,
                "m3-error-help-actions",
                "wide",
                "en",
                &smoke_artifact("error-help-actions-fallback", "wide", "en"),
                &[
                    ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_str),
                    ("KESTIC_SMOKE_URL_LOG", &log_str),
                    (
                        "KESTIC_SMOKE_EXPECTED_BASE",
                        "https://swissbite.github.io/kestic/docs/",
                    ),
                    ("KESTIC_SMOKE_URL_FAIL", "1"),
                ],
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-52-1: «About Kestic» in English and German shows the name explanation (KDE + restic)
/// in the window language (a) and includes it in the smoke test text list (b), with screenshot.
#[test]
fn ac_m6_52_1_about_page_explains_kestic_name() {
    run_isolated_test(
        "ac_m6_52_1_about_page_explains_kestic_name",
        "KESTIC_M6_52_1_INNER",
        |root| {
            let (rig, _fakes, _dest, _id) = editor_env(root);
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let kestic_bin = find_kestic_binary();
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &kestic_bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            let en_desc_prefix = "Encrypted backup manager for Plasma powered by restic";
            let de_desc_prefix = "Verschlüsselte Backup-Verwaltung für Plasma auf Basis von restic";
            let en_name = "The name combines KDE and restic.";
            let de_name = "Der Name verbindet KDE und restic.";
            let en_affil = "Kestic is an independent project and is not affiliated with KDE e.V. or the restic project.";
            let de_affil = "Kestic ist ein unabhängiges Projekt und steht in keiner offiziellen Verbindung zu KDE e.V. oder dem restic-Projekt.";

            for (lang, desc_prefix, name_text, affil_text) in [
                ("en", en_desc_prefix, en_name, en_affil),
                ("de", de_desc_prefix, de_name, de_affil),
            ] {
                smoke.run_with_env(
                    "m3-show-about-on-start",
                    "wide",
                    lang,
                    &smoke_artifact("m6-s52-about", "wide", lang),
                    &["--show-about"],
                    &build_env(),
                );
                let dump = root.join(format!("m6-s52-texts-{lang}.tsv"));
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-all-pages-texts",
                    "wide",
                    lang,
                    &[("KESTIC_SMOKE_TEXT_DUMP", dump.to_str().expect("utf-8 path"))],
                );
                let raw = fs::read_to_string(&dump).expect("read text dump");
                let about_texts: Vec<String> = raw
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .filter(|(page, _)| *page == "about")
                    .map(|(_, t)| t.replace("\\n", "\n"))
                    .collect();
                assert!(
                    about_texts.iter().any(|t| {
                        t.contains(desc_prefix) && t.contains(name_text) && !t.contains(affil_text)
                    }),
                    "(b) {lang}: about text list must contain shortDescription with {name_text:?} and without affiliation text, got: {about_texts:#?}"
                );
                assert!(
                    about_texts.iter().any(|t| t == affil_text),
                    "(b) {lang}: about text list must contain separate affiliation text {affil_text:?}, got: {about_texts:#?}"
                );
            }
            rig.daemon.stop();
        },
    );
}
