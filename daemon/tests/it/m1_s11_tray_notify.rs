// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::common;

use common::m3::connect_local_repo;
use common::{
    CapturedKesticSignal, KesticSignalCollector, click_dbusmenu_item, fetch_dbusmenu_items,
    find_kestic_binary, read_sni_string_prop, read_sni_tooltip, restic_binaries_latest,
    run_isolated_test, sandbox_run_config, start_fake_notifications, start_fake_sni_watcher,
    wait_for_bus_name_released, wait_for_file, wait_for_sni_service, wait_for_sni_service_at,
};
use kestic_core::clock::SystemClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, Destination, DestinationKind, ResticProvider, Run, RunStatus, Schedule, Source,
    TimeOfDay,
};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{
    KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient,
};
use kestic_daemon::notifications::KESTIC_DESKTOP_ENTRY;
use kestic_daemon::service::{DaemonRunConfig, run_daemon};
use kestic_daemon::tray::{KesticTrayState, TrayHandle, TrayStatus};
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_for_value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use zbus::{Connection, block_on};

fn assert_sni_matches(
    client_conn: &Connection,
    sni_service: &str,
    expected_status: &str,
    expected_overlay: &str,
    label: &str,
) {
    let (status, overlay) = wait_for_value(
        Duration::from_secs(3),
        &format!("[{label}] SNI (status={expected_status:?}, overlay={expected_overlay:?})"),
        || {
            (
                read_sni_string_prop(client_conn, sni_service, "Status"),
                read_sni_string_prop(client_conn, sni_service, "OverlayIconName"),
            )
        },
        |(status, overlay)| status == expected_status && overlay == expected_overlay,
    );
    assert_eq!(status, expected_status, "[{label}] SNI Status");
    assert_eq!(overlay, expected_overlay, "[{label}] SNI OverlayIconName");
    let (title, desc) = read_sni_tooltip(client_conn, sni_service);
    assert_eq!(title, "Kestic", "[{label}] ToolTip title");
    assert!(!desc.is_empty(), "[{label}] ToolTip description empty");
}

struct SniTestCtx<'a> {
    root: &'a Path,
    watcher_conn: &'a Connection,
    client_conn: &'a Connection,
    restic_bin: &'a Path,
    kestic_bin: &'a Path,
    sni_idx: usize,
}

fn assert_real_daemon_sni_state(
    ctx: &mut SniTestCtx<'_>,
    sub_name: &str,
    cfg: &AppConfig,
    seeded_status: Option<(RunStatus, Option<i32>)>,
    expected_status: &str,
    expected_overlay: &str,
) {
    let sub = ctx.root.join(sub_name);
    let cfg_path = sub.join("config.toml");
    let state_dir = sub.join("state");
    let ready_file = sub.join("daemon.ready");
    fs::create_dir_all(&state_dir).expect("mkdir state");

    save_config(&cfg_path, cfg).expect("save config");
    if let Some((st, exit_code)) = seeded_status {
        let clock = SystemClock;
        let mut run = Run::new_backup(&clock, &cfg.backups[0]).expect("new run");
        match st {
            RunStatus::Ok => run.finish_ok(&clock, exit_code).expect("ok"),
            RunStatus::Warning => run
                .finish_warning(&clock, exit_code, None)
                .expect("warning"),
            RunStatus::Error => run.finish_error(&clock, exit_code, None).expect("error"),
            RunStatus::Cancelled => run.finish_cancelled(&clock, exit_code).expect("cancelled"),
            RunStatus::Interrupted => run
                .finish_interrupted(&clock, exit_code, None)
                .expect("interrupted"),
            RunStatus::Pending => run
                .defer_to_pending(&clock, kestic_core::model::PendingReason::Queued, exit_code)
                .expect("pending"),
            RunStatus::Running => {}
        }
        let mut hist = RunHistory::open(&state_dir).expect("open history");
        hist.upsert_run(&run, &[]).expect("seed run");
    }

    let run_cfg = DaemonRunConfig {
        bus_name: KESTIC_BUS_NAME.to_string(),
        assume_sni_available: false,
        ready_file: Some(ready_file.clone()),
        config_path: Some(cfg_path),
        state_dir: Some(state_dir),
        ..sandbox_run_config(ctx.root)
    };

    let handle = thread::spawn(move || run_daemon(&run_cfg));
    wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
    let sni_svc = wait_for_sni_service_at(ctx.watcher_conn, ctx.sni_idx, Duration::from_secs(5));
    ctx.sni_idx += 1;

    assert_sni_matches(
        ctx.client_conn,
        &sni_svc,
        expected_status,
        expected_overlay,
        sub_name,
    );

    let client = common::connect_default_client().expect("connect client");
    common::stop_daemon(&client, handle);
}

fn assert_running_backup_sni_state(ctx: &mut SniTestCtx<'_>) {
    let sub = ctx.root.join("state_running");
    let cfg_path = sub.join("config.toml");
    let state_dir = sub.join("state");
    let ready_file = sub.join("daemon.ready");
    let run_repo = sub.join("repo");
    let run_src = sub.join("large-src");
    fs::create_dir_all(&run_repo).expect("mkdir run repo");
    common::m3::write_incompressible_dataset(&run_src, 36, 4 * 1024 * 1024);

    let run_cfg = DaemonRunConfig {
        bus_name: KESTIC_BUS_NAME.to_string(),
        assume_sni_available: false,
        ready_file: Some(ready_file.clone()),
        config_path: Some(cfg_path),
        state_dir: Some(state_dir),
        ..sandbox_run_config(ctx.root)
    };
    let handle = thread::spawn(move || run_daemon(&run_cfg));
    wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
    let sni_svc = wait_for_sni_service_at(ctx.watcher_conn, ctx.sni_idx, Duration::from_secs(5));
    ctx.sni_idx += 1;

    let client = common::connect_default_client().expect("connect client");
    client
        .set_restic_provider(&ResticProvider::Custom {
            path: ctx.restic_bin.to_path_buf(),
        })
        .expect("set provider");
    let r_dest =
        Destination::new("Run Repo", DestinationKind::Local { path: run_repo }).expect("dest");
    connect_local_repo(&client, ctx.restic_bin, &r_dest);
    let r_backup = Backup::new("Live Run", Source::folder(&run_src), r_dest.id).expect("backup");
    let b_id = client.add_backup(&r_backup).expect("add backup");

    let signals =
        KesticSignalCollector::start(KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
    let run_id = client.start_backup(&b_id).expect("StartBackup");
    assert_sni_matches(ctx.client_conn, &sni_svc, "Active", "state-sync", "running");

    client.cancel_run(&run_id).expect("CancelRun");
    signals.wait_until(Duration::from_secs(15), |sigs| {
        sigs.iter().any(|s| {
            if let CapturedKesticSignal::RunUpdated(json) = s
                && let Ok(run) = serde_json::from_str::<Run>(json)
            {
                return run.id().as_str() == run_id && run.status() != RunStatus::Running;
            }
            false
        })
    });
    common::stop_daemon(&client, handle);
    let _ = fs::remove_dir_all(&sub);
}

fn assert_simulated_sni_matrix(ctx: &mut SniTestCtx<'_>) {
    let sim_cases = [
        ("overdue", "NeedsAttention", "alarm-symbolic"),
        ("paused", "Active", "state-pause"),
        ("waiting", "Passive", ""),
        ("paused_waiting", "Active", "state-pause"),
        ("maintenance", "Active", "state-sync"),
        ("restore", "Active", "state-sync"),
    ];

    for (sim_arg, exp_status, exp_overlay) in sim_cases {
        let sub = ctx.root.join(format!("sim_{sim_arg}"));
        let cfg_path = sub.join("config.toml");
        let state_dir = sub.join("state");
        let ready_file = sub.join("daemon.ready");
        fs::create_dir_all(&state_dir).expect("mkdir state");
        save_config(
            &cfg_path,
            &AppConfig {
                restic_provider: ResticProvider::Custom {
                    path: ctx.restic_bin.to_path_buf(),
                },
                ..Default::default()
            },
        )
        .expect("save sim config");

        let mut child = KillOnDrop::spawn(
            Command::new(ctx.kestic_bin)
                .args([
                    "daemon",
                    "--require-sni",
                    "--no-job-view",
                    "--no-portal-inhibit",
                    "--suppress-ui-spawn",
                    "--simulate-status",
                    sim_arg,
                    "--config-path",
                ])
                .arg(&cfg_path)
                .args(["--state-dir"])
                .arg(&state_dir)
                .args(["--ready-file"])
                .arg(&ready_file)
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
            "simulated kestic daemon",
        );

        wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
        let sni_svc =
            wait_for_sni_service_at(ctx.watcher_conn, ctx.sni_idx, Duration::from_secs(5));
        ctx.sni_idx += 1;

        assert_sni_matches(
            ctx.client_conn,
            &sni_svc,
            exp_status,
            exp_overlay,
            &format!("simulate-status={sim_arg}"),
        );

        let client = common::connect_default_client().expect("connect client");
        client.confirm_quit().expect("confirm quit");
        let (status, stderr) = child.wait_with_stderr();
        assert!(
            status.success(),
            "simulated daemon ({sim_arg}) failed: {stderr}"
        );
        wait_for_bus_name_released(ctx.client_conn, KESTIC_BUS_NAME, Duration::from_secs(3));
    }
}

#[test]
fn ac_m1_11_1_full_section_10_1_sni_matrix_including_simulated_statuses() {
    run_isolated_test(
        "ac_m1_11_1_full_section_10_1_sni_matrix_including_simulated_statuses",
        "KESTIC_M1_S11_MATRIX",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");
            let kestic_bin = find_kestic_binary();

            let mut ctx = SniTestCtx {
                root,
                watcher_conn: &watcher_conn,
                client_conn: &client_conn,
                restic_bin: &restic_bin,
                kestic_bin: &kestic_bin,
                sni_idx: 0,
            };

            let repo_dir = root.join("repo-matrix");
            let src_dir = root.join("src-matrix");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");

            let dest = Destination::new("Local Matrix", DestinationKind::Local { path: repo_dir })
                .expect("dest");

            let mut hourly_backup =
                Backup::new("Hourly Docs", Source::folder(&src_dir), dest.id.clone())
                    .expect("backup");
            hourly_backup.schedule = Schedule::Daily {
                time: TimeOfDay::new(2, 0).expect("valid time"),
            };

            let mut manual_backup =
                Backup::new("Manual Docs", Source::folder(&src_dir), dest.id.clone())
                    .expect("manual backup");
            manual_backup.schedule = Schedule::ManualOnly;

            let valid_provider = ResticProvider::Custom {
                path: restic_bin.clone(),
            };

            let real_cases = [
                (
                    "state_ok",
                    valid_provider.clone(),
                    hourly_backup.clone(),
                    Some((RunStatus::Ok, Some(0))),
                    "Passive",
                    "",
                ),
                (
                    "state_never_run",
                    valid_provider.clone(),
                    hourly_backup.clone(),
                    None,
                    "Passive",
                    "",
                ),
                (
                    "state_manual_only",
                    valid_provider.clone(),
                    manual_backup,
                    Some((RunStatus::Ok, Some(0))),
                    "Passive",
                    "",
                ),
                (
                    "state_warning",
                    valid_provider.clone(),
                    hourly_backup.clone(),
                    Some((RunStatus::Warning, Some(3))),
                    "Active",
                    "state-warning",
                ),
                (
                    "state_error",
                    valid_provider,
                    hourly_backup.clone(),
                    Some((RunStatus::Error, Some(1))),
                    "NeedsAttention",
                    "state-error",
                ),
                (
                    "state_blocked",
                    ResticProvider::Custom {
                        path: root.join("nonexistent-restic-bin"),
                    },
                    hourly_backup,
                    None,
                    "NeedsAttention",
                    "state-error",
                ),
            ];

            for (name, provider, backup, seeded, exp_status, exp_overlay) in real_cases {
                assert_real_daemon_sni_state(
                    &mut ctx,
                    name,
                    &AppConfig {
                        restic_provider: provider,
                        destinations: vec![dest.clone()],
                        backups: vec![backup],
                        ..Default::default()
                    },
                    seeded,
                    exp_status,
                    exp_overlay,
                );
            }

            // 7. running (real live backup in progress)
            assert_running_backup_sni_state(&mut ctx);

            // 8-13. CLI `--simulate-status` matrix (overdue, paused, waiting, paused_waiting, maintenance, restore).
            assert_simulated_sni_matrix(&mut ctx);
        },
    );
}

#[test]
fn ac_m1_11_2_11_3_11_5_dbusmenu_items_quit_confirmation_and_active_progress() {
    run_isolated_test(
        "ac_m1_11_2_11_3_11_5_dbusmenu_items_quit_confirmation_and_active_progress",
        "KESTIC_M1_S11_MENU_QUIT",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");

            let repo_dir = root.join("repo-menu");
            let src_dir = root.join("src-menu");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            common::m3::write_incompressible_dataset(&src_dir, 40, 4 * 1024 * 1024);

            let ready_file = root.join("daemon.ready");
            let run_cfg = DaemonRunConfig {
                assume_sni_available: false,
                ..sandbox_run_config(root)
            };

            let handle = thread::spawn(move || run_daemon(&run_cfg));
            wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));

            let client = common::connect_default_client().expect("connect client");
            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: restic_bin.clone(),
                })
                .expect("set provider");

            let dest = Destination::new("Menu Repo", DestinationKind::Local { path: repo_dir })
                .expect("dest");
            connect_local_repo(&client, &restic_bin, &dest);
            let backup =
                Backup::new("Menu Backup", Source::folder(&src_dir), dest.id).expect("backup");
            let backup_id = client.add_backup(&backup).expect("add backup");

            // AC-M1-11-2: Idle dbusmenu layout checks.
            let idle_items = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let labels: Vec<&str> = idle_items.iter().map(|i| i.label.as_str()).collect();
            assert!(
                labels.contains(&"Back Up Now"),
                "missing 'Back Up Now' in {labels:?}"
            );
            let cancel_item = idle_items
                .iter()
                .find(|i| i.label == "Cancel Running Backup")
                .expect("missing 'Cancel Running Backup'");
            assert!(!cancel_item.enabled, "Cancel must be disabled when idle");
            assert!(
                labels.contains(&"Open Kestic"),
                "missing 'Open Kestic' in {labels:?}"
            );
            assert!(
                labels.contains(&"Quit Kestic…"),
                "missing 'Quit Kestic…' in {labels:?}"
            );

            assert!(
                labels.contains(&"Pause Schedules"),
                "missing 'Pause Schedules' in {labels:?}"
            );

            assert!(
                !labels.iter().any(|l| l.contains("Update restic…")),
                "M5-M6 item `Update restic…` must not exist yet in the tray menu: {labels:?}"
            );

            // AC-M1-11-5: Active backup shows active progress line + enabled Cancel in tray menu.
            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            let run_id = client.start_backup(&backup_id).expect("StartBackup");

            let active_items = fetch_dbusmenu_items(&client_conn, &sni_svc);
            assert!(
                active_items
                    .iter()
                    .any(|i| i.label.contains("Menu Backup: backing up")),
                "expected active progress line in tray menu, got: {active_items:?}"
            );
            let active_cancel = active_items
                .iter()
                .find(|i| i.label == "Cancel Running Backup")
                .expect("cancel item");
            assert!(
                active_cancel.enabled,
                "Cancel Running Backup must be enabled during active backup"
            );

            // AC-M1-11-3: Clicking Quit triggers QuitConfirmationRequested WITHOUT terminating daemon.
            let quit_item = active_items
                .iter()
                .find(|i| i.label == "Quit Kestic…")
                .expect("quit item");
            signals.clear();
            click_dbusmenu_item(&client_conn, &sni_svc, quit_item.id);

            signals.wait_until(Duration::from_secs(3), |sigs| {
                sigs.iter().any(|s| {
                    matches!(
                        s,
                        CapturedKesticSignal::QuitConfirmationRequested {
                            has_running_run: true,
                            running_backup_name,
                        } if running_backup_name == "Menu Backup"
                    )
                })
            });

            thread::sleep(Duration::from_millis(150));
            assert!(
                client.is_bus_owned().expect("is_bus_owned"),
                "daemon must stay alive until ConfirmQuit is called"
            );
            assert!(
                client.daemon_version().is_ok(),
                "daemon D-Bus API must remain responsive before ConfirmQuit"
            );

            client.cancel_run(&run_id).expect("CancelRun");
            signals.wait_until(Duration::from_secs(15), |sigs| {
                sigs.iter().any(|s| {
                    if let CapturedKesticSignal::RunUpdated(json) = s
                        && let Ok(run) = serde_json::from_str::<Run>(json)
                    {
                        return run.id().as_str() == run_id && run.status() != RunStatus::Running;
                    }
                    false
                })
            });

            common::stop_daemon(&client, handle);
        },
    );
}

#[test]
fn ac_m1_11_4_notifications_only_on_error_and_warning_with_desktop_entry() {
    run_isolated_test(
        "ac_m1_11_4_notifications_only_on_error_and_warning_with_desktop_entry",
        "KESTIC_M1_S11_NOTIFY",
        |root| {
            let (_notif_conn, notif_capture) = start_fake_notifications();
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");

            let ready_file = root.join("daemon.ready");
            let run_cfg = sandbox_run_config(root);

            let handle = thread::spawn(move || run_daemon(&run_cfg));
            wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);

            let client = common::connect_default_client().expect("connect client");
            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: restic_bin.clone(),
                })
                .expect("set provider");

            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );

            let wait_run_finish = |run_id: &str| -> Run {
                let sigs = signals.wait_until(Duration::from_secs(20), |sigs| {
                    sigs.iter().any(|s| {
                        if let CapturedKesticSignal::RunUpdated(json) = s
                            && let Ok(run) = serde_json::from_str::<Run>(json)
                        {
                            return run.id().as_str() == run_id
                                && run.status() != RunStatus::Running;
                        }
                        false
                    })
                });
                sigs.into_iter()
                    .rev()
                    .find_map(|s| {
                        if let CapturedKesticSignal::RunUpdated(json) = s
                            && let Ok(run) = serde_json::from_str::<Run>(&json)
                            && run.id().as_str() == run_id
                            && run.status() != RunStatus::Running
                        {
                            return Some(run);
                        }
                        None
                    })
                    .expect("final run")
            };

            // 1. RunStatus::Ok -> ZERO notifications.
            let ok_repo = root.join("repo-ok");
            let ok_src = root.join("src-ok");
            fs::create_dir_all(&ok_repo).expect("mkdir ok repo");
            fs::create_dir_all(&ok_src).expect("mkdir ok src");
            fs::write(ok_src.join("clean.txt"), b"clean\n").expect("write clean");

            let ok_dest = Destination::new("OK Repo", DestinationKind::Local { path: ok_repo })
                .expect("dest");
            connect_local_repo(&client, &restic_bin, &ok_dest);
            let ok_backup =
                Backup::new("OK Backup", Source::folder(&ok_src), ok_dest.id).expect("backup");
            let ok_bid = client.add_backup(&ok_backup).expect("add ok backup");

            notif_capture.clear();
            signals.clear();
            let ok_rid = client.start_backup(&ok_bid).expect("start ok backup");
            let ok_run = wait_run_finish(&ok_rid);
            assert_eq!(ok_run.status(), RunStatus::Ok);
            thread::sleep(Duration::from_millis(80));
            assert!(
                notif_capture.snapshot().is_empty(),
                "RunStatus::Ok must emit NO notification"
            );

            // 2. RunStatus::Warning (Exit 3 via unreadable file) -> BackupWarning notification.
            let warn_src = root.join("src-warn");
            fs::create_dir_all(&warn_src).expect("mkdir warn src");
            fs::write(warn_src.join("readable.txt"), b"ok\n").expect("write readable");
            let secret_unreadable = warn_src.join("unreadable.txt");
            fs::write(&secret_unreadable, b"locked\n").expect("write unreadable");
            fs::set_permissions(&secret_unreadable, fs::Permissions::from_mode(0o000))
                .expect("chmod 000");

            let warn_backup = Backup::new(
                "Warn Backup",
                Source::folder(&warn_src),
                ok_backup.destination_id,
            )
            .expect("warn backup");
            let warn_bid = client.add_backup(&warn_backup).expect("add warn backup");

            notif_capture.clear();
            signals.clear();
            let warn_rid = client.start_backup(&warn_bid).expect("start warn backup");
            let warn_run = wait_run_finish(&warn_rid);
            assert_eq!(warn_run.status(), RunStatus::Warning);

            let warn_notifs = notif_capture.snapshot();
            assert_eq!(
                warn_notifs.len(),
                1,
                "expected 1 BackupWarning notification"
            );
            assert_eq!(
                warn_notifs[0].desktop_entry.as_deref(),
                Some(KESTIC_DESKTOP_ENTRY)
            );
            assert_eq!(warn_notifs[0].event_id.as_deref(), Some("BackupWarning"));
            assert_eq!(warn_notifs[0].app_name, "Kestic");
            assert_eq!(warn_notifs[0].urgency, Some(1), "normal urgency");
            assert!(
                !warn_notifs[0].summary.is_empty(),
                "BackupWarning notification needs a summary"
            );
            let _ = fs::set_permissions(&secret_unreadable, fs::Permissions::from_mode(0o600));

            // 3. RunStatus::Error (corrupted/missing restic config inside existing repo dir) -> BackupFailed notification.
            let err_repo = root.join("repo-err");
            fs::create_dir_all(&err_repo).expect("mkdir err repo");
            let err_dest = Destination::new(
                "Broken Repo",
                DestinationKind::Local {
                    path: err_repo.clone(),
                },
            )
            .expect("err dest");
            connect_local_repo(&client, &restic_bin, &err_dest);
            // Delete repo `config` file after connecting so directory exists (preflight passes)
            // while `restic backup` fails with exit 10 (`RepositoryMissing`).
            fs::remove_file(err_repo.join("config")).expect("remove repo config");

            let err_backup = Backup::new("Error Backup", Source::folder(&ok_src), err_dest.id)
                .expect("err backup");
            let err_bid = client.add_backup(&err_backup).expect("add err backup");

            notif_capture.clear();
            signals.clear();
            let err_rid = client.start_backup(&err_bid).expect("start err backup");
            let err_run = wait_run_finish(&err_rid);
            assert_eq!(err_run.status(), RunStatus::Error);

            let err_notifs = notif_capture.snapshot();
            assert_eq!(err_notifs.len(), 1, "expected 1 BackupFailed notification");
            assert_eq!(
                err_notifs[0].desktop_entry.as_deref(),
                Some(KESTIC_DESKTOP_ENTRY)
            );
            assert_eq!(err_notifs[0].event_id.as_deref(), Some("BackupFailed"));
            assert_eq!(err_notifs[0].app_name, "Kestic");
            assert_eq!(err_notifs[0].urgency, Some(1), "normal urgency");
            assert!(
                !err_notifs[0].summary.is_empty(),
                "BackupFailed notification needs a summary"
            );

            common::stop_daemon(&client, handle);
        },
    );
}

/// Fake GUI binary that appends `ARG:<its arguments>` to a log on every start; returns the
/// binary and the log.
fn fake_gui_logging_starts(root: &Path) -> (PathBuf, PathBuf) {
    let log = root.join("gui-spawns.log");
    let bin = root.join("fake-kestic-gui");
    let script = format!(
        "#!/bin/sh\nprintf 'ARG:%s\\n' \"$*\" >> \"{}\"\n",
        log.display()
    );
    write_executable(&bin, &script);
    (bin, log)
}

/// The lines of the start log of [`fake_gui_logging_starts`] once it has at least `expected`.
fn wait_for_gui_starts(log: &Path, expected: usize) -> Vec<String> {
    wait_for_value(
        Duration::from_secs(3),
        &format!("{expected} fake GUI spawn(s)"),
        || {
            fs::read_to_string(log)
                .unwrap_or_default()
                .lines()
                .map(ToOwned::to_owned)
                .collect::<Vec<String>>()
        },
        |lines| lines.len() >= expected,
    )
}

#[test]
fn tray_open_and_quit_respect_live_gui_registration_and_recover_from_stale_window_active() {
    run_isolated_test(
        "tray_open_and_quit_respect_live_gui_registration_and_recover_from_stale_window_active",
        "KESTIC_M1_S11_TRAY_SPAWN",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let client_conn = block_on(Connection::session()).expect("session conn");

            let (fake_gui_bin, spawn_log) = fake_gui_logging_starts(root);
            let wait_for_log_lines =
                |expected_lines| wait_for_gui_starts(&spawn_log, expected_lines);

            let ready_file = root.join("daemon.ready");
            let run_cfg = DaemonRunConfig {
                assume_sni_available: false,
                kestic_binary: Some(fake_gui_bin),
                suppress_ui_spawn: false,
                ..sandbox_run_config(root)
            };

            let handle = thread::spawn(move || run_daemon(&run_cfg));
            wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));

            let client = common::connect_default_client().expect("connect client");
            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );

            let items = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let open_id = items
                .iter()
                .find(|i| i.label == "Open Kestic")
                .expect("Open Kestic tray entry")
                .id;
            let quit_id = items
                .iter()
                .find(|i| i.label == "Quit Kestic…")
                .expect("Quit Kestic… tray entry")
                .id;

            // Case 1: Stale `window_active(true)` without an active `RegisterGui` connection must
            // still spawn GUI for both Open and Quit (--confirm-quit).
            client
                .window_active(true, "overview")
                .expect("stale window_active(true)");

            click_dbusmenu_item(&client_conn, &sni_svc, open_id);
            let lines1 = wait_for_log_lines(1);
            assert_eq!(lines1[0], "ARG:");

            click_dbusmenu_item(&client_conn, &sni_svc, quit_id);
            let lines2 = wait_for_log_lines(2);
            assert_eq!(lines2[1], "ARG:--confirm-quit");

            // Case 2: Persistent registered GUI connection suppresses duplicate spawns even when
            // `window_active` is false (e.g. unfocused window) while emitting D-Bus signals.
            let gui_conn = block_on(Connection::session()).expect("persistent gui session conn");
            let gui_unique_name = gui_conn
                .unique_name()
                .expect("gui unique name")
                .as_str()
                .to_string();
            let gui_client = KesticClient::from_connection(
                gui_conn.clone(),
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
            );
            gui_client.register_gui().expect("RegisterGui");
            gui_client
                .window_active(false, "")
                .expect("window_active(false)");

            fs::write(&spawn_log, "").expect("truncate spawn log");
            signals.clear();

            click_dbusmenu_item(&client_conn, &sni_svc, open_id);
            signals.wait_until(Duration::from_secs(3), |sigs| {
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::ShowWindowRequested))
            });

            signals.clear();
            click_dbusmenu_item(&client_conn, &sni_svc, quit_id);
            signals.wait_until(Duration::from_secs(3), |sigs| {
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::QuitConfirmationRequested { .. }))
            });

            thread::sleep(Duration::from_millis(120));
            let suppressed_log = fs::read_to_string(&spawn_log).unwrap_or_default();
            assert!(
                suppressed_log.trim().is_empty(),
                "must not spawn duplicate GUI while registered GUI connection is alive; saw: {suppressed_log:?}"
            );

            // Case 3: Dropping the registered GUI connection makes `NameHasOwner` false so the
            // next tray Open spawns a fresh GUI instance cleanly.
            drop(gui_client);
            drop(gui_conn);
            wait_for_bus_name_released(&client_conn, &gui_unique_name, Duration::from_secs(3));

            click_dbusmenu_item(&client_conn, &sni_svc, open_id);
            let lines3 = wait_for_log_lines(1);
            assert_eq!(lines3[0], "ARG:");

            common::stop_daemon(&client, handle);
        },
    );
}

/// AC-M1-11-6: the last tray menu line, below (a) a separator, (b) names version and build
/// commit of the daemon («Kestic 0.1.0 · a561018») and is enabled; (c) `GetState` reports the
/// same commit in `daemon_build_commit`; a click (d) asks an open GUI for its window and
/// «About Kestic» (`ShowWindowRequested`, `ShowAboutRequested`) and (e) without a GUI starts one
/// with `--show-about`.
#[test]
fn ac_m1_11_6_tray_version_line_opens_about_kestic() {
    run_isolated_test(
        "ac_m1_11_6_tray_version_line_opens_about_kestic",
        "KESTIC_M1_S11_TRAY_VERSION",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let (fake_gui_bin, spawn_log) = fake_gui_logging_starts(root);

            let ready_file = root.join("daemon.ready");
            let run_cfg = DaemonRunConfig {
                assume_sni_available: false,
                kestic_binary: Some(fake_gui_bin),
                suppress_ui_spawn: false,
                ..sandbox_run_config(root)
            };
            let handle = thread::spawn(move || run_daemon(&run_cfg));
            wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client = common::connect_default_client().expect("connect client");

            let items = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let [.., separator, info] = items.as_slice() else {
                panic!("tray menu too short: {items:?}");
            };
            assert_eq!(
                separator.kind, "separator",
                "(a) separator above: {items:?}"
            );
            assert_eq!(
                info.label,
                format!(
                    "Kestic {} · {}",
                    kestic_daemon::daemon_version(),
                    kestic_daemon::build_commit()
                ),
                "(b) version line"
            );
            assert!(info.enabled, "(b) version line must be clickable");
            assert_eq!(
                client.get_state().expect("GetState").daemon_build_commit,
                kestic_daemon::build_commit(),
                "(c) GetState commit"
            );

            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            click_dbusmenu_item(&client_conn, &sni_svc, info.id);
            let sigs = signals.wait_until(Duration::from_secs(3), |sigs| {
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::ShowAboutRequested))
            });
            let position = |wanted: fn(&CapturedKesticSignal) -> bool| sigs.iter().position(wanted);
            let window = position(|s| matches!(s, CapturedKesticSignal::ShowWindowRequested));
            let about = position(|s| matches!(s, CapturedKesticSignal::ShowAboutRequested));
            assert!(about.is_some(), "(d) ShowAboutRequested missing: {sigs:?}");
            assert!(
                window.is_some(),
                "(d) ShowWindowRequested missing: {sigs:?}"
            );
            assert!(window < about, "(d) window request first: {sigs:?}");

            let spawned = wait_for_gui_starts(&spawn_log, 1);
            assert_eq!(spawned, vec!["ARG:--show-about"], "(e) GUI start");

            common::stop_daemon(&client, handle);
        },
    );
}

/// AC-M0-11-3 (K1): the tray icon (a) is a symbolic SVG that follows the colour scheme through the
/// Breeze `ColorScheme-Text` class and `currentColor`; the tray exports (b) its name and (c) the
/// `IconThemePath` it was given on the StatusNotifierItem.
#[test]
fn ac_m0_11_3_tray_icon_svg_is_recolourable_and_exported_via_icon_theme_path() {
    run_isolated_test(
        "ac_m0_11_3_tray_icon_svg_is_recolourable_and_exported_via_icon_theme_path",
        "KESTIC_M1_S11_ICON",
        |_root| {
            let icons_dir =
                kestic_test_support::workspace::workspace_root().join("packaging/icons");
            let svg =
                fs::read_to_string(icons_dir.join("hicolor/scalable/status/kestic-symbolic.svg"))
                    .expect("read kestic-symbolic.svg");
            assert!(
                svg.contains(".ColorScheme-Text"),
                "(a) the SVG must carry the Breeze ColorScheme-Text class"
            );
            assert!(
                svg.contains("currentColor"),
                "(a) the SVG must colour itself with currentColor"
            );

            let watcher_conn = start_fake_sni_watcher();
            let icons_str = icons_dir.to_string_lossy().into_owned();
            let tray = TrayHandle::spawn(
                KesticTrayState {
                    status: TrayStatus::Passive,
                    icon_theme_path: icons_str.clone(),
                    ..Default::default()
                },
                false,
                None,
            )
            .expect("spawn tray");
            let sni_service = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client_conn = block_on(Connection::session()).expect("session conn");

            assert_eq!(
                read_sni_string_prop(&client_conn, &sni_service, "IconName"),
                "kestic-symbolic",
                "(b) icon name"
            );
            assert_eq!(
                read_sni_string_prop(&client_conn, &sni_service, "IconThemePath"),
                icons_str,
                "(c) icon theme path"
            );
            tray.shutdown();
        },
    );
}

/// AC-M1-12-3: `TrayHandle::shutdown(&self)` shuts down `ksni` unconditionally even while a
/// second `Arc<TrayHandle>` clone is alive, and subsequent `set_full_state`/`shutdown` calls
/// remain safe.
#[test]
fn ac_m1_12_3_tray_handle_shutdown_works_with_shared_arc() {
    run_isolated_test(
        "ac_m1_12_3_tray_handle_shutdown_works_with_shared_arc",
        "KESTIC_M1_12_3_TRAY_SHUTDOWN_INNER",
        |_root| {
            let watcher_conn = start_fake_sni_watcher();
            let tray = std::sync::Arc::new(
                TrayHandle::spawn(KesticTrayState::default(), false, None).expect("spawn tray"),
            );
            let sni_service = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let shared_clone = std::sync::Arc::clone(&tray);

            shared_clone.set_full_state(KesticTrayState::default());
            tray.shutdown();
            // `ksni`'s shutdown ack arrives right before the receiver drops on its task thread.
            kestic_test_support::wait::wait_until_within(
                Duration::from_secs(5),
                "TrayHandle::shutdown(&self) closes ksni even with surviving Arc clone",
                || tray.is_closed(),
            );
            let client_conn = block_on(Connection::session()).expect("session conn");
            let dbus_proxy = block_on(zbus::fdo::DBusProxy::new(&client_conn)).expect("DBusProxy");
            kestic_test_support::wait::wait_until_within(
                Duration::from_secs(5),
                "SNI service disappears after TrayHandle::shutdown(&self)",
                || {
                    !block_on(dbus_proxy.name_has_owner(
                        zbus::names::BusName::try_from(sni_service.as_str()).expect("bus name"),
                    ))
                    .unwrap_or(true)
                },
            );
            // Repeated shutdown and post-shutdown state updates must not hang or panic.
            shared_clone.set_full_state(KesticTrayState::default());
            shared_clone.shutdown();
            assert!(shared_clone.is_closed());
        },
    );
}

/// AC-M7-701-3 (a), (d): left-clicking the tray icon (`StatusNotifierItem.Activate`) launches
/// the GUI when none is running and emits `ToggleWindowRequested`; «Open Kestic» in the tray
/// menu still emits `ShowWindowRequested`.
#[test]
fn ac_m7_701_3_tray_activate_emits_toggle_while_open_kestic_emits_show() {
    run_isolated_test(
        "ac_m7_701_3_tray_activate_emits_toggle_while_open_kestic_emits_show",
        "KESTIC_M7_701_TRAY_TOGGLE",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let (fake_gui_bin, spawn_log) = fake_gui_logging_starts(root);

            let ready_file = root.join("daemon.ready");
            let run_cfg = DaemonRunConfig {
                assume_sni_available: false,
                kestic_binary: Some(fake_gui_bin),
                suppress_ui_spawn: false,
                ..sandbox_run_config(root)
            };
            let handle = thread::spawn(move || run_daemon(&run_cfg));
            wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client = common::connect_default_client().expect("connect client");

            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );

            // (a) Left-clicking tray icon (`Activate`) launches GUI if not running and emits `ToggleWindowRequested`.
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

            let sigs = signals.wait_until(Duration::from_secs(3), |sigs| {
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::ToggleWindowRequested))
            });
            assert!(
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::ToggleWindowRequested)),
                "(a) ToggleWindowRequested missing after SNI Activate: {sigs:?}"
            );
            let spawned = wait_for_gui_starts(&spawn_log, 1);
            assert_eq!(spawned, vec!["ARG:"], "(a) GUI launched on Activate");

            // (d) «Open Kestic» menu item still emits `ShowWindowRequested`.
            let items = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let open_item = items
                .iter()
                .find(|i| i.label == "Open Kestic")
                .expect("Open Kestic menu item");
            click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);
            let sigs = signals.wait_until(Duration::from_secs(3), |sigs| {
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::ShowWindowRequested))
            });
            assert!(
                sigs.iter()
                    .any(|s| matches!(s, CapturedKesticSignal::ShowWindowRequested)),
                "(d) ShowWindowRequested missing after Open Kestic: {sigs:?}"
            );

            common::stop_daemon(&client, handle);
        },
    );
}
