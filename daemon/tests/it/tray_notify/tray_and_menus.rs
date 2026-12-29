// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! StatusNotifierItem tray matrix (`AC-M1-11-1` .. `-6`, `AC-M0-11-3`, `AC-M1-12-3`,
//! `AC-M7-701-3`), tray/daemon lock order, non-blocking menu (`AC-M6-33-6`), midnight rollover
//! (`AC-M6-40-7`), and maintenance wording.

use crate::common;

use common::daemon_rig::{DaemonRig, daemon_paths};
use common::fakes::{DesktopFakes, StdFakes};
use common::fixtures::connect_local_repo;
use common::isolation::latest_variant;
use common::restic_spy::ResticWrapper;
use common::state_wait::{backup_summary, dest_summary, wait_for_state};
use common::{
    CapturedKesticSignal, KesticSignalCollector, click_dbusmenu_item, fetch_dbusmenu_items,
    find_kestic_binary, read_sni_string_prop, read_sni_tooltip, restic_binaries_latest,
    run_isolated_test, sandbox_run_config, start_fake_sni_watcher, wait_for_bus_name_released,
    wait_for_file, wait_for_sni_service, wait_for_sni_service_at,
};
use kestic_core::clock::SystemClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, Destination, DestinationKind, MaintenanceEntrySchedule, ResticProvider, Run, RunStatus,
    Schedule, Source, TimeOfDay,
};
use kestic_core::run::history::RunHistory;
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::time_text::next_backup_text;
use kestic_daemon::dbus_api::{
    KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient, OverallStatusDto,
};
use kestic_daemon::i18n::DaemonTimeFormat;
use kestic_daemon::service::{DaemonRunConfig, run_daemon};
use kestic_daemon::tray::{KesticTrayState, TrayHandle, TrayStatus};
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::{try_poll_within, wait_for_value, wait_until_within};
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;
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
    let run_src = sub.join("src");
    fs::create_dir_all(&run_repo).expect("mkdir run repo");
    fs::create_dir_all(&run_src).expect("mkdir run src");
    fs::write(run_src.join("file.txt"), b"live run payload\n").expect("write src");

    let wrapper = ResticWrapper::create(&sub.join("wrapper"), ctx.restic_bin);
    wrapper.hold("backup");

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
            path: wrapper.path.clone(),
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
    wrapper.release("backup");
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

            assert_running_backup_sni_state(&mut ctx);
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
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), b"menu payload\n").expect("write src");

            let wrapper = ResticWrapper::create(&root.join("wrapper-menu"), &restic_bin);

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
                    path: wrapper.path.clone(),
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
            wrapper.hold("backup");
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
            wrapper.release("backup");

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

            // Case 1: Stale `window_active(true)` without an active `RegisterGui` connection.
            client
                .window_active(true, "overview")
                .expect("stale window_active(true)");

            click_dbusmenu_item(&client_conn, &sni_svc, open_id);
            let lines1 = wait_for_log_lines(1);
            assert_eq!(lines1[0], "ARG:");

            click_dbusmenu_item(&client_conn, &sni_svc, quit_id);
            let lines2 = wait_for_log_lines(2);
            assert_eq!(lines2[1], "ARG:--confirm-quit");

            // Case 2: Persistent registered GUI connection suppresses duplicate spawns.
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

            // Case 3: Dropping the registered GUI connection makes `NameHasOwner` false.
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
/// «About Kestic» and (e) without a GUI starts one with `--show-about`.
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
/// second `Arc<TrayHandle>` clone is alive.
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
            wait_until_within(
                Duration::from_secs(5),
                "TrayHandle::shutdown(&self) closes ksni even with surviving Arc clone",
                || tray.is_closed(),
            );
            let client_conn = block_on(Connection::session()).expect("session conn");
            let dbus_proxy = block_on(zbus::fdo::DBusProxy::new(&client_conn)).expect("DBusProxy");
            wait_until_within(
                Duration::from_secs(5),
                "SNI service disappears after TrayHandle::shutdown(&self)",
                || {
                    !block_on(dbus_proxy.name_has_owner(
                        zbus::names::BusName::try_from(sni_service.as_str()).expect("bus name"),
                    ))
                    .unwrap_or(true)
                },
            );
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

/// How long the tray menu is opened over and over while the backup reports progress.
const HAMMER_FOR: Duration = Duration::from_secs(6);
/// A `GetState` slower than this means the daemon is stuck.
const RESPONSIVE_WITHIN: Duration = Duration::from_secs(5);

fn status_chunk(count: usize) -> String {
    let mut out = String::with_capacity(count * 170);
    for i in 0..count {
        let percent = (i as f64) / (count as f64);
        out.push_str(&format!(
            "{{\"message_type\":\"status\",\"percent_done\":{percent:.6},\"total_files\":1000,\"files_done\":{i},\"total_bytes\":104857600,\"bytes_done\":{i},\"seconds_elapsed\":1,\"seconds_remaining\":30}}\n"
        ));
    }
    out
}

fn get_state_within(client: &KesticClient, timeout: Duration) -> bool {
    let client = client.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(client.get_state().is_ok());
    });
    rx.recv_timeout(timeout).unwrap_or(false)
}

/// Opening the tray menu (`AboutToShow`) while a backup reports progress: (a) the daemon keeps
/// answering `GetState`, (b) every `AboutToShow` call returns, and (c) the run then finishes.
#[test]
fn tray_menu_during_backup_progress_does_not_block_daemon() {
    run_isolated_test(
        "tray_menu_during_backup_progress_does_not_block_daemon",
        "KESTIC_TRAY_LOCK_ORDER_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(
                root,
                &variant,
                "TrayLock",
                datetime!(2026-12-01 09:00:00 UTC),
                |opts| opts.enable_scheduler = false,
            );
            let client = rig.daemon.client.clone();
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let fx = rig.add_backup("Docs", |_| {});
            let bid = fx.backup.id.clone();

            rig.wrapper
                .hold_with_repeated_output("backup", &status_chunk(1));
            client.start_backup(&fx.backup_id_str).expect("StartBackup");
            wait_for_state(&client, Duration::from_secs(10), "run active", |s| {
                backup_summary(s, &bid).active_run.is_some()
            });

            let stop = Arc::new(AtomicBool::new(false));
            let menu_calls = Arc::new(AtomicUsize::new(0));
            let hammer = {
                let stop = Arc::clone(&stop);
                let menu_calls = Arc::clone(&menu_calls);
                thread::spawn(move || {
                    let conn = block_on(Connection::session()).expect("session bus");
                    while !stop.load(Ordering::SeqCst) {
                        block_on(conn.call_method(
                            Some(sni_service.as_str()),
                            "/MenuBar",
                            Some("com.canonical.dbusmenu"),
                            "AboutToShow",
                            &(0i32,),
                        ))
                        .expect("AboutToShow");
                        menu_calls.fetch_add(1, Ordering::SeqCst);
                    }
                })
            };

            let started = Instant::now();
            while started.elapsed() < HAMMER_FOR {
                assert!(
                    get_state_within(&client, RESPONSIVE_WITHIN),
                    "(a) daemon did not answer GetState within {RESPONSIVE_WITHIN:?} while the \
                     tray menu was opened {} times",
                    menu_calls.load(Ordering::SeqCst)
                );
                // quiet window: the daemon keeps answering for all of HAMMER_FOR
                thread::sleep(Duration::from_millis(200));
            }

            stop.store(true, Ordering::SeqCst);
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(hammer.join().is_ok());
            });
            assert_eq!(
                rx.recv_timeout(RESPONSIVE_WITHIN),
                Ok(true),
                "(b) AboutToShow calls returned"
            );
            assert!(
                menu_calls.load(Ordering::SeqCst) > 0,
                "(b) the tray menu was opened at least once"
            );

            rig.wrapper.release("backup");
            wait_for_state(&client, Duration::from_secs(60), "run finished", |s| {
                backup_summary(s, &bid).active_run.is_none()
            });
            rig.daemon.stop();
        },
    );
}

/// Longest `AboutToShow` may take (`AC-M6-33-6`).
const MENU_WITHIN: Duration = Duration::from_millis(500);

struct SilentServer {
    url: String,
    hold: Arc<AtomicBool>,
    held: Arc<Mutex<Vec<TcpStream>>>,
    held_count: Arc<AtomicUsize>,
}

impl SilentServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind silent server");
        let url = format!(
            "http://127.0.0.1:{}/",
            listener.local_addr().expect("local addr").port()
        );
        let hold = Arc::new(AtomicBool::new(false));
        let held = Arc::new(Mutex::new(Vec::new()));
        let held_count = Arc::new(AtomicUsize::new(0));
        {
            let hold = Arc::clone(&hold);
            let held = Arc::clone(&held);
            let held_count = Arc::clone(&held_count);
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    if hold.load(Ordering::SeqCst) {
                        held.lock().expect("held streams").push(stream);
                        held_count.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
        Self {
            url,
            hold,
            held,
            held_count,
        }
    }

    fn go_silent(&self) {
        self.hold.store(true, Ordering::SeqCst);
    }

    fn release(&self) {
        self.hold.store(false, Ordering::SeqCst);
        self.held.lock().expect("held streams").clear();
    }
}

fn time_about_to_show(conn: &Connection, sni_service: &str) -> Duration {
    let started = Instant::now();
    block_on(conn.call_method(
        Some(sni_service),
        "/MenuBar",
        Some("com.canonical.dbusmenu"),
        "AboutToShow",
        &(0i32,),
    ))
    .expect("AboutToShow");
    started.elapsed()
}

/// AC-M6-33-6: with a destination whose check takes more than 10 s, (a) the tray menu opens
/// (`AboutToShow` replies) within 500 ms instead of waiting for the check.
#[test]
fn ac_m6_33_6_tray_menu_does_not_wait_for_destination_check() {
    run_isolated_test(
        "ac_m6_33_6_tray_menu_does_not_wait_for_destination_check",
        "KESTIC_M6_S33_TRAY_MENU_INNER",
        |root| {
            let fakes = StdFakes::start();
            let server = SilentServer::start();
            let variant = latest_variant();
            let sub = variant.sub("TrayMenu");
            let (config_path, _) = daemon_paths(root, &sub);
            let dest = Destination::new(
                "Slow REST",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: None,
                },
            )
            .expect("destination");
            save_config(
                &config_path,
                &AppConfig {
                    destinations: vec![dest],
                    ..Default::default()
                },
            )
            .expect("save config");

            let rig = DaemonRig::start_on(
                root,
                &variant,
                &sub,
                &variant.bus_name("TrayMenu"),
                datetime!(2026-12-01 09:00:00 UTC),
                |opts| opts.enable_scheduler = false,
            );
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));

            server.go_silent();
            rig.clock.advance(Duration::from_secs(61));
            let elapsed = time_about_to_show(&fakes.sni_conn, &sni_service);

            wait_until_within(
                Duration::from_secs(5),
                "precondition: opening the menu starts the check, which waits on the server",
                || server.held_count.load(Ordering::SeqCst) > 0,
            );
            assert!(
                elapsed < MENU_WITHIN,
                "(a) AboutToShow replied after {elapsed:?}, not within {MENU_WITHIN:?}"
            );

            server.release();
            rig.daemon.stop();
        },
    );
}

/// AC-M6-40-7 (a), (b): the day names follow the daemon's clock past midnight and match the card
/// text from `core`.
#[test]
fn ac_m6_40_7_new_day_renames_the_next_backup() {
    run_isolated_test(
        "ac_m6_40_7_new_day_renames_the_next_backup",
        "KESTIC_M6_40_7_MIDNIGHT_INNER",
        |root| {
            common::fixtures::set_daemon_language("en");
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let sub = variant.sub("TrayTimesMidnight");
            let bus_name = variant.bus_name("TrayTimesMidnight");
            let before_midnight = datetime!(2026-12-01 22:59:00 UTC);
            let slot_utc = datetime!(2026-12-02 11:00:00 UTC);
            let tz = TimezoneSpec::Named("Europe/Zurich".to_string());
            let rig = DaemonRig::start_on(root, &variant, &sub, &bus_name, before_midnight, |_| {});
            let dest = rig.add_destination("NAS", |_| {});
            rig.add_backup_to(&dest, "Home", |_| {});
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let tray_lists = |expected: &str| {
                let mut labels = Vec::new();
                let found = try_poll_within(Duration::from_secs(10), || {
                    labels = fetch_dbusmenu_items(&fakes.sni_conn, &sni_service)
                        .into_iter()
                        .map(|e| e.label)
                        .collect::<Vec<_>>();
                    labels.iter().any(|l| l == expected).then_some(())
                })
                .is_some();
                (found, labels)
            };
            let expected_before = "Next backup: tomorrow 12:00";
            let (before, labels) = tray_lists(expected_before);
            assert!(before, "(a) tray before midnight: {labels:?}");
            assert_eq!(
                expected_before,
                next_backup_text(slot_utc, before_midnight, &tz, &DaemonTimeFormat),
                "(b) tray and card text before midnight"
            );

            let signals =
                KesticSignalCollector::start(&bus_name, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
            let midnight = datetime!(2026-12-01 23:00:30 UTC);
            rig.clock.set(midnight);
            let new_day_state = |sigs: &[CapturedKesticSignal]| {
                sigs.iter().any(|s| match s {
                    CapturedKesticSignal::StatusChanged(json) => {
                        serde_json::from_str::<OverallStatusDto>(json)
                            .is_ok_and(|st| st.now_unix >= midnight.unix_timestamp())
                    }
                    _ => false,
                })
            };
            let captured = signals.wait_until(Duration::from_secs(10), new_day_state);
            assert!(
                new_day_state(&captured),
                "(a) the GUI gets the state of the new day: {captured:?}"
            );
            let expected_after = "Next backup: today 12:00";
            let (after, labels) = tray_lists(expected_after);
            assert!(after, "(a) tray after midnight: {labels:?}");
            assert_eq!(
                expected_after,
                next_backup_text(slot_utc, midnight, &tz, &DaemonTimeFormat),
                "(b) tray and card text after midnight"
            );
            rig.daemon.stop();
        },
    );
}

/// A running maintenance shows maintenance wording («Maintaining ‹Dest›»)
/// in the overall headline and the tray menu instead of «‹Dest›: backing up · 0%».
#[test]
fn m3_running_maintenance_shows_maintenance_wording() {
    run_isolated_test(
        "m3_running_maintenance_shows_maintenance_wording",
        "KESTIC_M3_REG_MAINTTEXT_INNER",
        |root| {
            let fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegMaintText",
                datetime!(2026-12-01 11:59:55 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let clock = &rig.clock;
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let dest = rig.add_destination("MaintZiel", |d| {
                d.maintenance.prune = MaintenanceEntrySchedule::Daily {
                    time: TimeOfDay::new(13, 0).expect("valid time"),
                };
            });

            rig.wrapper.hold("prune");
            clock.set(datetime!(2026-12-01 12:00:05 UTC));
            let running = wait_for_state(client, Duration::from_secs(15), "maintenance", |s| {
                dest_summary(s, &dest.id).maintenance_running
            });
            let active = running.overall.active_run_info();
            assert_eq!(
                kestic_i18n::messages::overall_headline(
                    &running
                        .overall
                        .counts(running.backups.len(), &running.destinations),
                    active.as_ref(),
                    None,
                )
                .english(),
                "Maintaining MaintZiel",
                "C3: overall headline uses maintenance wording"
            );
            let items = fetch_dbusmenu_items(client.connection(), &sni_service);
            let labels: Vec<&str> = items.iter().map(|m| m.label.as_str()).collect();
            assert!(
                labels.contains(&"Maintaining MaintZiel"),
                "C3: tray menu shows maintenance wording: {labels:?}"
            );
            assert!(
                labels.iter().all(|l| !l.contains("backing up")),
                "C3: no backup wording for a maintenance run: {labels:?}"
            );

            rig.wrapper.release("prune");
            rig.daemon.stop();
        },
    );
}

/// AC-M19-875-1 (a, b): when all backups are fine and one destination has a failed check,
/// both the shared overall headline and the System Tray menu show the destination problem text.
#[test]
fn ac_m19_875_1_destination_problem_in_headline_and_tray() {
    run_isolated_test(
        "ac_m19_875_1_destination_problem_in_headline_and_tray",
        "KESTIC_M19_875_DEST_HEADLINE_INNER",
        |root| {
            let fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M19DestHeadline",
                datetime!(2026-12-01 12:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let fx = rig.add_backup("Docs", |_| {});

            client
                .start_backup(&fx.backup_id_str)
                .expect("start backup");
            wait_for_state(client, Duration::from_secs(15), "backup ok", |s| {
                s.backups
                    .iter()
                    .any(|b| b.backup.id == fx.backup.id && b.last_success_at_unix.is_some())
            });

            rig.wrapper.fail("check", 1, "check failed");
            let dest = rig.add_destination("CheckZiel", |d| {
                d.maintenance.check = MaintenanceEntrySchedule::Daily {
                    time: TimeOfDay::new(13, 0).expect("valid time"),
                };
            });
            client
                .run_destination_maintenance(dest.id.as_str())
                .expect("run maintenance");
            let state = wait_for_state(client, Duration::from_secs(15), "check failed", |s| {
                dest_summary(s, &dest.id)
                    .last_maintenance_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Error)
            });

            let expected = "1 destination has a problem";
            assert_eq!(
                kestic_i18n::messages::overall_headline(
                    &state
                        .overall
                        .counts(state.backups.len(), &state.destinations),
                    state.overall.active_run_info().as_ref(),
                    None,
                )
                .english(),
                expected,
                "AC-M19-875-1(a): headline names the destination problem"
            );
            let items = fetch_dbusmenu_items(client.connection(), &sni_service);
            let labels: Vec<&str> = items.iter().map(|m| m.label.as_str()).collect();
            assert!(
                labels.contains(&expected),
                "AC-M19-875-1(b): tray shows the same destination problem text: {labels:?}"
            );

            rig.daemon.stop();
        },
    );
}

fn read_daemon_tray_labels(
    root: &Path,
    watcher_conn: &Connection,
    sni_idx: usize,
    lang: &str,
    sub_name: &str,
) -> Vec<String> {
    let sub = root.join(sub_name);
    let ready_file = sub.join("daemon.ready");
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let _proc = KillOnDrop::spawn(
        Command::new(find_kestic_binary())
            .args([
                "daemon",
                "--require-sni",
                "--no-job-view",
                "--no-portal-inhibit",
                "--suppress-ui-spawn",
                "--no-meta-snapshots",
                "--no-monitors",
                "--no-scheduler",
                "--no-binary-watch",
                "--config-path",
            ])
            .arg(sub.join("config.toml"))
            .arg("--state-dir")
            .arg(sub.join("state"))
            .arg("--ready-file")
            .arg(&ready_file)
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env("LANG", "en_US.UTF-8")
            .env("LANGUAGE", lang)
            .env("DBUS_SESSION_BUS_ADDRESS", &dbus_addr)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        "kestic daemon tray i18n",
    );
    wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
    let sni_svc = wait_for_sni_service_at(watcher_conn, sni_idx, Duration::from_secs(5));
    let client = common::connect_default_client().expect("connect daemon client");
    let labels = fetch_dbusmenu_items(client.connection(), &sni_svc)
        .into_iter()
        .map(|entry| entry.label)
        .collect();
    client.confirm_quit().expect("confirm quit");
    wait_for_bus_name_released(client.connection(), KESTIC_BUS_NAME, Duration::from_secs(5));
    labels
}

/// AC-M1-16-2: System Tray menu labels fetched from a real `kestic daemon` subprocess follow
/// `LANGUAGE=de` vs. `LANGUAGE=en` (with `LANG=en_US.UTF-8` and `LC_ALL`/`LC_MESSAGES` unset).
#[test]
fn ac_m1_16_2_tray_menu_localized_de_and_en() {
    run_isolated_test(
        "ac_m1_16_2_tray_menu_localized_de_and_en",
        "KESTIC_M1_16_2_TRAY_INNER",
        |root| {
            let fakes = DesktopFakes::start();
            let de_expected = [
                "Kestic öffnen",
                "Jetzt sichern",
                "Alle Backups",
                "Zeitpläne pausieren",
                "Dateien wiederherstellen…",
                "Kestic beenden…",
            ];
            let en_expected = [
                "Open Kestic",
                "Back Up Now",
                "All Backups",
                "Pause Schedules",
                "Restore Files…",
                "Quit Kestic…",
            ];

            let de_labels = read_daemon_tray_labels(root, &fakes.sni_conn, 0, "de", "tray-de");
            for expected in de_expected {
                assert!(
                    de_labels.iter().any(|l| l == expected),
                    "DE tray menu missing {expected:?}: {de_labels:?}"
                );
            }
            for forbidden in en_expected {
                assert!(
                    !de_labels.iter().any(|l| l == forbidden),
                    "DE tray menu leaked EN label {forbidden:?}: {de_labels:?}"
                );
            }

            let en_labels = read_daemon_tray_labels(root, &fakes.sni_conn, 1, "en", "tray-en");
            for expected in en_expected {
                assert!(
                    en_labels.iter().any(|l| l == expected),
                    "EN tray menu missing {expected:?}: {en_labels:?}"
                );
            }
            for forbidden in de_expected {
                assert!(
                    !en_labels.iter().any(|l| l == forbidden),
                    "EN tray menu leaked DE label {forbidden:?}: {en_labels:?}"
                );
            }
        },
    );
}
