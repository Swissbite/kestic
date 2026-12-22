// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S05 tray entry «Restore Files…»: enabled with a destination, disabled with its reason
//! without one, and opening the main window on the tab «Restore».

use crate::common;

use common::m3::{StdFakes, connect_local_repo, latest_variant};
use common::m4::{RawSnapshot, small_tree, write_snapshot};
use common::m4_restore::RestoreFixture;
use common::{
    CapturedKesticSignal, KesticSignalCollector, TrayMenuEntry, click_dbusmenu_item,
    fetch_dbusmenu_items, restic_binaries_latest, run_isolated_test, sandbox_run_config,
    start_fake_sni_watcher, wait_for_file, wait_for_sni_service, wait_for_sni_service_at,
};
use kestic_core::destination::local::file_url;
use kestic_core::model::{Destination, DestinationKind, ResticProvider};
use kestic_daemon::dbus_api::{
    KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, RestoreOverwrite, RestoreTarget,
};
use kestic_daemon::service::{DaemonRunConfig, run_daemon};
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::{try_poll_every, wait_for_value};
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;
use zbus::{Connection, block_on};

fn restore_entry(items: &[TrayMenuEntry]) -> TrayMenuEntry {
    items
        .iter()
        .find(|i| i.label.starts_with("Restore Files…"))
        .cloned()
        .unwrap_or_else(|| panic!("no «Restore Files…» entry: {items:?}"))
}

/// AC-M4-05-24 + AC-M6-06-6 (a): the tray entry «Restore Files…» is (a) enabled even without
/// a configured destination (replacing AC-M4-05-24 (b)) and with a destination that holds only
/// snapshots without a Kestic tag, and (c) a click opens the main window on the tab «Restore»
/// (`ShowWindowRequested`, then `ShowRestoreRequested`; without a GUI it starts one with
/// `--show-restore`).
#[test]
fn ac_m4_05_24_tray_entry_restore_files() {
    run_isolated_test(
        "ac_m4_05_24_tray_entry_restore_files",
        "KESTIC_AC_M4_05_24_INNER",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let (_, restic) = restic_binaries_latest().pop().expect("restic binary");

            let handle = thread::spawn({
                let cfg = DaemonRunConfig {
                    assume_sni_available: false,
                    ..sandbox_run_config(root)
                };
                move || run_daemon(&cfg)
            });
            wait_for_file(&root.join("daemon.ready"), common::DAEMON_READY_TIMEOUT);
            let sni = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client = common::connect_default_client().expect("connect client");
            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: restic.clone(),
                })
                .expect("set provider");

            let entry = restore_entry(&fetch_dbusmenu_items(&client_conn, &sni));
            assert!(entry.enabled, "AC-M6-06-6 (a): enabled without destination");
            assert_eq!(
                entry.label, "Restore Files…",
                "AC-M6-06-6 (a): plain label without destination"
            );

            let repo = root.join("repo-foreign");
            let dest = Destination::new("NAS", DestinationKind::Local { path: repo.clone() })
                .expect("dest");
            let password = connect_local_repo(&client, &restic, &dest);
            write_snapshot(
                &restic,
                &repo,
                &password,
                root,
                &RawSnapshot {
                    tag: "daily",
                    time: "2026-11-15 12:00:00",
                    host: "elsewhere",
                },
            );
            let entry = restore_entry(&fetch_dbusmenu_items(&client_conn, &sni));
            assert!(entry.enabled, "(a) enabled with a destination: {entry:?}");
            assert_eq!(entry.label, "Restore Files…", "(a) plain label");

            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            click_dbusmenu_item(&client_conn, &sni, entry.id);
            let sigs = signals.wait_until(Duration::from_secs(3), |s| {
                s.iter()
                    .any(|x| matches!(x, CapturedKesticSignal::ShowRestoreRequested))
            });
            let window = sigs
                .iter()
                .position(|s| matches!(s, CapturedKesticSignal::ShowWindowRequested));
            let restore = sigs
                .iter()
                .position(|s| matches!(s, CapturedKesticSignal::ShowRestoreRequested));
            assert!(restore.is_some(), "(c) ShowRestoreRequested: {sigs:?}");
            assert!(
                window.is_some() && window < restore,
                "(c) window first: {sigs:?}"
            );
            common::stop_daemon(&client, handle);

            // Without a GUI the daemon starts one on the tab «Restore».
            let log = root.join("gui-spawns.log");
            let fake_gui = root.join("fake-kestic-gui");
            write_executable(
                &fake_gui,
                &format!(
                    "#!/bin/sh\nprintf 'ARG:%s\\n' \"$*\" >> \"{}\"\n",
                    log.display()
                ),
            );
            fs::remove_file(root.join("daemon.ready")).expect("remove ready file");
            let handle = thread::spawn({
                let cfg = DaemonRunConfig {
                    assume_sni_available: false,
                    kestic_binary: Some(fake_gui),
                    suppress_ui_spawn: false,
                    ..sandbox_run_config(root)
                };
                move || run_daemon(&cfg)
            });
            wait_for_file(&root.join("daemon.ready"), common::DAEMON_READY_TIMEOUT);
            let sni = wait_for_sni_service_at(&watcher_conn, 1, Duration::from_secs(5));
            let client = common::connect_default_client().expect("connect client");
            let entry = restore_entry(&fetch_dbusmenu_items(&client_conn, &sni));
            click_dbusmenu_item(&client_conn, &sni, entry.id);
            assert_eq!(
                gui_starts(&log),
                vec!["ARG:--show-restore"],
                "(c) GUI start"
            );
            common::stop_daemon(&client, handle);
        },
    );
}

fn cancel_entry(conn: &Connection, sni: &str) -> TrayMenuEntry {
    fetch_dbusmenu_items(conn, sni)
        .into_iter()
        .find(|i| i.label == "Cancel Running Backup")
        .expect("no «Cancel Running Backup» entry")
}

/// Waits until the tray menu shows a line containing `text` (the tray follows the daemon's
/// state asynchronously).
fn wait_for_menu_line(conn: &Connection, sni: &str, text: &str) -> Vec<TrayMenuEntry> {
    wait_for_value(
        Duration::from_secs(15),
        &format!("a tray menu line with {text:?}"),
        || fetch_dbusmenu_items(conn, sni),
        |items| items.iter().any(|i| i.label.contains(text)),
    )
}

/// AC-M4-05-24: the tray entry «Cancel Running Backup» is (d) disabled while only a restore
/// runs and (e) enabled while a backup runs beside it.
#[test]
fn ac_m4_05_24_cancel_backup_entry_ignores_a_running_restore() {
    run_isolated_test(
        "ac_m4_05_24_cancel_backup_entry_ignores_a_running_restore",
        "KESTIC_AC_M4_05_24_CANCEL_INNER",
        |root| {
            let fakes = StdFakes::start();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4TC", small_tree, |_| {});
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));

            fx.rig.wrapper.hold("restore");
            fx.start_restore(
                &["a.txt"],
                RestoreTarget::NewFolder {
                    dir: fx.new_dir("tray").to_string_lossy().into_owned(),
                },
                RestoreOverwrite::Never,
                None,
            )
            .expect("StartRestore");
            fx.rig
                .wrapper
                .wait_for('S', "restore", 1, Duration::from_secs(30));
            wait_for_menu_line(&client_conn, &sni, "restoring");
            let entry = cancel_entry(&client_conn, &sni);
            assert!(!entry.enabled, "(d) disabled while only a restore runs");

            fx.rig.wrapper.hold("backup");
            fx.rig
                .daemon
                .client
                .start_backup(fx.backup.id.as_str())
                .expect("StartBackup");
            fx.rig
                .wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(30));
            wait_for_menu_line(&client_conn, &sni, "backing up");
            let entry = cancel_entry(&client_conn, &sni);
            assert!(entry.enabled, "(e) enabled while a backup runs");

            fx.rig.wrapper.release("backup");
            fx.rig.wrapper.release("restore");
            fx.rig.daemon.stop();
        },
    );
}

fn gui_starts(log: &Path) -> Vec<String> {
    let read = || -> Vec<String> {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    };
    // No line within the limit is a result too: the callers check the lines.
    try_poll_every(Duration::from_secs(3), Duration::from_millis(20), || {
        Some(read()).filter(|lines| !lines.is_empty())
    })
    .unwrap_or_else(read)
}

/// A running restore shows its progress in its Plasma job, not only at the end: (a) an update
/// with restic's percentage and (b) the restore's text with that percentage.
#[test]
fn m4_s05_restore_shows_its_progress_in_plasma() {
    run_isolated_test(
        "m4_s05_restore_shows_its_progress_in_plasma",
        "KESTIC_M4_S05_JOB_PROGRESS_INNER",
        |root| {
            let job_view = common::fakes::FakeJobViewHandle::start("org.kde.JobViewServer");
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RJ", small_tree, |o| {
                o.enable_job_view = true;
            });
            fx.rig.wrapper.hold_with_output(
                "restore",
                "{\"message_type\":\"status\",\"percent_done\":0.25,\"files_done\":1,\
                 \"bytes_done\":10,\"total_bytes\":40,\"seconds_elapsed\":1}\n",
            );
            let target = RestoreTarget::NewFolder {
                dir: fx.new_dir("progress").to_string_lossy().into_owned(),
            };
            let run_id = fx
                .start_restore(&["a.txt"], target, RestoreOverwrite::Never, None)
                .expect("StartRestore");
            kestic_test_support::wait::wait_until("progress update", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, _)| *pct == 25)
            });
            let updates = rec.updates.lock().expect("lock").clone();
            assert!(updates.iter().any(|(pct, _)| *pct == 25), "(a) {updates:?}");
            assert!(
                updates.iter().any(|(pct, msg)| *pct == 25
                    && msg.contains("restoring")
                    && msg.contains("25%")),
                "(b) {updates:?}"
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&run_id);
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M4-05-30 (daemon part): the Plasma job of a restore shows the speed from the growth of
/// the bytes restored over the daemon's clock: (a) none from status lines at one moment, and
/// (b) 4 MiB/s from a line 1 s later with 4 MiB more.
#[test]
fn ac_m4_05_30_restore_job_shows_the_speed_of_the_bytes_restored() {
    run_isolated_test(
        "ac_m4_05_30_restore_job_shows_the_speed_of_the_bytes_restored",
        "KESTIC_AC_M4_05_30_INNER",
        |root| {
            const MIB: u64 = 1024 * 1024;
            let job_view = common::fakes::FakeJobViewHandle::start("org.kde.JobViewServer");
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RS", small_tree, |o| {
                o.enable_job_view = true;
            });
            let line = |bytes: u64| {
                format!(
                    "{{\"message_type\":\"status\",\"percent_done\":0.25,\"files_restored\":1,\
                     \"bytes_restored\":{bytes},\"total_bytes\":{}}}\n",
                    40 * MIB
                )
            };
            fx.rig
                .wrapper
                .hold_with_repeated_output("restore", &line(MIB));
            let target = RestoreTarget::NewFolder {
                dir: fx.new_dir("speed").to_string_lossy().into_owned(),
            };
            let run_id = fx
                .start_restore(&["a.txt"], target, RestoreOverwrite::Never, None)
                .expect("StartRestore");
            kestic_test_support::wait::wait_until("first progress update", || {
                !rec.sizes.lock().expect("lock").is_empty()
            });
            assert!(
                rec.sizes
                    .lock()
                    .expect("lock")
                    .iter()
                    .all(|(_, _, speed)| *speed == 0),
                "(a) no speed from lines at one moment"
            );
            // The 5 MiB line comes at the same moment first, which changes no speed; the clock
            // moves once the job view shows it, so no older line follows the move.
            std::fs::write(
                format!("{}.restore.repeat", fx.rig.wrapper.hold.display()),
                line(5 * MIB),
            )
            .expect("write the next status line");
            kestic_test_support::wait::wait_until("progress of the 5 MiB line", || {
                rec.sizes
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(bytes, _, _)| *bytes == 5 * MIB)
            });
            fx.rig.clock.advance(Duration::from_secs(1));
            kestic_test_support::wait::wait_until("progress with a speed", || {
                rec.sizes
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(_, _, speed)| *speed > 0)
            });
            let speeds: Vec<u64> = rec
                .sizes
                .lock()
                .expect("lock")
                .iter()
                .map(|(_, _, speed)| *speed)
                .filter(|s| *s > 0)
                .collect();
            assert!(
                speeds.iter().all(|s| *s == 4 * MIB),
                "(b) 4 MiB more after 1 s: {speeds:?}"
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&run_id);
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M7-496-1 (FR-53): a running restore passes its target folder to Plasma JobView in both
/// (a) `requestView` `hints` (`labelName0`, shortened `label0` with `~` under `$HOME`, and
/// percent-encoded `file://` `destUrl`) and (b) every `JobViewV3.update`, in English and German.
#[test]
fn ac_m7_496_1_restore_job_view_carries_target_folder_and_dest_url() {
    run_isolated_test(
        "ac_m7_496_1_restore_job_view_carries_target_folder_and_dest_url",
        "KESTIC_AC_M7_496_1_INNER",
        |root| {
            let job_view = common::fakes::FakeJobViewHandle::start("org.kde.JobViewServer");
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M7JV", small_tree, |o| {
                o.enable_job_view = true;
            });
            fx.rig.wrapper.hold_with_output(
                "restore",
                "{\"message_type\":\"status\",\"percent_done\":0.46,\"files_done\":1,\
                 \"bytes_done\":46,\"total_bytes\":100,\"seconds_elapsed\":2}\n",
            );
            let home = std::env::var_os("HOME").expect("isolated HOME");
            let target_dir = Path::new(&home).join("Restored").join("My Folder #1");
            let expected_short = "~/Restored/My Folder #1";
            let expected_url = file_url(&target_dir);
            assert!(
                expected_url.ends_with("/Restored/My%20Folder%20%231"),
                "expected percent-encoded URL: {expected_url}"
            );
            let target = RestoreTarget::NewFolder {
                dir: target_dir.to_string_lossy().into_owned(),
            };
            let run_id = fx
                .start_restore(&["a.txt"], target, RestoreOverwrite::Never, None)
                .expect("StartRestore");
            kestic_test_support::wait::wait_until("restore progress update", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, _)| *pct == 46)
            });
            let req_dest = rec.request_dest.lock().expect("lock").clone();
            assert_eq!(
                req_dest.label_name.as_deref(),
                Some("Folder"),
                "(a) requestView labelName0: {req_dest:?}"
            );
            assert_eq!(
                req_dest.label_value.as_deref(),
                Some(expected_short),
                "(a) requestView label0: {req_dest:?}"
            );
            assert_eq!(
                req_dest.dest_url.as_deref(),
                Some(expected_url.as_str()),
                "(a) requestView destUrl: {req_dest:?}"
            );

            let update_dests = rec.update_dests.lock().expect("lock").clone();
            assert!(!update_dests.is_empty(), "(b) expected update calls");
            assert!(
                update_dests.iter().all(|d| {
                    d.label_name.as_deref() == Some("Folder")
                        && d.label_value.as_deref() == Some(expected_short)
                        && d.dest_url.as_deref() == Some(expected_url.as_str())
                }),
                "(b) every update carries labelName0, label0 and destUrl: {update_dests:?}"
            );

            fx.rig.wrapper.release("restore");
            fx.wait_run(&run_id);

            // Verify German daemon locale localizes labelName0 to «Ordner».
            common::po_translator::set_daemon_language("de");
            rec.updates.lock().expect("lock").clear();
            rec.update_dests.lock().expect("lock").clear();
            fx.rig.wrapper.hold_with_output(
                "restore",
                "{\"message_type\":\"status\",\"percent_done\":0.50,\"files_done\":1,\
                 \"bytes_done\":50,\"total_bytes\":100,\"seconds_elapsed\":2}\n",
            );
            let target_de = Path::new(&home).join("Wiederhergestellt").join("Ordner 1");
            let expected_short_de = "~/Wiederhergestellt/Ordner 1";
            let expected_url_de = file_url(&target_de);
            let run_id_de = fx
                .start_restore(
                    &["a.txt"],
                    RestoreTarget::NewFolder {
                        dir: target_de.to_string_lossy().into_owned(),
                    },
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore (de)");
            kestic_test_support::wait::wait_until("restore progress update (de)", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, _)| *pct == 50)
            });
            let req_dest_de = rec.request_dest.lock().expect("lock").clone();
            assert_eq!(
                req_dest_de.label_name.as_deref(),
                Some("Ordner"),
                "(a, de) requestView labelName0: {req_dest_de:?}"
            );
            assert_eq!(
                req_dest_de.label_value.as_deref(),
                Some(expected_short_de),
                "(a, de) requestView label0: {req_dest_de:?}"
            );
            assert_eq!(
                req_dest_de.dest_url.as_deref(),
                Some(expected_url_de.as_str()),
                "(a, de) requestView destUrl: {req_dest_de:?}"
            );
            let update_dests_de = rec.update_dests.lock().expect("lock").clone();
            assert!(!update_dests_de.is_empty(), "(b, de) expected update calls");
            assert!(
                update_dests_de.iter().all(|d| {
                    d.label_name.as_deref() == Some("Ordner")
                        && d.label_value.as_deref() == Some(expected_short_de)
                        && d.dest_url.as_deref() == Some(expected_url_de.as_str())
                }),
                "(b, de) every update carries labelName0, label0 and destUrl: {update_dests_de:?}"
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&run_id_de);
            common::po_translator::set_daemon_language("en");
            fx.rig.daemon.stop();
        },
    );
}

fn json_restore_stderr_errors(count: u64) -> String {
    (1..=count)
        .map(|i| {
            format!(
                r#"{{"message_type":"error","error":{{"message":"open /f{i}: missing"}},"during":"restore","item":"/f{i}"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn wait_for_restore_progress_errors(
    signals: &KesticSignalCollector,
    run_id: &str,
    expected_errors: u64,
    expected_pct: Option<f64>,
) {
    signals.wait_until(Duration::from_secs(20), |sigs| {
        sigs.iter().any(|s| {
            matches!(
                s,
                CapturedKesticSignal::RunProgress(p)
                    if p.run_id == run_id
                        && p.errors == expected_errors
                        && expected_pct.is_none_or(|pct| (p.percent_done - pct).abs() < f64::EPSILON)
            )
        })
    });
}

/// AC-M9-155-2 (F14, FR-12, FR-53) & AC-M9-155-3 (d): a running restore whose restic emits JSON
/// `error` lines on stderr (plus non-JSON noise) reports (a) `errors == 3` live in `GetState` and
/// `RunProgress`, (b) `"3 errors"` in `JobViewV3.update` `infoMessage` (and no suffix when `0`),
/// (c) burst pacing on `> 16` errors with exact total on the next `status` line, and `"3 errors"`
/// in the real SNI tray menu while still held.
#[test]
fn ac_m9_155_2_restore_live_error_count_in_progress_and_jobview() {
    run_isolated_test(
        "ac_m9_155_2_restore_live_error_count_in_progress_and_jobview",
        "KESTIC_AC_M9_155_2_RESTORE_INNER",
        |root| {
            let job_view = common::fakes::FakeJobViewHandle::start("org.kde.JobViewServer");
            let fakes = StdFakes::start();
            let client_conn = block_on(Connection::session()).expect("session conn");
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M9R1", small_tree, |o| {
                o.enable_job_view = true;
            });
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let signals = KesticSignalCollector::start(
                &variant.bus_name("M9R1"),
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            let stdout_line = concat!(
                r#"{"message_type":"status","percent_done":0.25,"files_restored":1,"#,
                r#""bytes_restored":1048576,"total_bytes":4194304,"seconds_elapsed":1}"#,
                "\n",
            );
            let stderr_lines = format!("plain stderr noise\n{}", json_restore_stderr_errors(3));
            fx.rig
                .wrapper
                .hold_with_output_and_stderr("restore", stdout_line, &stderr_lines);
            let target = RestoreTarget::NewFolder {
                dir: fx.new_dir("live-errors").to_string_lossy().into_owned(),
            };
            let run_id = fx
                .start_restore(&["a.txt"], target, RestoreOverwrite::Never, None)
                .expect("StartRestore");

            // (a) live errors == 3 in GetState and RunProgress while still held.
            kestic_test_support::wait::wait_until("restore errors == 3", || {
                fx.rig
                    .daemon
                    .client
                    .get_state()
                    .ok()
                    .and_then(|s| s.overall.active_run_progress)
                    .is_some_and(|p| p.errors == 3 && p.bytes_done > 0)
            });
            let state = fx.rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                state.overall.active_run_progress.expect("progress").errors,
                3,
                "(a) live restore error count"
            );
            wait_for_restore_progress_errors(&signals, &run_id, 3, None);

            // (b) Plasma JobViewV3.update carries "25%" and "3 errors".
            kestic_test_support::wait::wait_until("restore job view shows 3 errors", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, msg)| *pct == 25 && msg.contains("25%") && msg.contains("3 errors"))
            });

            // (d) Real SNI tray menu shows "3 errors".
            let items = wait_for_menu_line(&client_conn, &sni, "3 errors");
            assert!(
                items.iter().any(|i| i.label.contains("3 errors")),
                "(d) tray menu must show 3 errors: {items:?}"
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&run_id);

            // (b) Clean restore with errors == 0 omits error suffix in JobViewV3.
            rec.updates.lock().expect("lock").clear();
            fx.rig.wrapper.hold_with_output("restore", stdout_line);
            let clean_target = RestoreTarget::NewFolder {
                dir: fx.new_dir("clean-restore").to_string_lossy().into_owned(),
            };
            let clean_id = fx
                .start_restore(&["a.txt"], clean_target, RestoreOverwrite::Never, None)
                .expect("StartRestore clean");
            kestic_test_support::wait::wait_until("clean restore job view 25%", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, msg)| *pct == 25 && msg.contains("25%"))
            });
            assert!(
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .all(|(_, msg)| !msg.contains("error")),
                "(b) clean restore job view must omit error suffix: {:?}",
                rec.updates.lock().expect("lock")
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&clean_id);

            // (c) Burst of 20 errors paces >16 on frozen clock; next status publishes exact 20.
            rec.updates.lock().expect("lock").clear();
            let burst_stderr = json_restore_stderr_errors(20);
            fx.rig
                .wrapper
                .hold_with_output_and_stderr("restore", "", &burst_stderr);
            let burst_target = RestoreTarget::NewFolder {
                dir: fx.new_dir("burst-restore").to_string_lossy().into_owned(),
            };
            let burst_id = fx
                .start_restore(&["a.txt"], burst_target, RestoreOverwrite::Never, None)
                .expect("StartRestore burst");
            wait_for_restore_progress_errors(&signals, &burst_id, 16, None);
            let before_max = signals
                .snapshot()
                .into_iter()
                .filter_map(|s| match s {
                    CapturedKesticSignal::RunProgress(p) if p.run_id == burst_id => Some(p.errors),
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            assert_eq!(before_max, 16, "(c) errors 17..=20 paced before status");
            let next_status = concat!(
                r#"{"message_type":"status","percent_done":0.5,"files_restored":2,"#,
                r#""bytes_restored":2097152,"total_bytes":4194304,"seconds_elapsed":2}"#,
                "\n",
            );
            fx.rig.wrapper.send_held_status("restore", next_status);
            wait_for_restore_progress_errors(&signals, &burst_id, 20, Some(50.0));
            kestic_test_support::wait::wait_until(
                "restore job view shows 20 errors at 50%",
                || {
                    rec.updates
                        .lock()
                        .expect("lock")
                        .iter()
                        .any(|(pct, msg)| *pct == 50 && msg.contains("20 errors"))
                },
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&burst_id);
            fx.rig.daemon.stop();
        },
    );
}
