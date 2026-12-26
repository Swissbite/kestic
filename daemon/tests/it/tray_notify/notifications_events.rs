// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop notifications per event (`AC-M1-11-4`, `AC-M3-08-1`, `-2`, `-4`, `-6`), tray status
//! without GUI, and "Back up all" skipped reporting.

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::{StdFakes, notifications_for, wait_for_notifications};
use common::fixtures::{LocalBackupFixture, connect_local_repo};
use common::isolation::{
    isolated_secret_store, latest_variant, restic_binaries_latest, restic_variants_latest,
    run_isolated_test,
};
use common::state_wait::{backup_summary, wait_for_state};
use common::{
    CapturedKesticSignal, DAEMON_READY_TIMEOUT, KesticSignalCollector, click_dbusmenu_item,
    connect_default_client, fetch_dbusmenu_items, read_sni_string_prop, read_sni_tooltip,
    sandbox_run_config, start_fake_notifications, stop_daemon, wait_for_file, wait_for_sni_service,
    wait_for_sni_service_at,
};
use kestic_core::model::{
    Backup, Destination, DestinationKind, NotificationSettings, ResticProvider, Run, RunStatus,
    Schedule, Source,
};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient,
};
use kestic_daemon::notifications::KESTIC_DESKTOP_ENTRY;
use kestic_daemon::service::run_daemon;
use kestic_i18n::messages::UiText;
use kestic_test_support::password::strong_password;
use kestic_test_support::wait::wait_for_value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// 2026-12-01 11:59:30 Europe/Zurich.
const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);

fn wait_run_finish(signals: &KesticSignalCollector, run_id: &str) -> Run {
    let sigs = signals.wait_until(Duration::from_secs(20), |sigs| {
        sigs.iter().any(|s| {
            if let CapturedKesticSignal::RunUpdated(json) = s
                && let Ok(run) = serde_json::from_str::<Run>(json)
            {
                return run.id().as_str() == run_id && run.status() != RunStatus::Running;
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
}

fn with_notif_daemon(
    root: &Path,
    body: impl FnOnce(&Path, &KesticClient, &KesticSignalCollector, &common::NotificationCapture),
) {
    let (_notif_conn, notif_capture) = start_fake_notifications();
    let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");

    let ready_file = root.join("daemon.ready");
    let run_cfg = sandbox_run_config(root);
    let handle = thread::spawn(move || run_daemon(&run_cfg));
    wait_for_file(&ready_file, DAEMON_READY_TIMEOUT);

    let client = connect_default_client().expect("connect client");
    client
        .set_restic_provider(&ResticProvider::Custom {
            path: restic_bin.clone(),
        })
        .expect("set provider");

    let signals =
        KesticSignalCollector::start(KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
    body(&restic_bin, &client, &signals, &notif_capture);
    stop_daemon(&client, handle);
}

/// AC-M1-11-4 (a): a `RunStatus::Ok` run emits zero desktop notifications.
#[test]
fn ac_m1_11_4_a_ok_run_emits_no_notification() {
    run_isolated_test(
        "ac_m1_11_4_a_ok_run_emits_no_notification",
        "KESTIC_M1_S11_NOTIFY_OK",
        |root| {
            with_notif_daemon(root, |restic_bin, client, signals, notif_capture| {
                let ok_repo = root.join("repo-ok");
                let ok_src = root.join("src-ok");
                fs::create_dir_all(&ok_repo).expect("mkdir ok repo");
                fs::create_dir_all(&ok_src).expect("mkdir ok src");
                fs::write(ok_src.join("clean.txt"), b"clean\n").expect("write clean");

                let ok_dest = Destination::new("OK Repo", DestinationKind::Local { path: ok_repo })
                    .expect("dest");
                connect_local_repo(client, restic_bin, &ok_dest);
                let ok_backup =
                    Backup::new("OK Backup", Source::folder(&ok_src), ok_dest.id).expect("backup");
                let ok_bid = client.add_backup(&ok_backup).expect("add ok backup");

                notif_capture.clear();
                signals.clear();
                let ok_rid = client.start_backup(&ok_bid).expect("start ok backup");
                let ok_run = wait_run_finish(signals, &ok_rid);
                assert_eq!(ok_run.status(), RunStatus::Ok);
                thread::sleep(Duration::from_millis(80));
                assert!(
                    notif_capture.snapshot().is_empty(),
                    "RunStatus::Ok must emit NO notification"
                );
            });
        },
    );
}

/// AC-M1-11-4 (b): a `RunStatus::Warning` run emits `BackupWarning` with desktop-entry and
/// normal urgency.
#[test]
fn ac_m1_11_4_b_warning_run_emits_backup_warning() {
    run_isolated_test(
        "ac_m1_11_4_b_warning_run_emits_backup_warning",
        "KESTIC_M1_S11_NOTIFY_WARN",
        |root| {
            with_notif_daemon(root, |restic_bin, client, signals, notif_capture| {
                let repo = root.join("repo-warn");
                let warn_src = root.join("src-warn");
                fs::create_dir_all(&repo).expect("mkdir warn repo");
                fs::create_dir_all(&warn_src).expect("mkdir warn src");
                fs::write(warn_src.join("readable.txt"), b"ok\n").expect("write readable");
                let secret_unreadable = warn_src.join("unreadable.txt");
                fs::write(&secret_unreadable, b"locked\n").expect("write unreadable");
                fs::set_permissions(&secret_unreadable, fs::Permissions::from_mode(0o000))
                    .expect("chmod 000");

                let dest = Destination::new("Warn Repo", DestinationKind::Local { path: repo })
                    .expect("dest");
                connect_local_repo(client, restic_bin, &dest);
                let warn_backup = Backup::new("Warn Backup", Source::folder(&warn_src), dest.id)
                    .expect("warn backup");
                let warn_bid = client.add_backup(&warn_backup).expect("add warn backup");

                notif_capture.clear();
                signals.clear();
                let warn_rid = client.start_backup(&warn_bid).expect("start warn backup");
                let warn_run = wait_run_finish(signals, &warn_rid);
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
            });
        },
    );
}

/// AC-M1-11-4 (c): a `RunStatus::Error` run emits `BackupFailed` with desktop-entry and normal
/// urgency.
#[test]
fn ac_m1_11_4_c_error_run_emits_backup_failed() {
    run_isolated_test(
        "ac_m1_11_4_c_error_run_emits_backup_failed",
        "KESTIC_M1_S11_NOTIFY_ERR",
        |root| {
            with_notif_daemon(root, |restic_bin, client, signals, notif_capture| {
                let err_repo = root.join("repo-err");
                let err_src = root.join("src-err");
                fs::create_dir_all(&err_repo).expect("mkdir err repo");
                fs::create_dir_all(&err_src).expect("mkdir err src");
                fs::write(err_src.join("clean.txt"), b"clean\n").expect("write clean");

                let err_dest = Destination::new(
                    "Broken Repo",
                    DestinationKind::Local {
                        path: err_repo.clone(),
                    },
                )
                .expect("err dest");
                connect_local_repo(client, restic_bin, &err_dest);
                // Delete repo `config` file after connecting so directory exists (preflight
                // passes) while `restic backup` fails with exit 10 (`RepositoryMissing`).
                fs::remove_file(err_repo.join("config")).expect("remove repo config");

                let err_backup = Backup::new("Error Backup", Source::folder(&err_src), err_dest.id)
                    .expect("err backup");
                let err_bid = client.add_backup(&err_backup).expect("add err backup");

                notif_capture.clear();
                signals.clear();
                let err_rid = client.start_backup(&err_bid).expect("start err backup");
                let err_run = wait_run_finish(signals, &err_rid);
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
            });
        },
    );
}

fn add_manual(rig: &DaemonRig, name: &str) -> LocalBackupFixture {
    rig.add_backup(name, |b| {
        b.schedule = Schedule::ManualOnly;
        b.run_conditions.require_ac_power = false;
        b.run_conditions.require_network = false;
    })
}

fn run_to(rig: &DaemonRig, fx: &LocalBackupFixture, status: RunStatus) {
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("manual start");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &fx.backup.id);
            b.active_run.is_none() && b.last_run.as_ref().is_some_and(|r| r.status() == status)
        },
    );
}

/// Quiet window before asserting an exact count: ten scheduler ticks (~1 s) plus the
/// notifications they dispatched.
fn short_settle(rig: &DaemonRig) {
    rig.clock.wait_ticks(10);
}

fn make_unreadable_file(src_dir: &Path) -> std::path::PathBuf {
    let bad = src_dir.join("unreadable.secret");
    fs::write(&bad, b"cannot read me").expect("write bad file");
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    bad
}

fn wait_tooltip(
    conn: &zbus::Connection,
    service: &str,
    label: &str,
    pred: impl Fn(&str) -> bool,
) -> String {
    wait_for_value(
        Duration::from_secs(10),
        &format!("tray tooltip ({label})"),
        || read_sni_tooltip(conn, service).1,
        |description| pred(description),
    )
}

/// AC-M3-08-1 (FR-12): under default settings (a) `Fehler`, `Warnung` and "überfällig" each
/// produce exactly one notification, (b) `ok` produces none but a tray state and a history entry.
#[test]
fn ac_m3_08_1_default_settings_notify_error_warning_overdue_once_and_ok_never() {
    run_isolated_test(
        "ac_m3_08_1_default_settings_notify_error_warning_overdue_once_and_ok_never",
        "KESTIC_M3_08_1_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 70.0);
            let (notif, sni) = (&fakes.notif, &fakes.sni_conn);
            for variant in restic_variants_latest() {
                notif.clear();
                let rig = DaemonRig::start(root, &variant, "M3M1", BEFORE_SLOT, |opts| {
                    opts.enable_scheduler = true;
                });
                let client = &rig.daemon.client;
                let sni_service =
                    wait_for_sni_service_at(sni, variant.index, Duration::from_secs(5));

                // (b) ok: no notification, but tray state and history entry.
                let ok_fx = add_manual(&rig, "OkBk");
                run_to(&rig, &ok_fx, RunStatus::Ok);
                short_settle(&rig);
                assert_eq!(
                    notif.snapshot().len(),
                    0,
                    "{}: (b) an ok run raises no notification: {:?}",
                    variant.label,
                    notif.snapshot()
                );
                wait_tooltip(client.connection(), &sni_service, "all backed up", |d| {
                    d == "All data backed up"
                });
                let state = client.get_state().expect("GetState");
                assert!(
                    state.recent_runs.iter().any(|r| {
                        r.backup_id() == Some(&ok_fx.backup.id) && r.status() == RunStatus::Ok
                    }),
                    "{}: (b) the ok run is in the history",
                    variant.label
                );

                // (a) Warning (Exit 3, unreadable file) -> exactly one notification.
                let warn_fx = add_manual(&rig, "WarnBk");
                let bad = make_unreadable_file(&warn_fx.src_dir);
                run_to(&rig, &warn_fx, RunStatus::Warning);
                wait_for_notifications(notif, "BackupWarning", 1, Duration::from_secs(5));
                short_settle(&rig);
                assert_eq!(
                    notifications_for(notif, "BackupWarning").len(),
                    1,
                    "{}: (a) exactly one warning notification",
                    variant.label
                );
                let _ = fs::set_permissions(&bad, fs::Permissions::from_mode(0o644));

                // (a) Error (Exit 12, wrong password) -> exactly one notification.
                let err_fx = add_manual(&rig, "ErrBk");
                isolated_secret_store()
                    .set_secret(
                        &err_fx.dest.id,
                        &SecretKind::Repo,
                        &SecretValue::from_str_secret(strong_password()),
                    )
                    .expect("wrong password");
                run_to(&rig, &err_fx, RunStatus::Error);
                wait_for_notifications(notif, "BackupFailed", 1, Duration::from_secs(5));
                short_settle(&rig);
                assert_eq!(
                    notifications_for(notif, "BackupFailed").len(),
                    1,
                    "{}: (a) exactly one error notification",
                    variant.label
                );

                // (a) overdue: scheduled backup on battery misses two slots -> exactly one notification.
                let late_id = rig.add_backup("LateBk", |_| {}).backup.id;
                rig.clock.set(datetime!(2026-12-01 11:00:05 UTC));
                wait_for_state(client, Duration::from_secs(10), "late pending", |s| {
                    backup_summary(s, &late_id)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("on_battery")
                });
                rig.clock.set(datetime!(2026-12-02 11:00:05 UTC));
                wait_for_notifications(notif, "BackupOverdue", 1, Duration::from_secs(10));
                rig.clock.wait_ticks(2);
                assert_eq!(
                    notifications_for(notif, "BackupOverdue").len(),
                    1,
                    "{}: (a) exactly one overdue notification",
                    variant.label
                );
                assert_eq!(
                    notif.snapshot().len(),
                    3,
                    "{}: (a)/(b) only warning, error and overdue notified: {:?}",
                    variant.label,
                    notif.snapshot()
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-08-2: with the event kind "Warnung" switched off, a run ending with Exit 3
/// (a) raises no notification and (b) still shows `Warnung` in history and tray.
#[test]
fn ac_m3_08_2_disabled_warning_notification_still_shows_warning_in_history_and_tray() {
    run_isolated_test(
        "ac_m3_08_2_disabled_warning_notification_still_shows_warning_in_history_and_tray",
        "KESTIC_M3_08_2_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 70.0);
            let (notif, sni) = (&fakes.notif, &fakes.sni_conn);
            for variant in restic_variants_latest() {
                notif.clear();
                let rig = DaemonRig::start(root, &variant, "M3M2", BEFORE_SLOT, |opts| {
                    opts.enable_scheduler = true;
                });
                let client = &rig.daemon.client;
                let sni_service =
                    wait_for_sni_service_at(sni, variant.index, Duration::from_secs(5));
                client
                    .update_settings(
                        2,
                        7,
                        &NotificationSettings {
                            on_warning: false,
                            ..Default::default()
                        },
                    )
                    .expect("UpdateSettings");
                let fx = add_manual(&rig, "WarnBk");
                let bad = make_unreadable_file(&fx.src_dir);
                run_to(&rig, &fx, RunStatus::Warning);
                rig.clock.wait_ticks(2);
                let _ = fs::set_permissions(&bad, fs::Permissions::from_mode(0o644));

                let last = backup_summary(&client.get_state().expect("GetState"), &fx.backup.id)
                    .last_run
                    .clone()
                    .expect("last run");
                assert_eq!(
                    last.exit_code(),
                    Some(3),
                    "{}: run ended with Exit 3",
                    variant.label
                );
                assert_eq!(
                    notif.snapshot().len(),
                    0,
                    "{}: (a) warning notification is suppressed: {:?}",
                    variant.label,
                    notif.snapshot()
                );
                let state = client.get_state().expect("GetState");
                assert!(
                    state
                        .recent_runs
                        .iter()
                        .any(|r| r.id() == last.id() && r.status() == RunStatus::Warning),
                    "{}: (b) warning run in the history",
                    variant.label
                );
                wait_tooltip(client.connection(), &sni_service, "warning in tray", |d| {
                    d.contains("needs attention")
                });
                assert_eq!(
                    read_sni_string_prop(client.connection(), &sni_service, "Status"),
                    "Active",
                    "{}: (b) tray is not passive while a warning is shown",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-08-4 (NFR-11, NFR-04): with no GUI running, a scheduled run (a) shows status and progress
/// in the tray and (b) is in the history afterwards.
#[test]
fn ac_m3_08_4_scheduled_run_without_gui_shows_tray_progress_and_lands_in_history() {
    run_isolated_test(
        "ac_m3_08_4_scheduled_run_without_gui_shows_tray_progress_and_lands_in_history",
        "KESTIC_M3_08_4_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 70.0);
            let (_notif, sni) = (&fakes.notif, &fakes.sni_conn);
            for variant in restic_variants_latest() {
                let rig = DaemonRig::start(root, &variant, "M3M4", BEFORE_SLOT, |opts| {
                    opts.enable_scheduler = true;
                });
                let client = &rig.daemon.client;
                let sni_service =
                    wait_for_sni_service_at(sni, variant.index, Duration::from_secs(5));
                let fx = rig.add_backup("Docs", |_| {});
                rig.wrapper.hold("backup");

                rig.clock.set(datetime!(2026-12-01 11:00:05 UTC));
                let running = wait_for_state(client, Duration::from_secs(15), "running", |s| {
                    backup_summary(s, &fx.backup.id).active_run.is_some()
                });
                let run_id = backup_summary(&running, &fx.backup.id)
                    .active_run
                    .as_ref()
                    .map(|r| r.id().clone())
                    .expect("active run");
                let tooltip = wait_tooltip(client.connection(), &sni_service, "progress", |d| {
                    d.contains("backing up") && d.contains("25%")
                });
                assert!(
                    tooltip.contains("Docs"),
                    "{}: (a) tray names the running backup: {tooltip:?}",
                    variant.label
                );
                assert_eq!(
                    read_sni_string_prop(client.connection(), &sni_service, "Status"),
                    "Active",
                    "{}: (a) SNI status while running",
                    variant.label
                );
                let menu = fetch_dbusmenu_items(client.connection(), &sni_service);
                assert!(
                    menu.iter()
                        .any(|e| e.label.contains("backing up") && e.label.contains("25%")),
                    "{}: (a) tray menu shows the progress line: {menu:?}",
                    variant.label
                );

                rig.wrapper.release("backup");
                wait_for_state(client, Duration::from_secs(30), "run Ok", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.id() == &run_id && r.status() == RunStatus::Ok)
                });
                let detail = client
                    .get_run_detail(run_id.as_str())
                    .expect("GetRunDetail");
                assert_eq!(detail.run.status(), RunStatus::Ok, "{}: (b)", variant.label);
                let persisted = RunHistory::open(&rig.daemon.state_dir)
                    .expect("open history")
                    .get_run(&run_id)
                    .expect("query run")
                    .expect("run persisted");
                assert_eq!(
                    persisted.status(),
                    RunStatus::Ok,
                    "{}: (b) persisted",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-08-6 (FR-13b): "Back up all" with one valid backup, one with a missing source and one
/// with a permanent error (Exit 12) -> (a) only the valid one starts, (b) a message (also in the
/// history) names the two skipped ones with the reason.
#[test]
fn ac_m3_08_6_back_up_all_starts_only_valid_backup_and_reports_skipped_with_reason() {
    run_isolated_test(
        "ac_m3_08_6_back_up_all_starts_only_valid_backup_and_reports_skipped_with_reason",
        "KESTIC_M3_08_6_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(false, 70.0);
            let (notif, sni) = (&fakes.notif, &fakes.sni_conn);
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "M3M6", BEFORE_SLOT, |opts| {
                opts.enable_scheduler = true;
            });
            let client = &rig.daemon.client;
            let sni_service = wait_for_sni_service(sni, Duration::from_secs(5));

            let ok_fx = add_manual(&rig, "GoodBk");
            let missing_fx = add_manual(&rig, "MissingSrc");
            let err_fx = add_manual(&rig, "ErrBk");
            fs::remove_dir_all(&missing_fx.src_dir).expect("remove source");
            isolated_secret_store()
                .set_secret(
                    &err_fx.dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("wrong password");
            run_to(&rig, &err_fx, RunStatus::Error);
            notif.clear();

            let res = client.start_all_backups().expect("StartAllBackups");
            assert_eq!(
                res.started_run_ids.len(),
                1,
                "(a) only GoodBk starts: {res:?}"
            );
            wait_for_state(client, Duration::from_secs(30), "GoodBk done", |s| {
                backup_summary(s, &ok_fx.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            });
            let skipped_ids: Vec<&str> = res.skipped.iter().map(|s| s.backup_id.as_str()).collect();
            assert_eq!(res.skipped.len(), 2, "(b) two skipped: {res:?}");
            assert!(
                skipped_ids.contains(&missing_fx.backup_id_str.as_str()),
                "(b) missing-source backup is skipped: {res:?}"
            );
            assert!(
                skipped_ids.contains(&err_fx.backup_id_str.as_str()),
                "(b) erroneous backup is skipped: {res:?}"
            );
            let reason_of = |id: &str| {
                res.skipped
                    .iter()
                    .find(|s| s.backup_id == id)
                    .map(|s| {
                        let text = match s.reason.text(s.error_kind, s.error_detail.as_deref()) {
                            UiText::Message(m) => m.english(),
                            UiText::Raw(raw) => raw,
                        };
                        (s.reason.as_str(), text)
                    })
                    .expect("skipped entry")
            };
            assert_eq!(
                reason_of(&missing_fx.backup_id_str).0,
                "source_unavailable",
                "(b) reason of the missing source"
            );
            assert_eq!(
                reason_of(&err_fx.backup_id_str).0,
                "permanent_error",
                "(b) reason of the permanent error"
            );
            rig.clock.wait_ticks(3);
            let history = client.get_state().expect("GetState").recent_runs;
            assert!(
                history
                    .iter()
                    .any(|r| r.backup_id() == Some(&missing_fx.backup.id)
                        && r.summary_message().is_some_and(|m| m.contains("Skipped"))),
                "(b) history lists the skipped backup with the missing source: {history:?}"
            );
            assert!(
                history.iter().any(|r| r
                    .summary_message()
                    .is_some_and(|m| m.contains("ErrBk") && m.contains("Skipped"))),
                "(b) history lists the skipped backup with the permanent error: {history:?}"
            );

            let items = fetch_dbusmenu_items(client.connection(), &sni_service);
            let start_all = items
                .iter()
                .find(|m| {
                    m.label.to_lowercase().contains("back up all") || m.label == "All Backups"
                })
                .unwrap_or_else(|| panic!("tray has a 'Back up all' entry: {items:?}"));
            click_dbusmenu_item(client.connection(), &sni_service, start_all.id);
            wait_for_value(
                Duration::from_secs(5),
                "(b) a notification of the skipped backups after tray 'Back up all'",
                || notif.snapshot(),
                |all| {
                    all.iter()
                        .any(|n| n.body.contains("MissingSrc") && n.body.contains("ErrBk"))
                },
            );
            let body = notif
                .snapshot()
                .into_iter()
                .find(|n| n.body.contains("MissingSrc"))
                .map(|n| n.body)
                .expect("skipped notification");
            assert!(
                body.contains(&reason_of(&missing_fx.backup_id_str).1),
                "(b) notification names the missing-source reason: {body:?}"
            );
            assert!(
                body.contains(&reason_of(&err_fx.backup_id_str).1),
                "(b) notification names the error reason: {body:?}"
            );
            rig.daemon.stop();
        },
    );
}
