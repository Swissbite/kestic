// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Issue #701 offscreen GUI smoke tests:
//! - AC-M7-701-1: Stale-data marker and cached state retention when daemon becomes unreachable.
//! - AC-M7-701-2: Offline drive prompt & dimmed last-known snapshots with stale marker.
//! - AC-M7-701-3: Tray left-click toggles main window (hide/show/restore) while «Open Kestic»
//!   always shows it.

use crate::common::{
    click_dbusmenu_item, fetch_dbusmenu_items, find_kestic_binary, latest_restic,
    run_isolated_test, start_fake_sni_watcher, wait_for_file, wait_for_sni_service,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::AppConfig;
use kestic_core::model::{Backup, Destination, DestinationKind, Run, RunStatus, Source};
use kestic_daemon::dbus_api::{
    BackendSecrets, DaemonStateDto, KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, KesticClient, RunDetailDto,
};
use kestic_i18n::codes::{ErrorKind, RecoveryAction};
use kestic_test_support::gui::{DaemonProcessGuard, IsolatedEnv, SmokeContext, SmokeFixture};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use time::macros::datetime;
use zbus::{Connection, block_on};

fn connect_bus(addr: &str) -> (Connection, KesticClient) {
    let conn = block_on(async {
        zbus::connection::Builder::address(addr)
            .build()
            .await
            .expect("connect bus")
    });
    let client = KesticClient::from_connection(conn.clone(), KESTIC_BUS_NAME, KESTIC_OBJECT_PATH);
    (conn, client)
}

fn setup_backup_with_snapshot(fx: &SmokeFixture, client: &KesticClient, lang: &str) -> String {
    let repo_dir = fx.iso.root.join("repo-701");
    let src_dir = fx.iso.root.join("src-701");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("notes.txt"), b"hello 701\n").expect("write sample");

    let dest =
        Destination::new("USB-Disk", DestinationKind::Local { path: repo_dir }).expect("dest");
    client
        .add_destination(&dest, "init", "pw-701-smoke!", &BackendSecrets::default())
        .expect("add dest");
    let mut backup = Backup::new("Documents", Source::folder(&src_dir), dest.id).expect("backup");
    backup.run_conditions = Default::default();
    let bid = client.add_backup(&backup).expect("add backup");
    let run_id = client.start_backup(&bid).expect("start backup");

    kestic_test_support::wait::wait_until_within(
        Duration::from_secs(30),
        "setup backup did not finish",
        || {
            let detail = client.get_run_detail(&run_id).expect("get run detail");
            !matches!(detail.run.status(), RunStatus::Pending | RunStatus::Running)
        },
    );
    let detail = client.get_run_detail(&run_id).expect("get run detail");
    assert_eq!(
        detail.run.status(),
        RunStatus::Ok,
        "setup backup failed ({lang}): {:?}",
        detail.run
    );
    bid
}

#[test]
fn m7_701_stale_state_on_unreachable_daemon() {
    for (lang, layout, suffix) in [
        ("en", "wide", "en-wide"),
        ("de", "wide", "de-wide"),
        ("en", "narrow", "en-narrow"),
        ("de", "narrow", "de-narrow"),
    ] {
        let fx = SmokeFixture::new(&format!("m7-701-stale-{suffix}"), latest_restic());
        let _daemon = fx.daemon(lang);
        let (_, client) = connect_bus(&fx.dbus.address);

        let repo_dir = fx.iso.root.join("repo-stale");
        let src_dir = fx.iso.root.join("src-stale");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
        client
            .add_destination(&dest, "init", "pw-701-stale!", &BackendSecrets::default())
            .expect("add dest");
        let backup = Backup::new("Docs", Source::folder(&src_dir), dest.id).expect("backup");
        client.add_backup(&backup).expect("add backup");

        let out = format!("target/smoke-artifacts/m7-701-stale-{suffix}.png");
        fx.ctx().run(
            "m7-701-stale-state",
            layout,
            lang,
            &out,
            &["--no-autostart"],
        );
    }
}

#[test]
fn m7_701_offline_drive_snapshots() {
    for (lang, layout, suffix) in [
        ("en", "wide", "en-wide"),
        ("de", "wide", "de-wide"),
        ("en", "narrow", "en-narrow"),
        ("de", "narrow", "de-narrow"),
    ] {
        let fx = SmokeFixture::new(&format!("m7-701-offline-{suffix}"), latest_restic());
        let _daemon = fx.daemon(lang);
        let (_, client) = connect_bus(&fx.dbus.address);
        let bid = setup_backup_with_snapshot(&fx, &client, lang);
        let out = format!("target/smoke-artifacts/m7-701-offline-drive-{suffix}.png");
        fx.ctx().run_with_env(
            "m7-701-offline-drive",
            layout,
            lang,
            &out,
            &["--no-autostart"],
            &[("KESTIC_SMOKE_BACKUP_ID", &bid)],
        );
    }
}

#[test]
fn m7_701_tray_toggle_window() {
    run_isolated_test(
        "m7_701_tray_toggle_window",
        "KESTIC_M7_701_TRAY_TOGGLE_GUI",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let kestic = find_kestic_binary();
            let iso = IsolatedEnv::adopt(root);
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("dbus addr");
            let _daemon = DaemonProcessGuard::spawn(&kestic, &iso, &dbus_addr, "en");
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client_conn = block_on(Connection::session()).expect("session conn");

            let step_dir = root.join("tray-steps");
            fs::create_dir_all(&step_dir).expect("mkdir tray-steps");
            let step_dir_bg = step_dir.clone();

            let driver = thread::spawn(move || {
                wait_for_file(&step_dir_bg.join("ready"), Duration::from_secs(15));

                let activate_sni = || {
                    block_on(async {
                        let proxy = zbus::Proxy::new(
                            &client_conn,
                            sni_svc.as_str(),
                            "/StatusNotifierItem",
                            "org.kde.StatusNotifierItem",
                        )
                        .await
                        .expect("sni proxy");
                        let _: () = proxy
                            .call("Activate", &(0_i32, 0_i32))
                            .await
                            .expect("SNI Activate");
                    });
                };

                // (b) Visible -> Activate hides window.
                activate_sni();
                wait_for_file(&step_dir_bg.join("hidden"), Duration::from_secs(10));

                // (c) Hidden -> Activate shows window.
                activate_sni();
                wait_for_file(&step_dir_bg.join("minimized"), Duration::from_secs(10));

                // (c) Minimized -> Activate restores window.
                activate_sni();
                wait_for_file(&step_dir_bg.join("show_check"), Duration::from_secs(10));

                // (d) Hidden -> «Open Kestic» menu item emits ShowWindowRequested and shows window.
                let items = fetch_dbusmenu_items(&client_conn, &sni_svc);
                let open_item = items
                    .iter()
                    .find(|i| i.label == "Open Kestic")
                    .expect("Open Kestic");
                click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);

                // (d) Visible -> «Open Kestic» keeps window visible.
                wait_for_file(
                    &step_dir_bg.join("show_visible_check"),
                    Duration::from_secs(10),
                );
                click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);

                // (d) Minimized -> «Open Kestic» restores minimized window.
                wait_for_file(
                    &step_dir_bg.join("show_minimized_check"),
                    Duration::from_secs(10),
                );
                click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);
            });

            let step_str = step_dir.to_string_lossy().to_string();
            let ctx = SmokeContext {
                kestic_bin: &kestic,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            ctx.run_with_env(
                "m7-701-tray-toggle",
                "wide",
                "en",
                "target/smoke-artifacts/m7-701-tray-toggle.png",
                &["--no-autostart"],
                &[("KESTIC_SMOKE_TRAY_DIR", &step_str)],
            );
            driver.join().expect("tray driver thread");
        },
    );
}

struct Issue732MockServer {
    state_json: String,
    active_run: Run,
    dest_name: String,
    backup_name: String,
    start_backup_calls: Arc<AtomicUsize>,
    set_restic_provider_calls: Arc<AtomicUsize>,
    quit_tx: std::sync::Mutex<Option<mpsc::Sender<()>>>,
}

#[zbus::interface(name = "net.daester.Kestic1")]
impl Issue732MockServer {
    fn daemon_version(&self) -> String {
        "0.9.2".to_string()
    }

    fn get_state(&self) -> String {
        self.state_json.clone()
    }

    fn get_run_detail(&self, _run_id: &str) -> String {
        let dto = RunDetailDto {
            run: self.active_run.clone(),
            backup_name: Some(self.backup_name.clone()),
            destination_name: self.dest_name.clone(),
            log_lines: Vec::new(),
            transparent_commands: Vec::new(),
            error_action: None,
            error_kind: None,
            error_exit_code: None,
            error_raw_detail: None,
            unreadable_files: Vec::new(),
        };
        serde_json::to_string(&dto).expect("serialize RunDetailDto")
    }

    fn start_backup(&self, _backup_id: &str) -> String {
        self.start_backup_calls.fetch_add(1, Ordering::SeqCst);
        String::new()
    }

    fn set_restic_provider(&self, _provider_json: &str) -> String {
        self.set_restic_provider_calls
            .fetch_add(1, Ordering::SeqCst);
        String::new()
    }

    fn set_ui_language(&self, _lang: &str) {}

    fn register_gui(&self) {}

    fn confirm_quit(&self) {
        if let Some(tx) = self.quit_tx.lock().expect("quit_tx lock").take() {
            let _ = tx.send(());
        }
    }
}

fn issue_732_mock_state(
    sftp_dest: &Destination,
    local_dest: &Destination,
    backup: &Backup,
    active_run: &Run,
) -> DaemonStateDto {
    serde_json::from_value(serde_json::json!({
        "daemon_version": "0.9.2",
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
            "kind": "error",
            "tray_status": "NeedsAttention",
            "overlay_icon": "",
            "failed_count": 1,
            "warning_count": 0,
            "overdue_count": 0,
            "running_count": 0,
            "waiting_count": 0,
            "paused": false,
            "now_unix": 1796896800,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "next_scheduled_backup_name": null,
            "next_scheduled_at_unix": null,
            "active_run_progress": null,
            "backups_have_attention": true,
            "destinations_have_attention": false
        },
        "backups": [{
            "backup": backup,
            "revision": "r1",
            "destination_name": sftp_dest.name,
            "last_run": null,
            "active_run": null,
            "availability": {
                "backup_id": backup.id.as_str(),
                "source_available": true,
                "destination_available": true,
                "available": true,
                "blocked_reason": null,
                "source_status": null
            },
            "is_overdue": false,
            "next_scheduled_at_unix": null,
            "last_success_at_unix": null,
            "has_error": true,
            "error_kind": ErrorKind::Locked,
            "error_detail": null,
            "error_exit_code": 11,
            "error_action": RecoveryAction::UnlockRepository,
            "pending_forget": false,
            "nested_warnings": [],
            "exclude_lint_warnings": [],
            "is_paused": false,
            "paused_since_unix": null,
            "paused_until_unix": null,
            "pending_primary_code": null,
            "pending_reason_codes": [],
            "pending_retry_at_unix": null,
            "snapshot_missing": false,
            "unreadable_files": [],
            "meta_pending": false
        }],
        "destinations": [
            {
                "destination": sftp_dest,
                "revision": "d1",
                "backup_count": 1,
                "availability": {
                    "destination_id": sftp_dest.id.as_str(),
                    "reachable": true,
                    "checked_at_unix": 1796896800,
                    "detail": null
                },
                "password_rejected": false,
                "has_stale_lock": true,
                "has_problem": true,
                "last_prune_at_unix": null,
                "last_check_at_unix": null,
                "next_prune_at_unix": null,
                "next_check_at_unix": null,
                "maintenance_running": false,
                "maintenance_pending_reason": null,
                "maintenance_retry_at_unix": null,
                "busy": false,
                "repository_id": "repo-sftp",
                "repository_format_version": 2
            },
            {
                "destination": local_dest,
                "revision": "d2",
                "backup_count": 0,
                "availability": {
                    "destination_id": local_dest.id.as_str(),
                    "reachable": true,
                    "checked_at_unix": 1796896800,
                    "detail": null
                },
                "password_rejected": false,
                "has_stale_lock": false,
                "has_problem": false,
                "last_prune_at_unix": null,
                "last_check_at_unix": null,
                "next_prune_at_unix": null,
                "next_check_at_unix": null,
                "maintenance_running": false,
                "maintenance_pending_reason": null,
                "maintenance_retry_at_unix": null,
                "busy": false,
                "repository_id": "repo-local",
                "repository_format_version": 2
            }
        ],
        "recent_runs": [active_run],
        "active_mounts": []
    }))
    .expect("DaemonStateDto")
}

/// Issue #732 regression smoke: verifies SFTP icon (`network-server`), `BackupDetailPage`
/// `unlock_repository` routing without calling `start_backup`, `RunDetailPage` stopping active
/// log polling on daemon disconnect, and `daemon_usable` gating on `BackupDetailPage` recovery
/// action and `SettingsDialog` custom restic Enter submission.
#[test]
fn m7_701_issue_732_gui_regressions() {
    run_isolated_test(
        "m7_701_issue_732_gui_regressions",
        "KESTIC_M7_701_ISSUE_732_GUI",
        |root| {
            let clock = FakeClock::new(datetime!(2026-12-10 10:00:00 UTC));
            let sftp_dest = Destination::new(
                "SFTP-NAS",
                DestinationKind::Sftp {
                    host: "nas.example.com".to_string(),
                    port: 22,
                    user: "anna".to_string(),
                    path: "backups".to_string(),
                },
            )
            .expect("sftp dest");
            let local_dest = Destination::new(
                "Local-Repo",
                DestinationKind::Local {
                    path: root.join("local-repo"),
                },
            )
            .expect("local dest");
            let backup = Backup::new(
                "LockedDocs",
                Source::folder("/home/u/docs"),
                sftp_dest.id.clone(),
            )
            .expect("backup");
            let active_run = Run::new_backup(&clock, &backup).expect("active run");
            let state = issue_732_mock_state(&sftp_dest, &local_dest, &backup, &active_run);

            let start_backup_calls = Arc::new(AtomicUsize::new(0));
            let set_restic_provider_calls = Arc::new(AtomicUsize::new(0));
            let (quit_tx, quit_rx) = mpsc::channel();
            let server = Issue732MockServer {
                state_json: serde_json::to_string(&state).expect("serialize state"),
                active_run: active_run.clone(),
                dest_name: sftp_dest.name.clone(),
                backup_name: backup.name.clone(),
                start_backup_calls: Arc::clone(&start_backup_calls),
                set_restic_provider_calls: Arc::clone(&set_restic_provider_calls),
                quit_tx: std::sync::Mutex::new(Some(quit_tx)),
            };

            let conn = block_on(async move {
                zbus::connection::Builder::session()
                    .name(KESTIC_BUS_NAME)
                    .serve_at(KESTIC_OBJECT_PATH, server)
                    .build()
                    .await
                    .expect("build zbus connection")
            });
            let bus_dropper = thread::spawn(move || {
                let _ = quit_rx.recv_timeout(Duration::from_secs(30));
                drop(conn);
            });

            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
            let sftp_id = sftp_dest.id.as_str().to_string();
            let backup_id = backup.id.as_str().to_string();
            let run_id = active_run.id().as_str().to_string();
            SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &IsolatedEnv::adopt(root),
                dbus_addr: &dbus_addr,
            }
            .run_with_env(
                "m7-701-issue-732",
                "wide",
                "en",
                "target/smoke-artifacts/m7-701-issue-732.png",
                &["--no-autostart"],
                &[
                    ("KESTIC_SMOKE_SFTP_DEST_ID", sftp_id.as_str()),
                    ("KESTIC_SMOKE_BACKUP_ID", backup_id.as_str()),
                    ("KESTIC_SMOKE_RUN_ID", run_id.as_str()),
                ],
            );
            bus_dropper.join().expect("bus dropper thread");
            assert_eq!(
                start_backup_calls.load(Ordering::SeqCst),
                0,
                "unlock_repository errorAction must not fall through to start_backup"
            );
            assert_eq!(
                set_restic_provider_calls.load(Ordering::SeqCst),
                0,
                "customResticPathField Enter must not invoke set_restic_provider while unreachable"
            );
        },
    );
}
