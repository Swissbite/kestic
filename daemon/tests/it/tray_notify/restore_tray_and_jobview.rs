// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restore tray entries (`AC-M4-05-24`, `AC-M6-06-6`) and Plasma `JobViewServerV2` integration
//! (`AC-M3-12-1`, `AC-M3-12-2`, `AC-M4-05-30`, `AC-M7-496-1`, `AC-M9-155-2`).

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::{FakeJobViewHandle, FakeJobViewRecorder, JobDestFields, StdFakes};
use common::fixtures::{
    LocalBackupFixture, RawSnapshot, connect_local_repo, set_daemon_language, small_tree,
    write_snapshot,
};
use common::isolation::{
    ResticVariant, latest_variant, restic_binaries_latest, restic_variants_latest,
    run_isolated_test,
};
use common::restore_fixture::RestoreFixture;
use common::state_wait::{backup_summary, wait_for_state};
use common::{
    CapturedKesticSignal, DAEMON_READY_TIMEOUT, KesticSignalCollector, TrayMenuEntry,
    click_dbusmenu_item, connect_default_client, fetch_dbusmenu_items, sandbox_run_config,
    start_fake_sni_watcher, stop_daemon, wait_for_file, wait_for_sni_service,
    wait_for_sni_service_at,
};
use kestic_core::destination::local::file_url;
use kestic_core::model::{Destination, DestinationKind, ResticProvider, Run, RunStatus};
use kestic_daemon::dbus_api::{
    ActiveRunProgressDto, KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH,
    RestoreOverwrite, RestoreTarget, RunProgressPhase,
};
use kestic_daemon::job_view::{CAPABILITY_KILLABLE, JobViewHandle};
use kestic_daemon::service::{DaemonRunConfig, run_daemon};
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::{try_poll_every, wait_for_value, wait_until};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use time::macros::datetime;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::{Connection, block_on};

const JOB_VIEW_DEST: &str = "org.kde.JobViewServer";

fn restore_entry(items: &[TrayMenuEntry]) -> TrayMenuEntry {
    items
        .iter()
        .find(|i| i.label.starts_with("Restore Files…"))
        .cloned()
        .unwrap_or_else(|| panic!("no «Restore Files…» entry: {items:?}"))
}

fn cancel_entry(conn: &Connection, sni: &str) -> TrayMenuEntry {
    fetch_dbusmenu_items(conn, sni)
        .into_iter()
        .find(|i| i.label == "Cancel Running Backup")
        .expect("no «Cancel Running Backup» entry")
}

fn wait_for_menu_line(conn: &Connection, sni: &str, text: &str) -> Vec<TrayMenuEntry> {
    wait_for_value(
        Duration::from_secs(15),
        &format!("a tray menu line with {text:?}"),
        || fetch_dbusmenu_items(conn, sni),
        |items| items.iter().any(|i| i.label.contains(text)),
    )
}

fn gui_starts(log: &Path) -> Vec<String> {
    let read = || -> Vec<String> {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    };
    try_poll_every(Duration::from_secs(3), Duration::from_millis(20), || {
        Some(read()).filter(|lines| !lines.is_empty())
    })
    .unwrap_or_else(read)
}

fn assert_no_job_destination(rec: &FakeJobViewRecorder, label: &str) {
    let empty = JobDestFields::default();
    assert_eq!(
        *rec.request_dest.lock().expect("lock"),
        empty,
        "{label}: AC-M7-496-1 (c) backup requestView omits dest fields"
    );
    assert!(
        rec.update_dests
            .lock()
            .expect("lock")
            .iter()
            .all(|d| d == &empty),
        "{label}: AC-M7-496-1 (c) backup update omits dest fields"
    );
}

fn start_rig(root: &Path, variant: &ResticVariant, base: &str) -> (DaemonRig, LocalBackupFixture) {
    let rig = DaemonRig::start(
        root,
        variant,
        base,
        datetime!(2026-12-01 10:59:30 UTC),
        |opts| opts.enable_job_view = true,
    );
    let fixture = rig.add_backup("Docs", |_| {});
    (rig, fixture)
}

fn json_stderr_errors(count: u64, during: &str) -> String {
    (1..=count)
        .map(|i| {
            format!(
                r#"{{"message_type":"error","error":{{"message":"open /f{i}: denied"}},"during":"{during}","item":"/f{i}"}}"#
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn wait_for_run_progress_errors(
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

/// AC-M4-05-24 + AC-M6-06-6 (a): the tray entry «Restore Files…» is (a) enabled even without
/// a configured destination and with a destination that holds only snapshots without a Kestic
/// tag, and (c) a click opens the main window on the tab «Restore».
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
            wait_for_file(&root.join("daemon.ready"), DAEMON_READY_TIMEOUT);
            let sni = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client = connect_default_client().expect("connect client");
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
            stop_daemon(&client, handle);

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
            wait_for_file(&root.join("daemon.ready"), DAEMON_READY_TIMEOUT);
            let sni = wait_for_sni_service_at(&watcher_conn, 1, Duration::from_secs(5));
            let client = connect_default_client().expect("connect client");
            let entry = restore_entry(&fetch_dbusmenu_items(&client_conn, &sni));
            click_dbusmenu_item(&client_conn, &sni, entry.id);
            assert_eq!(
                gui_starts(&log),
                vec!["ARG:--show-restore"],
                "(c) GUI start"
            );
            stop_daemon(&client, handle);
        },
    );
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

/// A running restore shows its progress in its Plasma job, not only at the end.
#[test]
fn m4_s05_restore_shows_its_progress_in_plasma() {
    run_isolated_test(
        "m4_s05_restore_shows_its_progress_in_plasma",
        "KESTIC_M4_S05_JOB_PROGRESS_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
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
            wait_until("progress update", || {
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
/// the bytes restored over the daemon's clock.
#[test]
fn ac_m4_05_30_restore_job_shows_the_speed_of_the_bytes_restored() {
    run_isolated_test(
        "ac_m4_05_30_restore_job_shows_the_speed_of_the_bytes_restored",
        "KESTIC_AC_M4_05_30_INNER",
        |root| {
            const MIB: u64 = 1024 * 1024;
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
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
            wait_until("first progress update", || {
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
            fs::write(
                format!("{}.restore.repeat", fx.rig.wrapper.hold.display()),
                line(5 * MIB),
            )
            .expect("write the next status line");
            wait_until("progress of the 5 MiB line", || {
                rec.sizes
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(bytes, _, _)| *bytes == 5 * MIB)
            });
            fx.rig.clock.advance(Duration::from_secs(1));
            wait_until("progress with a speed", || {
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
/// (a) `requestView` `hints` and (b) every `JobViewV3.update`, in English and German.
#[test]
fn ac_m7_496_1_restore_job_view_carries_target_folder_and_dest_url() {
    run_isolated_test(
        "ac_m7_496_1_restore_job_view_carries_target_folder_and_dest_url",
        "KESTIC_AC_M7_496_1_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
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
            wait_until("restore progress update", || {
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

            set_daemon_language("de");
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
            wait_until("restore progress update (de)", || {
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
            set_daemon_language("en");
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M9-155-2 (F14, FR-12, FR-53) & AC-M9-155-3 (d): a running restore whose restic emits JSON
/// `error` lines on stderr reports (a) `errors == 3` live, (b) `"3 errors"` in `JobViewV3.update`,
/// (c) burst pacing on `> 16` errors, and `"3 errors"` in the real SNI tray menu.
#[test]
fn ac_m9_155_2_restore_live_error_count_in_progress_and_jobview() {
    run_isolated_test(
        "ac_m9_155_2_restore_live_error_count_in_progress_and_jobview",
        "KESTIC_AC_M9_155_2_RESTORE_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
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
            let stderr_lines = format!("plain stderr noise\n{}", json_stderr_errors(3, "restore"));
            fx.rig
                .wrapper
                .hold_with_output_and_stderr("restore", stdout_line, &stderr_lines);
            let target = RestoreTarget::NewFolder {
                dir: fx.new_dir("live-errors").to_string_lossy().into_owned(),
            };
            let run_id = fx
                .start_restore(&["a.txt"], target, RestoreOverwrite::Never, None)
                .expect("StartRestore");

            wait_until("restore errors == 3", || {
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
            wait_for_run_progress_errors(&signals, &run_id, 3, None);

            wait_until("restore job view shows 3 errors", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, msg)| *pct == 25 && msg.contains("25%") && msg.contains("3 errors"))
            });

            let items = wait_for_menu_line(&client_conn, &sni, "3 errors");
            assert!(
                items.iter().any(|i| i.label.contains("3 errors")),
                "(d) tray menu must show 3 errors: {items:?}"
            );
            fx.rig.wrapper.release("restore");
            fx.wait_run(&run_id);

            rec.updates.lock().expect("lock").clear();
            fx.rig.wrapper.hold_with_output("restore", stdout_line);
            let clean_target = RestoreTarget::NewFolder {
                dir: fx.new_dir("clean-restore").to_string_lossy().into_owned(),
            };
            let clean_id = fx
                .start_restore(&["a.txt"], clean_target, RestoreOverwrite::Never, None)
                .expect("StartRestore clean");
            wait_until("clean restore job view 25%", || {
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

            rec.updates.lock().expect("lock").clear();
            let burst_stderr = json_stderr_errors(20, "restore");
            fx.rig
                .wrapper
                .hold_with_output_and_stderr("restore", "", &burst_stderr);
            let burst_target = RestoreTarget::NewFolder {
                dir: fx.new_dir("burst-restore").to_string_lossy().into_owned(),
            };
            let burst_id = fx
                .start_restore(&["a.txt"], burst_target, RestoreOverwrite::Never, None)
                .expect("StartRestore burst");
            wait_for_run_progress_errors(&signals, &burst_id, 16, None);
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
            wait_for_run_progress_errors(&signals, &burst_id, 20, Some(50.0));
            wait_until("restore job view shows 20 errors at 50%", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, msg)| *pct == 50 && msg.contains("20 errors"))
            });
            fx.rig.wrapper.release("restore");
            fx.wait_run(&burst_id);
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M3-12-1 (FR-53): a starting backup run is announced to the `JobViewServerV2` fake.
#[test]
fn ac_m3_12_1_run_is_announced_with_progress_and_completion_status() {
    run_isolated_test(
        "ac_m3_12_1_run_is_announced_with_progress_and_completion_status",
        "KESTIC_M3_12_1_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            for variant in restic_variants_latest() {
                let requests_before = rec.request_count.load(Ordering::SeqCst);
                let terminations_before = rec.terminations.lock().expect("lock").len();
                rec.updates.lock().expect("lock").clear();
                let (rig, fx) = start_rig(root, &variant, "M3J1");
                let client = &rig.daemon.client;
                let bid = &fx.backup.id;
                rig.wrapper.hold("backup");

                client.start_backup(&fx.backup_id_str).expect("start run");
                wait_until("requestView", || {
                    rec.request_count.load(Ordering::SeqCst) > requests_before
                });
                assert_eq!(
                    rec.request_count.load(Ordering::SeqCst) - requests_before,
                    1,
                    "{}: (a) one view per run",
                    variant.label
                );
                assert_eq!(
                    *rec.desktop_entry.lock().expect("lock"),
                    "net.daester.Kestic",
                    "{}: (a)",
                    variant.label
                );
                assert_eq!(
                    rec.capabilities.load(Ordering::SeqCst),
                    1,
                    "{}: (a) the view is announced as killable",
                    variant.label
                );
                assert!(
                    rec.immediate.load(Ordering::SeqCst),
                    "{}: (a) the view is requested with the `immediate` hint",
                    variant.label
                );
                wait_until("progress update", || {
                    rec.updates
                        .lock()
                        .expect("lock")
                        .iter()
                        .any(|(pct, _)| *pct == 25)
                });
                assert!(
                    rec.updates
                        .lock()
                        .expect("lock")
                        .iter()
                        .any(|(pct, msg)| *pct == 25 && msg.contains("25%")),
                    "{}: (b) percent and info message: {:?}",
                    variant.label,
                    rec.updates.lock().expect("lock")
                );
                assert!(
                    rec.sizes
                        .lock()
                        .expect("lock")
                        .iter()
                        .any(|(processed, total, speed)| *processed == 1_048_576
                            && *total == 4_194_304
                            && *speed == (4_194_304 - 1_048_576) / 30),
                    "{}: (b) processed, total bytes and aligned speed are reported: {:?}",
                    variant.label,
                    rec.sizes.lock().expect("lock")
                );
                assert_no_job_destination(rec, variant.label);

                rig.wrapper.release("backup");
                wait_for_state(client, Duration::from_secs(30), "run Ok", |s| {
                    backup_summary(s, bid)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                wait_until("terminate", || {
                    rec.terminations.lock().expect("lock").len() > terminations_before
                });
                {
                    let terms = rec.terminations.lock().expect("lock");
                    assert_eq!(
                        terms[terminations_before].0, 0,
                        "{}: (c) ok run completes with code 0",
                        variant.label
                    );
                }

                {
                    let request = rec.request_sender.lock().expect("lock").clone();
                    assert!(
                        !request.is_empty(),
                        "{}: (d) requestView has a sender",
                        variant.label
                    );
                    assert_eq!(
                        *rec.update_sender.lock().expect("lock"),
                        request,
                        "{}: (d) update comes from the connection that requested the view",
                        variant.label
                    );
                    assert_eq!(
                        *rec.terminate_sender.lock().expect("lock"),
                        request,
                        "{}: (d) terminate comes from the connection that requested the view",
                        variant.label
                    );
                }

                let bad = fx.src_dir.join("unreadable.secret");
                fs::write(&bad, b"x").expect("write");
                fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).expect("chmod");
                client.start_backup(&fx.backup_id_str).expect("second run");
                wait_for_state(client, Duration::from_secs(30), "run Warning", |s| {
                    backup_summary(s, bid)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Warning)
                });
                wait_until("second terminate", || {
                    rec.terminations.lock().expect("lock").len() > terminations_before + 1
                });
                let _ = fs::set_permissions(&bad, fs::Permissions::from_mode(0o644));
                {
                    let terms = rec.terminations.lock().expect("lock");
                    assert_ne!(
                        terms[terminations_before + 1].0,
                        0,
                        "{}: (c) warning completes with a non-zero status",
                        variant.label
                    );
                    assert!(
                        !terms[terminations_before + 1].1.is_empty(),
                        "{}: (c) completion carries the status message",
                        variant.label
                    );
                }
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-12-2 (FR-53, FR-21): cancelling in the Plasma progress display ends the run `abgebrochen`.
#[test]
fn ac_m3_12_2_cancel_in_plasma_progress_cancels_the_run() {
    run_isolated_test(
        "ac_m3_12_2_cancel_in_plasma_progress_cancels_the_run",
        "KESTIC_M3_12_2_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (rig, fx) = start_rig(root, &variant, "M3J2");
            let client = &rig.daemon.client;
            rig.wrapper.hold("backup");
            let signals = KesticSignalCollector::start(
                &variant.bus_name("M3J2"),
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            let run_id = client.start_backup(&fx.backup_id_str).expect("start run");
            wait_until("progress shown in Plasma", || {
                !job_view.recorder.updates.lock().expect("lock").is_empty()
            });

            job_view.emit_cancel_requested();
            signals.wait_until(Duration::from_secs(15), |sigs| {
                sigs.iter().any(|s| {
                    if let CapturedKesticSignal::RunUpdated(json) = s
                        && let Ok(run) = serde_json::from_str::<Run>(json)
                    {
                        return run.id().as_str() == run_id && run.status() == RunStatus::Cancelled;
                    }
                    false
                })
            });
            let state = client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&state, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .map(Run::status),
                Some(RunStatus::Cancelled),
                "(a) the run ends `abgebrochen`"
            );
            assert_eq!(
                rig.wrapper.of('T', "backup").len(),
                1,
                "(a) restic was terminated"
            );
            drop(signals);
            rig.wrapper.release("backup");
            rig.daemon.stop();
        },
    );
}

/// While restic still finds files (no `seconds_remaining`), the run shows no percentage.
#[test]
fn progress_view_and_signal_show_no_percentage_while_restic_still_finds_files() {
    run_isolated_test(
        "progress_view_and_signal_show_no_percentage_while_restic_still_finds_files",
        "KESTIC_M3_12_SCANNING_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let (rig, fx) = start_rig(root, &variant, "M3JS");
            let client = &rig.daemon.client;
            let signals = KesticSignalCollector::start(
                &variant.bus_name("M3JS"),
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            rig.wrapper.hold_with_output(
                "backup",
                concat!(
                    r#"{"message_type":"status","percent_done":0.99,"total_files":4000,"#,
                    r#""files_done":3500,"total_bytes":5000000000,"bytes_done":4950000000}"#,
                    "\n",
                ),
            );

            let run_id = client.start_backup(&fx.backup_id_str).expect("start run");
            wait_until("progress update while scanning", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(_, msg)| msg.contains("looking through files"))
            });
            let (index, pct) = {
                let updates = rec.updates.lock().expect("lock");
                let index = updates
                    .iter()
                    .position(|(_, msg)| msg.contains("looking through files"))
                    .expect("scanning update");
                (index, updates[index].0)
            };
            let (processed, total, speed) = rec.sizes.lock().expect("lock")[index];
            assert_eq!(pct, 0, "(a) percent while scanning");
            assert_eq!(processed, 0, "(b) processedBytes while scanning");
            assert_eq!(total, 0, "(b) totalBytes while scanning");
            assert_eq!(speed, 0, "(c) speed while scanning");
            assert_eq!(
                rec.updates.lock().expect("lock")[index].1,
                "Docs: backing up · looking through files",
                "(d) progress view text"
            );

            signals.wait_until(Duration::from_secs(10), |sigs| {
                sigs.iter().any(
                    |s| matches!(s, CapturedKesticSignal::RunProgress(p) if p.run_id == run_id),
                )
            });
            let progress = signals
                .snapshot()
                .into_iter()
                .find_map(|s| match s {
                    CapturedKesticSignal::RunProgress(p) if p.run_id == run_id => Some(p),
                    _ => None,
                })
                .expect("RunProgress signal");
            assert_eq!(
                progress.phase,
                RunProgressPhase::Scanning,
                "(e) signal phase"
            );
            assert_eq!(progress.percent_done, 0.0, "(e) signal percent");
            assert_eq!(
                progress.bytes_done, 4_950_000_000,
                "(e) amount looked through"
            );
            assert_eq!(progress.files_done, 3500, "(e) files looked through");

            drop(signals);
            rig.wrapper.release("backup");
            rig.daemon.stop();
        },
    );
}

/// #569 AC (a), (b): `JobViewV3` and `RunProgress` share the remaining-rate speed when
/// `seconds_remaining > 0`, and both reset `speed_bps` to 0 when `seconds_remaining` becomes `None`.
#[test]
fn scan_finished_job_view_and_signal_share_remaining_rate_speed_and_clear_on_none() {
    run_isolated_test(
        "scan_finished_job_view_and_signal_share_remaining_rate_speed_and_clear_on_none",
        "KESTIC_569_SPEED_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let (rig, fx) = start_rig(root, &variant, "M3SP");
            let client = &rig.daemon.client;
            let signals = KesticSignalCollector::start(
                &variant.bus_name("M3SP"),
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            rig.wrapper.hold_with_output(
                "backup",
                concat!(
                    r#"{"message_type":"status","percent_done":0.54,"total_files":100000,"#,
                    r#""files_done":90000,"total_bytes":55100000000,"bytes_done":29900000000,"#,
                    r#""seconds_elapsed":180,"seconds_remaining":520}"#,
                    "\n",
                    r#"{"message_type":"status","percent_done":1.0,"total_files":100000,"#,
                    r#""files_done":100000,"total_bytes":55100000000,"bytes_done":55100000000,"#,
                    r#""seconds_elapsed":700}"#,
                    "\n",
                ),
            );

            let run_id = client.start_backup(&fx.backup_id_str).expect("start run");
            let expected_speed = (55_100_000_000_u64 - 29_900_000_000_u64) / 520;
            wait_until("JobViewV3 receives aligned speed and then 0", || {
                let sizes = rec.sizes.lock().expect("lock");
                sizes.iter().any(|(_, _, s)| *s == expected_speed)
                    && sizes.iter().any(|(p, t, s)| *p == *t && *t > 0 && *s == 0)
            });

            signals.wait_until(Duration::from_secs(10), |sigs| {
                let for_run: Vec<_> = sigs
                    .iter()
                    .filter_map(|s| match s {
                        CapturedKesticSignal::RunProgress(p) if p.run_id == run_id => Some(p),
                        _ => None,
                    })
                    .collect();
                for_run.iter().any(|p| p.speed_bps == expected_speed)
                    && for_run
                        .iter()
                        .any(|p| p.seconds_remaining == 0 && p.speed_bps == 0)
            });

            drop(signals);
            rig.wrapper.release("backup");
            rig.daemon.stop();
        },
    );
}

/// AC-M7-496-1 (c): a maintenance run announces its JobView without restore destination fields.
#[test]
fn ac_m7_496_1_c_maintenance_job_view_omits_destination_fields() {
    run_isolated_test(
        "ac_m7_496_1_c_maintenance_job_view_omits_destination_fields",
        "KESTIC_M7_496_1_MAINT_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let (rig, fx) = start_rig(root, &variant, "M7JM");
            let client = &rig.daemon.client;
            let requests_before = rec.request_count.load(Ordering::SeqCst);
            rec.updates.lock().expect("lock").clear();
            rec.update_dests.lock().expect("lock").clear();

            let run_id = client
                .run_destination_maintenance(fx.dest.id.as_str())
                .expect("start maintenance");
            wait_until("maintenance requestView", || {
                rec.request_count.load(Ordering::SeqCst) > requests_before
            });
            wait_for_state(client, Duration::from_secs(30), "maintenance ended", |s| {
                s.recent_runs.iter().any(|r| {
                    r.id().as_str() == run_id
                        && !matches!(r.status(), RunStatus::Pending | RunStatus::Running)
                })
            });
            assert_no_job_destination(rec, "maintenance");
            rig.daemon.stop();
        },
    );
}

struct JobViewBusMonitor {
    get_all_calls: Arc<Mutex<Vec<String>>>,
    prop_match_calls: Arc<Mutex<Vec<String>>>,
    owner_match_calls: Arc<Mutex<Vec<String>>>,
    overhead_after_update: Arc<Mutex<Vec<String>>>,
    terminates_seen: Arc<AtomicUsize>,
}

fn spawn_job_view_monitor() -> JobViewBusMonitor {
    let bus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("session bus address");
    let mon = JobViewBusMonitor {
        get_all_calls: Arc::new(Mutex::new(Vec::new())),
        prop_match_calls: Arc::new(Mutex::new(Vec::new())),
        owner_match_calls: Arc::new(Mutex::new(Vec::new())),
        overhead_after_update: Arc::new(Mutex::new(Vec::new())),
        terminates_seen: Arc::new(AtomicUsize::new(0)),
    };
    let monitor_ready = Arc::new(Mutex::new(false));
    {
        let get_all_calls = Arc::clone(&mon.get_all_calls);
        let prop_match_calls = Arc::clone(&mon.prop_match_calls);
        let owner_match_calls = Arc::clone(&mon.owner_match_calls);
        let overhead_after_update = Arc::clone(&mon.overhead_after_update);
        let terminates_seen = Arc::clone(&mon.terminates_seen);
        let monitor_ready = Arc::clone(&monitor_ready);
        thread::spawn(move || {
            block_on(async move {
                let conn = zbus::connection::Builder::address(bus_addr.as_str())
                    .build()
                    .await
                    .expect("monitor connect");
                let rules = ["type='method_call'"];
                conn.call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus.Monitoring"),
                    "BecomeMonitor",
                    &(rules.as_slice(), 0u32),
                )
                .await
                .expect("BecomeMonitor");
                *monitor_ready.lock().expect("lock") = true;
                let mut saw_first_update = false;
                let mut saw_run_terminate = false;
                let mut stream = zbus::MessageStream::from(&conn);
                while let Some(Ok(msg)) = stream.next().await {
                    let hdr = msg.header();
                    let member = hdr.member().map_or("", |m| m.as_str());
                    let iface = hdr.interface().map_or("", |i| i.as_str());
                    let path = hdr.path().map_or("", |p| p.as_str());
                    if iface == "org.kde.JobViewV3" && member == "update" {
                        saw_first_update = true;
                        continue;
                    }
                    if iface == "org.kde.JobViewV3" && member == "terminate" {
                        if saw_first_update {
                            saw_run_terminate = true;
                        }
                        terminates_seen.fetch_add(1, Ordering::SeqCst);
                        continue;
                    }
                    if member == "GetAll" && path.starts_with("/JobViewServer") {
                        get_all_calls.lock().expect("lock").push(path.to_string());
                    } else if let Ok(arg) = msg.body().deserialize::<String>() {
                        if member == "AddMatch"
                            && arg.contains("NameOwnerChanged")
                            && arg.contains(JOB_VIEW_DEST)
                        {
                            owner_match_calls.lock().expect("lock").push(arg.clone());
                        }
                        if member == "AddMatch"
                            && arg.contains("/JobViewServer")
                            && arg.contains("PropertiesChanged")
                        {
                            prop_match_calls.lock().expect("lock").push(arg.clone());
                        }
                        if saw_first_update
                            && !saw_run_terminate
                            && matches!(member, "AddMatch" | "RemoveMatch" | "GetNameOwner")
                            && !arg.contains("cancelRequested")
                            && (arg.contains("JobViewServer") || arg.contains("/JobViewServer"))
                        {
                            overhead_after_update
                                .lock()
                                .expect("lock")
                                .push(format!("{member}({arg})"));
                        }
                    }
                }
            });
        });
    }
    wait_until("D-Bus monitor ready", || {
        *monitor_ready.lock().expect("lock")
    });
    mon
}

/// Issue #533 (item 1): `JobViewHandle` caches its non-caching `org.kde.JobViewV3` proxy.
#[test]
fn job_view_update_reuses_proxy_without_property_queries() {
    run_isolated_test(
        "job_view_update_reuses_proxy_without_property_queries",
        "KESTIC_M3_12_PROXY_REUSE_INNER",
        |root| {
            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let mon = spawn_job_view_monitor();

            let handle = JobViewHandle::request(
                JOB_VIEW_DEST,
                "net.daester.Kestic",
                "ProxyReuse",
                CAPABILITY_KILLABLE,
            )
            .expect("requestView");
            let g1 = handle.start_cancel_watcher(|| {});
            g1.stop();
            let g2 = handle.start_cancel_watcher(|| {});
            g2.stop();
            handle.terminate(0, "").expect("terminate");
            wait_until("monitor observed first terminate", || {
                mon.terminates_seen.load(Ordering::SeqCst) >= 1
            });
            assert_eq!(
                mon.owner_match_calls.lock().expect("lock").len(),
                1,
                "(a) cached JobViewV3 proxy registers NameOwnerChanged AddMatch once across \
                 watcher subscriptions"
            );

            let variant = latest_variant();
            let (rig, fx) = start_rig(root, &variant, "M3JP");
            let client = &rig.daemon.client;
            let status_line = concat!(
                r#"{"message_type":"status","percent_done":0.5,"total_files":100,"files_done":50,"#,
                r#""total_bytes":4194304,"bytes_done":2097152,"seconds_elapsed":1,"seconds_remaining":1}"#,
                "\n",
            );
            rig.wrapper.hold_with_repeated_output("backup", status_line);

            client.start_backup(&fx.backup_id_str).expect("start run");
            wait_until("at least 5 progress updates", || {
                rec.updates.lock().expect("lock").len() >= 5
            });
            rig.wrapper.release("backup");
            wait_for_state(client, Duration::from_secs(30), "run finished", |s| {
                backup_summary(s, &fx.backup.id).active_run.is_none()
            });
            wait_until("monitor observed run terminate", || {
                mon.terminates_seen.load(Ordering::SeqCst) >= 2
            });

            let get_all = mon.get_all_calls.lock().expect("lock").clone();
            let prop_matches = mon.prop_match_calls.lock().expect("lock").clone();
            let extra = mon.overhead_after_update.lock().expect("lock").clone();
            assert!(
                get_all.is_empty(),
                "(b) JobViewHandle must not call Properties.GetAll on JobViewServer paths: {get_all:?}"
            );
            assert!(
                prop_matches.is_empty(),
                "(b) JobViewHandle must not subscribe to PropertiesChanged on JobViewServer paths: {prop_matches:?}"
            );
            assert!(
                extra.is_empty(),
                "(b) JobViewHandle::update must not send AddMatch/RemoveMatch/GetNameOwner per progress line: {extra:?}"
            );
            rig.daemon.stop();
        },
    );
}

const CANCEL_WATCH_DEST: &str = "org.kde.JobViewServer.CancelWatchTest";
const CANCEL_WATCH_TRIALS: usize = 10;

fn cancel_arrives(view: &JobViewHandle, fake: &FakeJobViewHandle, delay: Duration) -> bool {
    let calls = Arc::new(AtomicUsize::new(0));
    let guard = {
        let calls = Arc::clone(&calls);
        view.start_cancel_watcher(move || {
            calls.fetch_add(1, Ordering::SeqCst);
        })
    };
    // quiet window: stagger cancel arrival (0..=50 ms) across watcher lifetime
    thread::sleep(delay);
    fake.emit_cancel_requested();
    try_poll_every(Duration::from_secs(1), Duration::from_millis(5), || {
        (calls.load(Ordering::SeqCst) > 0).then_some(())
    });
    guard.stop();
    calls.load(Ordering::SeqCst) == 1
}

/// Cancel pressed (a) right after the watcher started and (b) at any moment while it runs
/// always reaches the callback.
#[test]
fn jobview_cancel_is_never_lost() {
    run_isolated_test(
        "jobview_cancel_is_never_lost",
        "KESTIC_JOBVIEW_CANCEL_WATCH_INNER",
        |_root| {
            let fake = FakeJobViewHandle::start(CANCEL_WATCH_DEST);
            let view = JobViewHandle::request(
                CANCEL_WATCH_DEST,
                "net.daester.Kestic",
                "Kestic",
                CAPABILITY_KILLABLE,
            )
            .expect("requestView");

            let lost_at_start = (0..CANCEL_WATCH_TRIALS)
                .filter(|_| !cancel_arrives(&view, &fake, Duration::ZERO))
                .count();
            assert_eq!(
                lost_at_start, 0,
                "(a) cancel pressed right after the watcher started was lost {lost_at_start} of \
                 {CANCEL_WATCH_TRIALS} times"
            );

            let lost_while_running = (0..CANCEL_WATCH_TRIALS)
                .filter(|i| {
                    let delay = Duration::from_millis(10 + (*i as u64 * 7) % 41);
                    !cancel_arrives(&view, &fake, delay)
                })
                .count();
            assert_eq!(
                lost_while_running, 0,
                "(b) cancel pressed while the watcher ran was lost {lost_while_running} of \
                 {CANCEL_WATCH_TRIALS} times"
            );
            view.terminate(0, "").expect("terminate");
        },
    );
}

/// AC-M9-155-2 (F14, FR-12, FR-53): a running backup whose restic emits JSON `error` lines on
/// stderr reports (a) `errors == 3` live, (b) `"3 errors"` in `JobViewV3.update`, and (c) burst
/// pacing on `> 16` errors.
#[test]
fn ac_m9_155_2_backup_live_error_count_in_progress_and_jobview() {
    run_isolated_test(
        "ac_m9_155_2_backup_live_error_count_in_progress_and_jobview",
        "KESTIC_AC_M9_155_2_BACKUP_INNER",
        |root| {
            let legacy: ActiveRunProgressDto = serde_json::from_value(serde_json::json!({
                "run_id": "r0", "backup_id": "b0", "backup_name": "Docs",
                "percent_done": 10.0, "bytes_done": 1, "total_bytes": 10,
                "speed_bps": 0, "seconds_remaining": 0
            }))
            .expect("legacy DTO deserializes");
            assert_eq!(legacy.errors, 0, "(a) omitted errors defaults to 0");

            let job_view = FakeJobViewHandle::start(JOB_VIEW_DEST);
            let _fakes = StdFakes::start();
            let rec = &job_view.recorder;
            let variant = latest_variant();
            let (rig, fx) = start_rig(root, &variant, "M9E1");
            let client = &rig.daemon.client;
            let bid = &fx.backup.id;
            let signals = KesticSignalCollector::start(
                &variant.bus_name("M9E1"),
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            let stdout_line = concat!(
                r#"{"message_type":"status","percent_done":0.25,"files_done":3,"#,
                r#""bytes_done":1048576,"total_bytes":4194304,"seconds_elapsed":1,"seconds_remaining":30}"#,
                "\n",
            );
            let stderr_lines = format!("plain stderr noise\n{}", json_stderr_errors(3, "archival"));
            rig.wrapper
                .hold_with_output_and_stderr("backup", stdout_line, &stderr_lines);
            let run_id = client.start_backup(&fx.backup_id_str).expect("start run");

            let state = wait_for_state(client, Duration::from_secs(20), "errors == 3", |s| {
                s.overall
                    .active_run_progress
                    .as_ref()
                    .is_some_and(|p| p.errors == 3 && p.phase == RunProgressPhase::ScanFinished)
            });
            assert_eq!(
                state.overall.active_run_progress.expect("progress").errors,
                3,
                "(a) live error count in GetState"
            );
            wait_for_run_progress_errors(&signals, &run_id, 3, None);

            wait_until("job view shows 3 errors", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, msg)| *pct == 25 && msg.contains("25%") && msg.contains("3 errors"))
            });
            rig.wrapper.release("backup");
            wait_for_state(client, Duration::from_secs(30), "run finished", |s| {
                backup_summary(s, bid).active_run.is_none()
            });

            rec.updates.lock().expect("lock").clear();
            rig.wrapper.hold_with_output("backup", stdout_line);
            client.start_backup(&fx.backup_id_str).expect("clean run");
            wait_until("clean job view 25%", || {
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
                "(b) clean run infoMessage must omit error suffix: {:?}",
                rec.updates.lock().expect("lock")
            );
            rig.wrapper.release("backup");
            wait_for_state(client, Duration::from_secs(30), "clean done", |s| {
                backup_summary(s, bid).active_run.is_none()
            });

            rec.updates.lock().expect("lock").clear();
            let burst_stderr = json_stderr_errors(20, "archival");
            rig.wrapper
                .hold_with_output_and_stderr("backup", "", &burst_stderr);
            let burst_id = client.start_backup(&fx.backup_id_str).expect("burst run");
            wait_for_run_progress_errors(&signals, &burst_id, 16, None);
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
                r#"{"message_type":"status","percent_done":0.5,"files_done":6,"#,
                r#""bytes_done":2097152,"total_bytes":4194304,"seconds_elapsed":2,"seconds_remaining":15}"#,
                "\n",
            );
            rig.wrapper.send_held_status("backup", next_status);
            wait_for_run_progress_errors(&signals, &burst_id, 20, Some(50.0));
            wait_until("job view shows 20 errors at 50%", || {
                rec.updates
                    .lock()
                    .expect("lock")
                    .iter()
                    .any(|(pct, msg)| *pct == 50 && msg.contains("20 errors"))
            });
            rig.wrapper.release("backup");
            wait_for_state(client, Duration::from_secs(30), "burst done", |s| {
                backup_summary(s, bid).active_run.is_none()
            });
            rig.daemon.stop();
        },
    );
}
