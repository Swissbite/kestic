// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Editing local and REST destination connections (`AC-M5-05-4`, `AC-M5-05-5`, `AC-M5-05-7`,
//! `AC-M5-09-1`, `AC-M5-09-3`, `AC-M6-45-4`).

use crate::common;

use common::daemon_rig::{TestDaemon, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fixtures::{
    add_folder_backup, add_local_destination, connect_rest_repo, seed_local_destination,
};
use common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
};
use common::restic_spy::ResticWrapper;
use common::state_wait::{UpdateNow, assert_dbus_error_name, wait_for_state};
use common::{isolated_secret_store, run_isolated_test};
use kestic_core::config::AppConfig;
use kestic_core::destination::repo_identity::RepositoryId;
use kestic_core::model::{
    ActiveRecoveryKit, BackupId, Destination, DestinationKind, KeyId, MaintenanceEntrySchedule,
    RunStatus, TimeOfDay,
};
use kestic_core::secrets::{SecretKind, SecretStore};
use kestic_daemon::dbus_api::{BackendSecrets, ConnectionTestResultDto};
use kestic_i18n::codes::{ConnectionTestCode, DestinationUpdateOutcome};
use kestic_i18n::messages::{UiText, connection_test_text};
use kestic_test_support::config::load_config;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::tools::{RestServerGuard, free_loopback_port};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn restic_ok(bin: &Path, repo: &str, password: &str, args: &[&str]) -> String {
    let out = Command::new(bin)
        .args(["-r", repo, "--no-cache"])
        .args(args)
        .env("RESTIC_PASSWORD", password)
        .env_remove("RESTIC_PASSWORD_COMMAND")
        .output()
        .expect("run restic");
    assert!(
        out.status.success(),
        "restic {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn newest_snapshot(bin: &Path, repo: &str, password: &str) -> (String, Option<String>) {
    let json = restic_ok(bin, repo, password, &["snapshots", "--json"]);
    let snaps: Vec<serde_json::Value> = serde_json::from_str(&json).expect("snapshots JSON");
    let newest = snaps
        .iter()
        .max_by_key(|s| s["time"].as_str().unwrap_or_default().to_string())
        .expect("a snapshot");
    (
        newest["id"].as_str().expect("id").to_string(),
        newest["parent"].as_str().map(ToOwned::to_owned),
    )
}

fn init_repo(bin: &Path, dir: &Path, password: &str) {
    restic_ok(bin, &dir.to_string_lossy(), password, &["init"]);
}

fn copy_dir(from: &Path, to: &Path) {
    let status = Command::new("cp")
        .arg("-r")
        .arg(from)
        .arg(to)
        .status()
        .expect("cp -r");
    assert!(
        status.success(),
        "cp -r {} {}",
        from.display(),
        to.display()
    );
}

fn local(dest: &Destination, path: &Path) -> Destination {
    let mut edited = dest.clone();
    edited.kind = DestinationKind::Local {
        path: path.to_path_buf(),
    };
    edited
}

fn none() -> BackendSecrets {
    BackendSecrets::default()
}

fn config_bytes(daemon: &TestDaemon) -> Option<Vec<u8>> {
    fs::read(&daemon.config_path).ok()
}

fn saved(daemon: &TestDaemon, id: &Destination) -> Destination {
    load_config(&daemon.config_path)
        .expect("config")
        .destination(&id.id)
        .cloned()
        .expect("destination in config")
}

fn assert_other_repository(
    daemon: &TestDaemon,
    edited: &Destination,
    before: &Option<Vec<u8>>,
    ac: &str,
) {
    let tested = daemon
        .client
        .test_destination_connection(edited, "connect", "", &none())
        .expect("TestDestinationConnection");
    assert_eq!(
        tested.error_kind,
        Some(ConnectionTestCode::OtherRepository),
        "{ac} the repository ID is compared: {tested:?}"
    );
    let result = daemon
        .client
        .update_destination_now(edited, "connect", "", &none(), true)
        .expect("UpdateDestination");
    assert_eq!(
        result.outcome,
        DestinationUpdateOutcome::OtherRepository,
        "{ac} another repository is not saved"
    );
    assert_eq!(&config_bytes(daemon), before, "{ac} config unchanged");
}

fn english(result: &ConnectionTestResultDto) -> String {
    match connection_test_text(result.ok, result.error_kind, &result.detail) {
        UiText::Message(m) => m.english(),
        UiText::Raw(raw) => raw,
    }
}

fn spawn(root: &Path, variant: &ResticVariant, base: &str) -> (TestDaemon, ResticWrapper, String) {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let wrapper = ResticWrapper::create(&root.join(&sub).join("wrapper"), &variant.bin);
    let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &wrapper.path));
    (daemon, wrapper, sub)
}

fn back_up(daemon: &TestDaemon, backup_id: &BackupId) {
    let run_id = daemon
        .client
        .start_backup(backup_id.as_str())
        .expect("StartBackup");
    wait_for_state(
        &daemon.client,
        Duration::from_secs(60),
        "backup ok",
        |state| {
            state
                .recent_runs
                .iter()
                .any(|r| r.id().as_str() == run_id && r.status() == RunStatus::Ok)
        },
    );
}

/// AC-M5-05-4 (FR-56, U18): local path change checks saved password, repository ID, and
/// writability before saving.
#[test]
fn ac_m5_05_4_local_path_change_checks_password_and_repository_id() {
    run_isolated_test(
        "ac_m5_05_4_local_path_change_checks_password_and_repository_id",
        "KESTIC_M5_09_054_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let (daemon, _wrapper, sub) = spawn(root, &variant, "M5E054");
                let dir = root.join(&sub);
                let client = &daemon.client;
                let (dest, password) =
                    add_local_destination(client, &variant.bin, &dir.join("repo"), "Disk", |_| {});

                copy_template_repo(&variant.bin, &dir.join("foreign"));
                let before = config_bytes(&daemon);
                let foreign = local(&dest, &dir.join("foreign"));
                let tested = client
                    .test_destination_connection(&foreign, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::WrongPassword));
                let err = client
                    .update_destination_now(&foreign, "connect", "", &none(), true)
                    .expect_err("(a) UpdateDestination with wrong password");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.WrongPassword");
                assert_eq!(config_bytes(&daemon), before, "(d) after wrong password");

                init_repo(&variant.bin, &dir.join("other"), &password);
                assert_other_repository(
                    &daemon,
                    &local(&dest, &dir.join("other")),
                    &before,
                    "(b), (d)",
                );

                let read_only = dir.join("read-only");
                copy_dir(&dir.join("repo"), &read_only);
                fs::set_permissions(&read_only, fs::Permissions::from_mode(0o555)).expect("chmod");
                let tested = client
                    .test_destination_connection(&local(&dest, &read_only), "connect", "", &none())
                    .expect("TestDestinationConnection");
                fs::set_permissions(&read_only, fs::Permissions::from_mode(0o755))
                    .expect("chmod back");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::NotWritable));

                copy_dir(&dir.join("repo"), &dir.join("moved"));
                let moved = local(&dest, &dir.join("moved"));
                let tested = client
                    .test_destination_connection(&moved, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(c) the test passes: {tested:?}");
                let result = client
                    .update_destination_now(&moved, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(c)");
                assert_eq!(saved(&daemon, &dest).kind, moved.kind, "(c) new path saved");
                daemon.stop();
            }
        },
    );
}

/// AC-M5-05-5 (FR-56, P42): copied repository keeps its ID and snapshot parent chain.
#[test]
fn ac_m5_05_5_copied_repository_keeps_its_id_and_parent() {
    run_isolated_test(
        "ac_m5_05_5_copied_repository_keeps_its_id_and_parent",
        "KESTIC_M5_09_055_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let (daemon, wrapper, sub) = spawn(root, &variant, "M5E055");
                let dir = root.join(&sub);
                let client = &daemon.client;
                let (dest, password) =
                    add_local_destination(client, &variant.bin, &dir.join("repo"), "Disk", |_| {});
                let backup = add_folder_backup(client, &dir.join("src"), &dest.id, "Docs", |_| {});
                back_up(&daemon, &backup.id);
                let (before_move, _) =
                    newest_snapshot(&variant.bin, &dir.join("repo").to_string_lossy(), &password);

                let copy = dir.join("copy");
                copy_dir(&dir.join("repo"), &copy);
                let moved = local(&dest, &copy);
                let calls_before_test = wrapper.entries().len();
                let tested = client
                    .test_destination_connection(&moved, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(a) the same repository: {tested:?}");
                assert!(
                    wrapper.entries()[calls_before_test..]
                        .iter()
                        .any(|e| e.kind == 'S'
                            && e.sub == "cat"
                            && e.detail.split_whitespace().any(|arg| arg == "config")),
                    "(a) repository ID comes from `restic cat config`"
                );
                let calls_before = wrapper.entries().len();
                let result = client
                    .update_destination_now(&moved, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(b)");
                assert_eq!(saved(&daemon, &dest).kind, moved.kind, "(b) saved");
                assert!(wrapper.entries().len() > calls_before);

                back_up(&daemon, &backup.id);
                let (_, parent) = newest_snapshot(&variant.bin, &copy.to_string_lossy(), &password);
                assert_eq!(parent, Some(before_move), "(c) parent is previous snapshot");
                daemon.stop();
            }
        },
    );
}

/// AC-M5-05-7 & AC-M6-45-4 (a): repository of its own `init` filled with `restic copy` is refused
/// as `OtherRepository` with short IDs in the message.
#[test]
fn ac_m5_05_7_other_repository_is_refused() {
    run_isolated_test(
        "ac_m5_05_7_other_repository_is_refused",
        "KESTIC_M5_09_057_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let (daemon, _wrapper, sub) = spawn(root, &variant, "M5E057");
                let dir = root.join(&sub);
                let client = &daemon.client;
                let repo = dir.join("repo");
                let (dest, password) =
                    add_local_destination(client, &variant.bin, &repo, "Disk", |_| {});
                let backup = add_folder_backup(client, &dir.join("src"), &dest.id, "Docs", |_| {});
                back_up(&daemon, &backup.id);

                let copied = dir.join("copied");
                init_repo(&variant.bin, &copied, &password);
                let out = Command::new(&variant.bin)
                    .args(["-r", &copied.to_string_lossy(), "--no-cache", "copy"])
                    .args(["--from-repo", &repo.to_string_lossy()])
                    .env("RESTIC_PASSWORD", &password)
                    .env("RESTIC_FROM_PASSWORD", &password)
                    .output()
                    .expect("restic copy");
                assert!(out.status.success(), "restic copy: {out:?}");

                let before = config_bytes(&daemon);
                let edited = local(&dest, &copied);
                let tested = client
                    .test_destination_connection(&edited, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::OtherRepository));

                let id_of = |repo: &Path| {
                    let out = Command::new(&variant.bin)
                        .args(["-r", &repo.to_string_lossy(), "--no-cache", "cat", "config"])
                        .env("RESTIC_PASSWORD", &password)
                        .output()
                        .expect("restic cat config");
                    RepositoryId::from_cat_config(&String::from_utf8_lossy(&out.stdout))
                        .expect("repository ID")
                };
                assert_eq!(
                    english(&tested),
                    format!(
                        "There is a different repository at this address (ID {}, expected {}).",
                        id_of(&copied).short(),
                        id_of(&repo).short()
                    )
                );
                let result = client
                    .update_destination_now(&edited, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::OtherRepository);
                assert_eq!(config_bytes(&daemon), before);
                daemon.stop();
            }
        },
    );
}

/// AC-M5-09-3 (FR-56, P42): stored ID decides when old address is gone; pre-M5 destinations
/// fall back to reading the old address when it answers, else treat any repo as `OtherRepository`.
#[test]
fn ac_m5_09_3_stored_id_decides_when_old_address_is_gone() {
    run_isolated_test(
        "ac_m5_09_3_stored_id_decides_when_old_address_is_gone",
        "KESTIC_M5_09_093_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let sub = variant.sub("M5E093");
                let dir = root.join(&sub);
                fs::create_dir_all(&dir).expect("mkdir");
                let (old_answers, answers_password) =
                    seed_local_destination(root, &variant.bin, "Answers", &dir.join("a"));
                let (old_gone, _) =
                    seed_local_destination(root, &variant.bin, "Gone", &dir.join("g"));
                let config = AppConfig {
                    destinations: vec![old_answers.clone(), old_gone.clone()],
                    ..Default::default()
                };
                let (config_path, _) = daemon_paths(root, &sub);
                fs::create_dir_all(config_path.parent().expect("config dir")).expect("mkdir");
                kestic_core::config::save_config(&config_path, &config).expect("seed config");

                let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
                let bus = variant.bus_name("M5E093");
                let daemon =
                    spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &wrapper.path));
                let client = &daemon.client;

                let before = config_bytes(&daemon);
                init_repo(&variant.bin, &dir.join("a-other"), &answers_password);
                assert_other_repository(
                    &daemon,
                    &local(&old_answers, &dir.join("a-other")),
                    &before,
                    "(c) old address answers with another ID",
                );
                copy_dir(&dir.join("a"), &dir.join("a2"));
                let result = client
                    .update_destination_now(
                        &local(&old_answers, &dir.join("a2")),
                        "connect",
                        "",
                        &none(),
                        true,
                    )
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);

                copy_dir(&dir.join("a2"), &dir.join("a3"));
                fs::remove_dir_all(dir.join("a2")).expect("remove old address");
                let edited = local(&old_answers, &dir.join("a3"));
                let tested = client
                    .test_destination_connection(&edited, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(a) compared with stored ID: {tested:?}");
                let result = client
                    .update_destination_now(&edited, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(b)");

                copy_dir(&dir.join("g"), &dir.join("g2"));
                fs::remove_dir_all(dir.join("g")).expect("remove old address");
                let started = Instant::now();
                let result = client
                    .update_destination_now(
                        &local(&old_gone, &dir.join("g2")),
                        "connect",
                        "",
                        &none(),
                        true,
                    )
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::OtherRepository);
                assert!(started.elapsed() < Duration::from_secs(25));
                daemon.stop();
            }
        },
    );
}

/// M5-S09: saving a changed connection keeps maintenance schedule and recovery kit key;
/// re-initializing in place drops the old kit key.
#[test]
fn m5_09_saving_a_connection_keeps_the_maintenance_schedule() {
    run_isolated_test(
        "m5_09_saving_a_connection_keeps_the_maintenance_schedule",
        "KESTIC_M5_09_MAINT_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, _wrapper, sub) = spawn(root, &variant, "M5EMNT");
            let dir = root.join(&sub);
            let client = &daemon.client;
            let (dest, _) =
                add_local_destination(client, &variant.bin, &dir.join("repo"), "Disk", |_| {});
            let mut schedule = saved(&daemon, &dest).maintenance;
            schedule.prune = MaintenanceEntrySchedule::Daily {
                time: TimeOfDay::new(14, 0).expect("valid time"),
            };
            schedule.check = MaintenanceEntrySchedule::Daily {
                time: TimeOfDay::new(15, 30).expect("valid time"),
            };
            client
                .update_destination_maintenance(dest.id.as_str(), &schedule)
                .expect("UpdateDestinationMaintenance");
            let kit_key_id = KeyId::parse("1a2b3c4d".repeat(8)).expect("key id");
            let config_path = daemon.config_path.clone();
            daemon.stop();
            let mut config = load_config(&config_path).expect("config");
            config
                .destinations
                .iter_mut()
                .find(|d| d.id == dest.id)
                .expect("destination")
                .set_active_recovery_kit(
                    ActiveRecoveryKit {
                        key_id: kit_key_id.clone(),
                        created: None,
                        owner: None,
                    },
                    None,
                );
            kestic_core::config::save_config(&config_path, &config).expect("save config");
            let (daemon, _wrapper, _) = spawn(root, &variant, "M5EMNT");
            let client = &daemon.client;

            let copy = dir.join("copy");
            copy_dir(&dir.join("repo"), &copy);
            let mut moved = local(&dest, &copy);
            moved.name = "Disk copy".to_string();
            let result = client
                .update_destination_now(&moved, "connect", "", &none(), true)
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            let after = saved(&daemon, &dest);
            assert_eq!(after.name, "Disk copy");
            assert_eq!(after.maintenance, schedule);
            assert_eq!(after.recovery_kit_key(), Some(kit_key_id.as_str()));

            fs::remove_dir_all(&copy).expect("remove repository");
            fs::create_dir_all(&copy).expect("mkdir");
            let result = client
                .update_destination_now(&moved, "init", "", &none(), true)
                .expect("UpdateDestination init in place");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            let renewed = saved(&daemon, &dest);
            assert_eq!(renewed.recovery_kit_key(), None);
            assert_eq!(renewed.maintenance, schedule);
            daemon.stop();
        },
    );
}

/// AC-M5-09-1 (FR-56, P42): `rest-server` serving the same repository on a new port is accepted
/// with the saved server password; a different repository on another port is refused.
#[test]
fn ac_m5_09_1_rest_server_on_new_port_is_the_same_repository() {
    run_isolated_test(
        "ac_m5_09_1_rest_server_on_new_port_is_the_same_repository",
        "KESTIC_M5_09_091_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let (daemon, _wrapper, sub) = spawn(root, &variant, "M5E091");
                let dir = root.join(&sub);
                let client = &daemon.client;
                let data = dir.join("rest-data");
                let mut server = RestServerGuard::start_with_auth(&data);
                let (user, server_password) = server
                    .auth()
                    .map(|(u, p)| (u.to_string(), p.to_string()))
                    .expect("auth");
                let dest = Destination::new(
                    "NAS",
                    DestinationKind::Rest {
                        url: server.url.clone(),
                        username: Some(user.clone()),
                    },
                )
                .expect("REST destination");
                let repo_password = connect_rest_repo(client, &variant.bin, &server, &dest);
                let before = config_bytes(&daemon);
                server.stop();
                let other_data = dir.join("rest-other");
                let mut other_server = RestServerGuard::start_on_port(
                    &other_data,
                    free_loopback_port(),
                    Some((&user, &server_password)),
                );
                init_repo(&variant.bin, &other_server.repo_dir(), &repo_password);
                let mut other_edited = dest.clone();
                other_edited.kind = DestinationKind::Rest {
                    url: other_server.url.clone(),
                    username: Some(user.clone()),
                };
                assert_other_repository(
                    &daemon,
                    &other_edited,
                    &before,
                    "AC-M5-09-1 other repository",
                );
                other_server.stop();
                let moved_server = RestServerGuard::start_on_port(
                    &data,
                    free_loopback_port(),
                    Some((&user, &server_password)),
                );
                let mut edited = dest.clone();
                edited.kind = DestinationKind::Rest {
                    url: moved_server.url,
                    username: Some(user),
                };
                let tested = client
                    .test_destination_connection(&edited, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(a) same repository: {tested:?}");
                let result = client
                    .update_destination_now(&edited, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(b)");
                assert_eq!(saved(&daemon, &dest).kind, edited.kind, "(b) new URL saved");
                daemon.stop();
            }
        },
    );
}

/// `UpdateDestination` with `verify_connection = false` still checks connection changes, while
/// a rename alone needs no check.
#[test]
fn m5_09_verify_connection_false_still_checks_changes() {
    run_isolated_test(
        "m5_09_verify_connection_false_still_checks_changes",
        "KESTIC_M5_09_VC_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, wrapper, sub) = spawn(root, &variant, "M5EVC");
            let dir = root.join(&sub);
            let client = &daemon.client;
            let (dest, password) =
                add_local_destination(client, &variant.bin, &dir.join("repo"), "Disk", |_| {});
            init_repo(&variant.bin, &dir.join("other"), &password);
            let before = config_bytes(&daemon);
            let calls_before = wrapper.entries().len();
            let result = client
                .update_destination_now(
                    &local(&dest, &dir.join("other")),
                    "connect",
                    "",
                    &none(),
                    false,
                )
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::OtherRepository);
            assert!(wrapper.entries().len() > calls_before, "restic ran");
            assert_eq!(config_bytes(&daemon), before, "nothing saved");

            let mut renamed = dest.clone();
            renamed.name = "Renamed".to_string();
            let calls_before = wrapper.entries().len();
            let result = client
                .update_destination_now(&renamed, "connect", "", &none(), false)
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            assert_eq!(
                wrapper.entries().len(),
                calls_before,
                "no restic for rename"
            );
            assert_eq!(saved(&daemon, &dest).name, "Renamed");
            daemon.stop();
        },
    );
}

/// `UpdateDestination` in mode `init` re-creates a missing repository in place; with a changed
/// connection it never runs restic and reports `OtherRepository`.
#[test]
fn m5_09_init_only_in_place() {
    run_isolated_test(
        "m5_09_init_only_in_place",
        "KESTIC_M5_09_INIT_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, wrapper, sub) = spawn(root, &variant, "M5EINIT");
            let dir = root.join(&sub);
            let client = &daemon.client;
            let (dest, _) =
                add_local_destination(client, &variant.bin, &dir.join("repo"), "Disk", |_| {});
            fs::create_dir_all(dir.join("elsewhere")).expect("mkdir");
            let calls_before = wrapper.entries().len();
            let tested = client
                .test_destination_connection(
                    &local(&dest, &dir.join("elsewhere")),
                    "init",
                    "",
                    &none(),
                )
                .expect("TestDestinationConnection");
            assert_eq!(tested.error_kind, Some(ConnectionTestCode::OtherRepository));
            let result = client
                .update_destination_now(
                    &local(&dest, &dir.join("elsewhere")),
                    "init",
                    "",
                    &none(),
                    true,
                )
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::OtherRepository);
            assert_eq!(wrapper.entries().len(), calls_before);
            assert!(!dir.join("elsewhere").join("config").exists());

            fs::remove_dir_all(dir.join("repo")).expect("remove repository");
            fs::create_dir_all(dir.join("repo")).expect("mkdir");
            let result = client
                .update_destination_now(&dest, "init", "", &none(), true)
                .expect("UpdateDestination init in place");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            assert!(dir.join("repo").join("config").is_file());
            copy_dir(&dir.join("repo"), &dir.join("copy"));
            let result = client
                .update_destination_now(
                    &local(&dest, &dir.join("copy")),
                    "connect",
                    "",
                    &none(),
                    true,
                )
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            assert!(
                isolated_secret_store()
                    .get_secret(&dest.id, &SecretKind::Repo)
                    .expect("read")
                    .is_some()
            );
            daemon.stop();
        },
    );
}

/// `AddDestination` whose `config.toml` cannot be written removes the secrets just written.
#[test]
fn m5_09_failed_config_write_after_add_removes_new_secrets() {
    run_isolated_test(
        "m5_09_failed_config_write_after_add_removes_new_secrets",
        "KESTIC_M5_09_ADD_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, _wrapper, sub) = spawn(root, &variant, "M5EADD");
            let dir = root.join(&sub);
            let repo = copy_template_repo(&variant.bin, &dir.join("repo"));
            let dest = Destination::new(
                "Disk",
                DestinationKind::Local {
                    path: dir.join("repo"),
                },
            )
            .expect("destination");
            let config_dir = daemon
                .config_path
                .parent()
                .expect("config dir")
                .to_path_buf();
            fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o555)).expect("chmod");
            let result = daemon
                .client
                .add_destination(&dest, "connect", &repo.password, &none());
            fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o755)).expect("chmod");
            let err = result.expect_err("the config write failed");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.Internal");
            assert_eq!(
                isolated_secret_store()
                    .get_secret(&dest.id, &SecretKind::Repo)
                    .expect("read"),
                None,
                "no repository password left behind"
            );
            daemon.stop();
        },
    );
}

/// A swapped repository at the saved address is refused and keeps the known ID.
#[test]
fn m5_09_swapped_repository_at_the_saved_address_is_refused() {
    run_isolated_test(
        "m5_09_swapped_repository_at_the_saved_address_is_refused",
        "KESTIC_M5_09_SWAP_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, _wrapper, sub) = spawn(root, &variant, "M5ESWAP");
            let dir = root.join(&sub);
            let client = &daemon.client;
            let (dest, password) =
                add_local_destination(client, &variant.bin, &dir.join("repo"), "Disk", |_| {});
            copy_dir(&dir.join("repo"), &dir.join("original"));
            fs::remove_dir_all(dir.join("repo")).expect("remove repository");
            init_repo(&variant.bin, &dir.join("repo"), &password);
            let before = config_bytes(&daemon);

            let tested = client
                .test_destination_connection(&dest, "connect", "", &none())
                .expect("TestDestinationConnection");
            assert_eq!(tested.error_kind, Some(ConnectionTestCode::OtherRepository));
            let result = client
                .update_destination_now(&dest, "connect", "", &none(), true)
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::OtherRepository);
            assert_eq!(config_bytes(&daemon), before, "nothing saved");

            let result = client
                .update_destination_now(
                    &local(&dest, &dir.join("original")),
                    "connect",
                    "",
                    &none(),
                    true,
                )
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            daemon.stop();
        },
    );
}

/// AC-M19-844-5 (c): in Edit Connection with *Create new repository* (`init` mode), the entered
/// repository password initializes and opens the new repository.
#[test]
fn ac_m19_844_5_edit_connection_init_password_opens_new_repo() {
    run_isolated_test(
        "ac_m19_844_5_edit_connection_init_password_opens_new_repo",
        "KESTIC_M19_844_5C_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, _wrapper, sub) = spawn(root, &variant, "M19S844Init");
            let dir = root.join(&sub);
            let client = &daemon.client;
            let repo = dir.join("repo-old");
            let (dest, _old_pw) =
                add_local_destination(client, &variant.bin, &repo, "Disk", |_| {});

            fs::remove_dir_all(&repo).expect("remove old repo");
            fs::create_dir_all(&repo).expect("recreate empty repo dir");
            let new_pw = kestic_test_support::password::strong_password();

            let result = client
                .update_destination_now(&dest, "init", &new_pw, &none(), true)
                .expect("UpdateDestination init");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);

            let out = restic_ok(
                &variant.bin,
                &repo.to_string_lossy(),
                &new_pw,
                &["snapshots", "--json"],
            );
            assert_eq!(out.trim(), "[]", "new repo opens with entered password");
            assert_eq!(
                isolated_secret_store()
                    .get_secret(&dest.id, &SecretKind::Repo)
                    .expect("read")
                    .expect("stored")
                    .as_bytes(),
                new_pw.as_bytes(),
                "entered password saved in SecretStore"
            );
            daemon.stop();
        },
    );
}
