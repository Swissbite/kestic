// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #700 offscreen GUI smoke tests:
//! - AC-M7-700-1: History «Maintenance» filter chip (wide/narrow, EN/DE), intersections with
//!   «Issues», search, and backup filters, plus «Reset Filter».
//! - AC-M7-700-2: Active run log auto-follow on `RunDetailPage` (periodic refresh while active,
//!   visible, and on Log tab; pause when scrolling up; resume when scrolling back to bottom).

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::AppConfig;
use kestic_core::model::{Backup, Destination, DestinationKind, Run, RunKind, Source};
use kestic_core::run::history::RunHistory;
use kestic_core::run::log::timed_line;
use kestic_daemon::dbus_api::{DaemonStateDto, KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, RunDetailDto};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext, assert_smoke_png};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use time::macros::datetime;
use zbus::block_on;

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
                let rig = M3Rig::start_on(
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
                let rig2 = M3Rig::start_on(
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
