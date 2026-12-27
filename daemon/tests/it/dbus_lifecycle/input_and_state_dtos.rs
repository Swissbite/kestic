// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! D-Bus client input separation (`AC-M7-503-2`, `AC-M7-503-4`), `UpdateSettings` persistence
//! (`AC-M6-43-5`), non-blocking log reads, and locale-independent DTO codes.

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fakes::{DesktopFakes, StdFakes, start_fake_sni_watcher};
use common::fixtures::seed_local_destination;
use common::isolation::{latest_variant, restic_variants_latest, run_isolated_test};
use common::state_wait::{assert_dbus_error_name, backup_summary, wait_for_state};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, load_optional_config, save_config};
use kestic_core::model::{
    ActiveRecoveryKit, Backup, BackupId, Destination, DestinationKind, DestinationSecretRefs,
    KeyId, KeyOwner, MaintenanceEntrySchedule, MaintenanceSchedule, NotificationSettings,
    PendingKeyRemoval, Run, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_OBJECT_PATH, KesticClient};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::wait::poll_within;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use time::macros::datetime;

fn forged_destination(name: &str, repo: &Path) -> Destination {
    let mut dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("dest");
    dest.read_only = true;
    dest.password_via_env = true;
    dest.secrets.repo_password_ref = "forged:repo".to_string();
    dest.secrets.rest_password_ref = Some("forged:rest".to_string());
    dest.maintenance = MaintenanceSchedule {
        prune: MaintenanceEntrySchedule::Daily {
            time: TimeOfDay::new(2, 15).expect("valid time"),
        },
        check: MaintenanceEntrySchedule::Daily {
            time: TimeOfDay::new(3, 30).expect("valid time"),
        },
    };
    dest.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse("a".repeat(64)).expect("key id"),
            created: Some("2026-12-01T00:00:00Z".to_string()),
            owner: Some(KeyOwner::new("mallory", "evil").expect("owner")),
        },
        Some(PendingKeyRemoval {
            key_id: KeyId::parse("b".repeat(64)).expect("key id"),
            owner: KeyOwner::new("mallory", "evil").expect("owner"),
            created: "2026-12-01T00:00:00Z".to_string(),
        }),
    );
    dest
}

/// AC-M7-503-2 (a), (b), (c): `AddDestination` and `UpdateDestination` deserialize client JSON
/// into `DestinationInput`, ignoring forged daemon-owned fields and preserving existing ones.
#[test]
fn ac_m7_503_2_dbus_destination_endpoints_ignore_forged_fields() {
    run_isolated_test(
        "ac_m7_503_2_dbus_destination_endpoints_ignore_forged_fields",
        "KESTIC_M7_503_DEST_INPUT_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M7S503A");
            let bus = variant.bus_name("M7S503A");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");

            let repo = work.join("repo");
            let template = copy_template_repo(&variant.bin, &repo);
            let daemon =
                spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;

            let forged_add = forged_destination("Vault", &repo);
            client
                .add_destination(
                    &forged_add,
                    "connect",
                    &template.password,
                    &BackendSecrets::default(),
                )
                .expect("AddDestination");

            let cfg = load_config(&daemon.config_path).expect("config after add");
            let saved = cfg.destination(&forged_add.id).expect("saved destination");
            assert!(
                !saved.read_only,
                "(b) AddDestination ignores forged read_only"
            );
            assert!(
                !saved.password_via_env,
                "(b) AddDestination ignores forged password_via_env"
            );
            assert!(
                saved.recovery_kit.is_none(),
                "(b) AddDestination ignores forged recovery_kit"
            );
            assert_eq!(
                saved.maintenance,
                MaintenanceSchedule::default(),
                "(b) AddDestination ignores forged maintenance"
            );
            assert_eq!(
                saved.secrets,
                DestinationSecretRefs::for_destination(&saved.id, &saved.kind),
                "(b) AddDestination derives canonical secret refs"
            );

            let legitimate_maint = MaintenanceSchedule {
                prune: MaintenanceEntrySchedule::Daily {
                    time: TimeOfDay::new(4, 0).expect("valid time"),
                },
                check: MaintenanceEntrySchedule::ManualOnly,
            };
            client
                .update_destination_maintenance(saved.id.as_str(), &legitimate_maint)
                .expect("set maintenance");

            let mut forged_update = forged_destination("Vault Renamed", &repo);
            forged_update.id = saved.id.clone();
            let rev = client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == saved.id)
                .expect("dest summary")
                .revision;
            client
                .update_destination(
                    &forged_update,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &rev,
                )
                .expect("UpdateDestination");

            let cfg_after_update = load_config(&daemon.config_path).expect("config after update");
            let updated = cfg_after_update
                .destination(&forged_add.id)
                .expect("updated dest");
            assert_eq!(updated.name, "Vault Renamed");
            assert!(
                !updated.read_only,
                "(b) UpdateDestination ignores forged read_only"
            );
            assert!(
                !updated.password_via_env,
                "(b) UpdateDestination ignores forged password_via_env"
            );
            assert!(
                updated.recovery_kit.is_none(),
                "(b) UpdateDestination ignores forged recovery_kit"
            );
            assert_eq!(
                updated.maintenance, legitimate_maint,
                "(b) UpdateDestination preserves daemon-owned maintenance"
            );
            assert_eq!(
                updated.secrets,
                DestinationSecretRefs::for_destination(&updated.id, &updated.kind),
                "(b) UpdateDestination derives canonical secret refs"
            );
            daemon.stop();
        },
    );
}

/// AC-M7-503-2 (a), (b), (c): `AddBackup` and `UpdateBackup` deserialize client JSON into
/// `BackupInput`, ignoring forged `adopted_from` and preserving daemon-owned `adopted_from`.
#[test]
fn ac_m7_503_2_dbus_backup_endpoints_ignore_forged_adopted_from() {
    run_isolated_test(
        "ac_m7_503_2_dbus_backup_endpoints_ignore_forged_adopted_from",
        "KESTIC_M7_503_BACKUP_INPUT_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M7S503C");
            let bus = variant.bus_name("M7S503C");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");

            let repo = work.join("repo");
            let template = copy_template_repo(&variant.bin, &repo);
            let daemon =
                spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;

            let dest =
                Destination::new("Vault", DestinationKind::Local { path: repo }).expect("dest");
            client
                .add_destination(
                    &dest,
                    "connect",
                    &template.password,
                    &BackendSecrets::default(),
                )
                .expect("AddDestination");

            let src = work.join("src");
            fs::create_dir_all(&src).expect("src");
            let mut forged_backup =
                Backup::new("Docs", Source::folder(src), dest.id).expect("backup");
            forged_backup.adopted_from = Some(BackupId::generate().expect("origin id"));
            client.add_backup(&forged_backup).expect("AddBackup");
            let cfg_after_backup =
                load_config(&daemon.config_path).expect("config after add_backup");
            let saved_backup = cfg_after_backup
                .backup(&forged_backup.id)
                .expect("saved backup");
            assert_eq!(
                saved_backup.adopted_from, None,
                "(b) AddBackup ignores forged adopted_from"
            );

            let config_path = daemon.config_path.clone();
            daemon.stop();
            let mut seeded_cfg = load_config(&config_path).expect("seed config");
            let real_origin = BackupId::generate().expect("real origin");
            seeded_cfg
                .backups
                .iter_mut()
                .find(|b| b.id == forged_backup.id)
                .expect("backup")
                .adopted_from = Some(real_origin.clone());
            save_config(&config_path, &seeded_cfg).expect("save seeded config");

            let daemon =
                spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;
            let backup_rev = client
                .get_state()
                .expect("state")
                .backups
                .into_iter()
                .find(|b| b.backup.id == forged_backup.id)
                .expect("backup summary")
                .revision;
            let mut edited_backup = forged_backup.clone();
            edited_backup.name = "Docs Updated".to_string();
            edited_backup.adopted_from = Some(BackupId::generate().expect("different forged id"));
            client
                .update_backup(&edited_backup, &backup_rev)
                .expect("UpdateBackup");

            let cfg_final = load_config(&daemon.config_path).expect("final config");
            let final_backup = cfg_final.backup(&forged_backup.id).expect("final backup");
            assert_eq!(final_backup.name, "Docs Updated");
            assert_eq!(
                final_backup.adopted_from,
                Some(real_origin),
                "(b) UpdateBackup preserves daemon-owned adopted_from"
            );
            daemon.stop();
        },
    );
}

/// AC-M7-503-4 (b): `AddDestination` and `UpdateDestination` enforce duplicate-location checks
/// through `AppConfig::add_destination_with` / `update_destination_with`.
#[test]
fn ac_m7_503_4_dbus_duplicate_destination_rejected_via_app_config() {
    run_isolated_test(
        "ac_m7_503_4_dbus_duplicate_destination_rejected_via_app_config",
        "KESTIC_M7_503_DUP_DEST_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M7S503B");
            let bus = variant.bus_name("M7S503B");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");

            let repo_a = work.join("repo-a");
            let repo_b = work.join("repo-b");
            let repo_a_link = work.join("repo-a-link");
            let tpl_a = copy_template_repo(&variant.bin, &repo_a);
            let tpl_b = copy_template_repo(&variant.bin, &repo_b);
            symlink(&repo_a, &repo_a_link).expect("symlink repo_a");

            let daemon =
                spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;

            let dest_a = Destination::new("Vault A", DestinationKind::Local { path: repo_a })
                .expect("dest_a");
            client
                .add_destination(
                    &dest_a,
                    "connect",
                    &tpl_a.password,
                    &BackendSecrets::default(),
                )
                .expect("add dest_a");

            let dup_via_link = Destination::new(
                "Vault A Alias",
                DestinationKind::Local {
                    path: repo_a_link.clone(),
                },
            )
            .expect("dup");
            let err = client
                .add_destination(
                    &dup_via_link,
                    "connect",
                    &tpl_a.password,
                    &BackendSecrets::default(),
                )
                .expect_err("symlink duplicate must fail");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.DuplicateLocation");

            let dest_b = Destination::new("Vault B", DestinationKind::Local { path: repo_b })
                .expect("dest_b");
            client
                .add_destination(
                    &dest_b,
                    "connect",
                    &tpl_b.password,
                    &BackendSecrets::default(),
                )
                .expect("add dest_b");

            let rev_b = client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == dest_b.id)
                .expect("dest_b summary")
                .revision;
            let mut collide_b = dest_b;
            collide_b.kind = DestinationKind::Local { path: repo_a_link };
            let err = client
                .update_destination(
                    &collide_b,
                    "connect",
                    &strong_password(),
                    &BackendSecrets::default(),
                    true,
                    &rev_b,
                )
                .expect_err("updating dest_b onto dest_a symlink must fail");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.DuplicateLocation");

            daemon.stop();
        },
    );
}

/// AC-M6-43-5: `UpdateSettings` saves the hint threshold in `config.toml` (a) and the daemon
/// reports it again after a restart (b).
#[test]
fn ac_m6_43_5_update_settings_persists_threshold() {
    run_isolated_test(
        "ac_m6_43_5_update_settings_persists_threshold",
        "KESTIC_M6_43_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let sub = variant.sub("M6S43T");
            let (cfg_path, _) = daemon_paths(root, &sub);
            let repo_dir = root.join(&sub).join("repo");
            let src_dir = root.join(&sub).join("src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            let (dest, _pw) = seed_local_destination(root, &variant.bin, "Seeded", &repo_dir);
            let mut manual =
                Backup::new("Manual", Source::folder(&src_dir), dest.id.clone()).expect("manual");
            manual.schedule = Schedule::ManualOnly;
            let mut cfg = AppConfig::default();
            cfg.destinations.push(dest);
            cfg.backups.push(manual);
            save_config(&cfg_path, &cfg).expect("save config");

            let bus = variant.bus_name("M6S43T");
            let now = datetime!(2026-12-01 13:00:00 UTC);
            let start = || {
                spawn_test_daemon(
                    root,
                    TestDaemonOpts::new(
                        &sub,
                        &bus,
                        &variant.bin,
                        Arc::new(FakeClock::new(now)) as _,
                    ),
                )
            };
            let daemon = start();
            let before = daemon.client.get_state().expect("GetState");
            assert_eq!(
                before.config.manual_only_hint_days, 7,
                "default threshold before the change"
            );
            daemon
                .client
                .update_settings(2, 3, &NotificationSettings::default())
                .expect("UpdateSettings");
            daemon.stop();
            let saved = load_optional_config(&cfg_path)
                .expect("load config")
                .expect("config file");
            assert_eq!(
                saved.manual_only_hint_days, 3,
                "(a) threshold saved in config.toml"
            );
            let daemon = start();
            let after = daemon.client.get_state().expect("GetState");
            assert_eq!(
                after.config.manual_only_hint_days, 3,
                "(b) threshold read again after a restart"
            );
            daemon.stop();
        },
    );
}

fn make_fifo(path: &Path) {
    let status = Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed for {}", path.display());
}

fn release_fifo(fifo: &Path) {
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .open(fifo)
        .expect("open fifo for writing");
    writer.write_all(b"").expect("write fifo");
}

fn writer_once_read(fifo: &Path) -> fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    const O_NONBLOCK: i32 = 0o4000;
    poll_within(
        Duration::from_secs(10),
        "a reader of the run log pipe",
        || {
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(O_NONBLOCK)
                .open(fifo)
                .ok()
        },
    )
}

fn seed_run_with_fifo_log(
    root: &Path,
    sub_name: &str,
    status: RunStatus,
) -> (BackupId, Run, PathBuf) {
    let sub = root.join(sub_name);
    let repo_dir = sub.join("repo");
    let src_dir = sub.join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let dest =
        Destination::new("FifoDest", DestinationKind::Local { path: repo_dir }).expect("dest");
    let mut bk = Backup::new("FifoBk", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    bk.schedule = Schedule::ManualOnly;
    let cfg_path = sub.join("cfg").join("kestic").join("config.toml");
    let mut cfg = AppConfig::default();
    cfg.destinations.push(dest);
    cfg.backups.push(bk.clone());
    save_config(&cfg_path, &cfg).expect("save config");

    let fifo = sub.join("run-log.fifo");
    make_fifo(&fifo);
    let seed_clock = FakeClock::new(datetime!(2026-12-01 09:00:00 UTC));
    let mut run = Run::new_backup(&seed_clock, &bk).expect("seed run");
    run.set_log_path(Some(fifo.clone()));
    match status {
        RunStatus::Ok => run.finish_ok(&seed_clock, Some(0)).expect("ok"),
        RunStatus::Warning => run
            .finish_warning(&seed_clock, Some(3), None)
            .expect("warning"),
        RunStatus::Error => run.finish_error(&seed_clock, Some(1), None).expect("error"),
        RunStatus::Cancelled => run.finish_cancelled(&seed_clock, None).expect("cancelled"),
        RunStatus::Interrupted => run
            .finish_interrupted(&seed_clock, None, None)
            .expect("interrupted"),
        RunStatus::Pending => run
            .defer_to_pending(&seed_clock, kestic_core::model::PendingReason::Queued, None)
            .expect("pending"),
        RunStatus::Running => {}
    }
    let state_dir = sub.join("state").join("kestic");
    fs::create_dir_all(&state_dir).expect("mkdir state");
    RunHistory::open(&state_dir)
        .expect("open history")
        .upsert_run(&run, &[])
        .expect("seed run");
    (bk.id, run, fifo)
}

fn get_state_answers_within(bus_name: &str, timeout: Duration) -> bool {
    let (tx, rx) = mpsc::channel();
    let bus = bus_name.to_string();
    thread::spawn(move || {
        let c = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("connect");
        let answered = c.get_state().is_ok();
        tx.send(answered).expect("send GetState result");
    });
    rx.recv_timeout(timeout).unwrap_or(false)
}

/// Building the state DTO (GetState, tray) must not read Warning-run log files under the
/// `DaemonCore` lock.
#[test]
fn m3_state_building_does_not_read_run_logs() {
    run_isolated_test(
        "m3_state_building_does_not_read_run_logs",
        "KESTIC_M3_REG_STATELOG_INNER",
        |root| {
            let _sni_conn = start_fake_sni_watcher();
            let variant = latest_variant();
            let (bid, _run, fifo) =
                seed_run_with_fifo_log(root, &variant.sub("M3RegStateLog"), RunStatus::Warning);
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3RegStateLog",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                },
            );
            let client = &rig.daemon.client;
            let bus_name = variant.bus_name("M3RegStateLog");

            let answered = get_state_answers_within(&bus_name, Duration::from_secs(5));
            if !answered {
                release_fifo(&fifo);
            }
            assert!(
                answered,
                "GetState must not block on a Warning run's log file"
            );
            let state = client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&state, &bid)
                    .last_run
                    .as_ref()
                    .map(Run::status),
                Some(RunStatus::Warning)
            );

            rig.daemon.stop();
        },
    );
}

/// `GetRunDetail` reads the run log without holding the `DaemonCore` lock.
#[test]
fn m3_run_detail_log_read_does_not_hold_lock() {
    run_isolated_test(
        "m3_run_detail_log_read_does_not_hold_lock",
        "KESTIC_M3_REG_DETAIL_INNER",
        |root| {
            let _sni_conn = start_fake_sni_watcher();
            let variant = latest_variant();
            let (_bid, run, fifo) =
                seed_run_with_fifo_log(root, &variant.sub("M3RegDetail"), RunStatus::Ok);
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3RegDetail",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                },
            );
            let bus_name = variant.bus_name("M3RegDetail");

            let run_id = run.id().as_str().to_string();
            let bus = bus_name.to_string();
            let detail_thread = thread::spawn(move || {
                let c = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("connect");
                c.get_run_detail(&run_id)
            });
            let writer = writer_once_read(&fifo);
            let answered = get_state_answers_within(&bus_name, Duration::from_secs(3));
            drop(writer);
            assert!(
                answered,
                "GetState must answer while GetRunDetail waits for a slow log read"
            );
            let detail = detail_thread
                .join()
                .expect("join detail")
                .expect("GetRunDetail");
            assert_eq!(detail.run.id(), run.id());
            assert_eq!(detail.run.status(), RunStatus::Ok);

            rig.daemon.stop();
        },
    );
}

#[test]
fn m3_s04_state_dtos_carry_stable_codes() {
    run_isolated_test(
        "m3_s04_state_dtos_carry_stable_codes",
        "KESTIC_M3_REG_CODES_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegCodes",
                datetime!(2026-12-01 10:59:55 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            let manual = |b: &mut Backup| b.schedule = Schedule::ManualOnly;
            let pw = rig.add_backup("PwBk", manual);
            let lock_dest = rig.add_destination("LockDest", |_| {});
            let no_such_dir = root.join(&rig.sub).join("no-such-dir");
            let missing = rig.add_backup_to(&lock_dest, "MissingSrcBk", |b| {
                b.schedule = Schedule::ManualOnly;
                b.source = Source::folder(&no_such_dir);
            });
            let pw_id = pw.backup.id;
            let missing_id = missing.id;

            rig.wrapper
                .fail("backup", 12, "Fatal: wrong password or no key found");
            client.start_backup(pw_id.as_str()).expect("start");
            let s_err = wait_for_state(client, Duration::from_secs(15), "pw error", |s| {
                backup_summary(s, &pw_id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Error)
            });
            let pw = backup_summary(&s_err, &pw_id);
            assert_eq!(
                pw.error_kind.map(kestic_i18n::codes::ErrorKind::as_str),
                Some("wrong_password")
            );
            assert_eq!(pw.error_exit_code, Some(12));
            assert!(
                pw.error_detail
                    .as_deref()
                    .is_some_and(|d| d.contains("wrong password or no key found")),
                "error_detail carries the raw restic text: {:?}",
                pw.error_detail
            );

            let s_avail = wait_for_state(client, Duration::from_secs(5), "source probe", |s| {
                !backup_summary(s, &missing_id).availability.source_available
            });
            assert_eq!(
                backup_summary(&s_avail, &missing_id)
                    .availability
                    .source_status
                    .map(kestic_i18n::codes::SourceStatus::as_str),
                Some("path_missing")
            );

            let res = client.start_all_backups().expect("StartAllBackups");
            let skipped_pw = res
                .skipped
                .iter()
                .find(|sk| sk.backup_id == pw_id.as_str())
                .expect("pw backup skipped");
            assert_eq!(skipped_pw.reason.as_str(), "permanent_error");
            assert_eq!(
                skipped_pw
                    .error_kind
                    .map(kestic_i18n::codes::ErrorKind::as_str),
                Some("wrong_password")
            );

            rig.wrapper
                .fail("backup", 11, "Fatal: wrong password or no key found");
            let lock_id = rig.add_backup_to(&lock_dest, "LockBk", |_| {}).id;
            clock.set(datetime!(2026-12-01 11:00:05 UTC));
            let s_backoff = wait_for_state(client, Duration::from_secs(15), "lock backoff", |s| {
                backup_summary(s, &lock_id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("backoff")
            });
            let lb = backup_summary(&s_backoff, &lock_id);
            assert_eq!(
                lb.pending_reason_codes
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>(),
                vec!["backoff"]
            );
            assert_eq!(
                lb.pending_retry_at_unix,
                Some(datetime!(2026-12-01 11:05:05 UTC).unix_timestamp())
            );

            rig.daemon.stop();
        },
    );
}
