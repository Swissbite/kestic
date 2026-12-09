// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S38 over D-Bus: `AddDestination` and `UpdateDestination` in mode `"init"` refuse an entered
//! password with whitespace at its edges or a control character before any restic call or change
//! of the password store (`AC-M6-38-3`), while `ConnectDestination`, `AddDestination` (`"connect"`),
//! and `UpdateDestinationPassword` accept existing passwords (`AC-M6-38-3`, `AC-M6-06-11`), and a
//! password saved earlier with an edge space still loads and runs (`AC-M6-38-4`).

use crate::common;

use common::isolated_secret_store;
use common::m3::{
    M3Rig, assert_dbus_error_name, backup_summary, dest_summary, latest_variant, wait_for_state,
};
use common::revision::destination_revision;
use kestic_core::excludes::Source;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{Backup, Destination, DestinationKind, RunStatus};
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_daemon::dbus_api::{BackendSecrets, RestoreOverwrite, RestoreRequest, RestoreTarget};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::macros::datetime;

const INVALID_PASSWORD: &str = "net.daester.Kestic.Error.InvalidPassword";
const WRONG_PASSWORD: &str = "net.daester.Kestic.Error.WrongPassword";

/// Passwords every method refuses: an edge space at either end, a line break, a tab, an escape
/// character. (A D-Bus string cannot carry NUL; the table in `core` checks it.)
fn refused_passwords(valid: &str) -> Vec<String> {
    vec![
        format!(" {valid}"),
        format!("{valid} "),
        format!("{valid}\n"),
        format!("a\t{valid}"),
        format!("{valid}\u{1b}"),
    ]
}

fn rig(root: &Path, base: &str) -> M3Rig {
    M3Rig::start(
        root,
        &latest_variant(),
        base,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| {
            o.enable_monitors = false;
            o.enable_scheduler = false;
        },
    )
}

fn stored_password(dest: &Destination) -> Option<Vec<u8>> {
    isolated_secret_store()
        .get_secret(dest.id.as_str(), "repo")
        .expect("read password store")
        .map(|v| v.as_bytes().to_vec())
}

/// AC-M6-38-3: `AddDestination` and `UpdateDestination` in mode `"init"` with a refused new
/// password (a) fail with `Error.InvalidPassword`, (b) start no restic, and (c) change nothing in
/// the password store or `config.toml`; existing-password calls (`ConnectDestination`,
/// `AddDestination` `"connect"`, `UpdateDestination` `"connect"`, `UpdateDestinationPassword`)
/// do not reject edge-whitespace or control-char passwords with `Error.InvalidPassword`.
#[test]
fn ac_m6_38_3_dbus_refuses_password() {
    common::run_isolated_test(
        "ac_m6_38_3_dbus_refuses_password",
        "KESTIC_M6_38_3_INNER",
        |root| {
            let rig = rig(root, "S38P3");
            let client = &rig.daemon.client;
            let none = BackendSecrets::default();
            let saved = rig.add_destination("Vault", |_| {});
            let saved_password = stored_password(&saved);
            assert!(saved_password.is_some(), "precondition: a saved password");

            let repo_dir = root.join(&rig.sub).join("repo-new");
            let repo = copy_template_repo(&rig.variant.bin, &repo_dir);
            let new_dest = Destination::new("New", DestinationKind::Local { path: repo_dir })
                .expect("destination");
            let config_before = fs::read(&rig.daemon.config_path).expect("config");
            let starts = rig.wrapper.started_repo_count();

            for password in refused_passwords(&repo.password) {
                let err = client
                    .add_destination(&new_dest, "init", &password, &none)
                    .expect_err("AddDestination init refused");
                assert_dbus_error_name(&err, INVALID_PASSWORD);
                let revision = destination_revision(client, &saved);
                let err = client
                    .update_destination(&saved, "init", &password, &none, true, &revision)
                    .expect_err("UpdateDestination init refused");
                assert_dbus_error_name(&err, INVALID_PASSWORD);
            }

            assert_eq!(
                rig.wrapper.started_repo_count(),
                starts,
                "AC-M6-38-3 (b): no restic started for refused init calls"
            );
            assert!(
                stored_password(&saved) == saved_password,
                "AC-M6-38-3 (c): the saved password is unchanged"
            );
            assert!(
                stored_password(&new_dest).is_none(),
                "AC-M6-38-3 (c): nothing stored for the refused destination"
            );
            assert_eq!(
                fs::read(&rig.daemon.config_path).expect("config"),
                config_before,
                "AC-M6-38-3 (c): config.toml unchanged"
            );
            assert_eq!(
                load_config(&rig.daemon.config_path)
                    .expect("load config")
                    .destinations
                    .len(),
                1,
                "AC-M6-38-3 (c): no destination added"
            );

            // Existing-password calls accept edge-whitespace / control-char inputs and pass them
            // through to restic instead of rejecting with InvalidPassword.
            let wrong_ws = format!(" wrong-{} ", repo.password);
            let err = client
                .connect_destination(&new_dest, &wrong_ws, &none, false)
                .expect_err("wrong edge-whitespace password fails at restic, not InvalidPassword");
            assert_dbus_error_name(&err, WRONG_PASSWORD);
            let err = client
                .add_destination(&new_dest, "connect", &wrong_ws, &none)
                .expect_err("AddDestination connect accepts existing-password syntax");
            assert_dbus_error_name(&err, WRONG_PASSWORD);
            let err = client
                .update_destination_password(saved.id.as_str(), &wrong_ws)
                .expect_err("UpdateDestinationPassword accepts existing-password syntax");
            assert_dbus_error_name(&err, WRONG_PASSWORD);

            // UpdateDestination in mode "connect" ignores repo_password even if whitespace-padded.
            let revision = destination_revision(client, &saved);
            let upd = client
                .update_destination(&saved, "connect", &wrong_ws, &none, false, &revision)
                .expect("UpdateDestination connect accepts existing password parameter");
            assert_eq!(
                upd.outcome,
                kestic_i18n::codes::DestinationUpdateOutcome::Saved
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-38-3 + AC-M6-06-11: `UpdateDestinationPassword` accepts an existing edge-whitespace
/// password (`password_via_env` becomes `true`), keeps backups/restores/kit-activation/probe
/// working while `password_via_env = true`, and clears `password_via_env` back to `false` when
/// updated to a normal password.
#[test]
fn ac_m6_38_3_update_destination_password_toggles_password_via_env() {
    common::run_isolated_test(
        "ac_m6_38_3_update_destination_password_toggles_password_via_env",
        "KESTIC_M6_38_3_TOGGLE_INNER",
        |root| {
            let rig = rig(root, "S38P3T");
            let client = &rig.daemon.client;
            let work = root.join("keywork");
            let repo_dir = work.join("repo");
            let src_dir = work.join("src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("note.txt"), b"hello-s38").expect("write src");

            // Initialize repo with an edge-whitespace password via RESTIC_PASSWORD, then add a
            // rule-conforming second key so we can switch between them via UpdateDestinationPassword.
            let edge_pw = format!(" {} ", strong_password());
            let normal_pw = strong_password();
            let init_out = Command::new(&rig.variant.bin)
                .args(["-r", &repo_dir.to_string_lossy(), "init"])
                .env("RESTIC_PASSWORD", &edge_pw)
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .output()
                .expect("restic init");
            assert!(init_out.status.success(), "init with edge_pw failed");

            let normal_pw_file = work.join("normal.pw");
            fs::write(&normal_pw_file, &normal_pw).expect("write normal pw");
            fs::set_permissions(&normal_pw_file, fs::Permissions::from_mode(0o600)).expect("chmod");
            let add_out = Command::new(&rig.variant.bin)
                .args(["-r", &repo_dir.to_string_lossy(), "key", "add"])
                .arg("--new-password-file")
                .arg(&normal_pw_file)
                .env("RESTIC_PASSWORD", &edge_pw)
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .output()
                .expect("restic key add");
            let _ = fs::remove_file(&normal_pw_file);
            assert!(add_out.status.success(), "key add normal_pw failed");

            let dest = Destination::new("Vault", DestinationKind::Local { path: repo_dir })
                .expect("destination");
            let none = BackendSecrets::default();
            let dest_id = client
                .add_destination(&dest, "connect", &normal_pw, &none)
                .expect("AddDestination connect with normal_pw");
            let mut backup = kestic_core::model::Backup::new(
                "Docs",
                kestic_core::excludes::Source::folder(src_dir),
                kestic_core::model::DestinationId::parse(&dest_id).expect("dest id"),
            )
            .expect("backup");
            backup.retention = kestic_core::model::RetentionPolicy::default();
            let backup_id_str = client.add_backup(&backup).expect("AddBackup");
            let backup_id = kestic_core::model::BackupId::parse(&backup_id_str).expect("backup id");

            // Flip to the edge-whitespace key via UpdateDestinationPassword -> password_via_env = true.
            client
                .update_destination_password(&dest_id, &edge_pw)
                .expect("UpdateDestinationPassword accepts edge-whitespace password");
            let cfg_after_edge = load_config(&rig.daemon.config_path).expect("load config");
            assert!(
                cfg_after_edge.destinations[0].password_via_env,
                "AC-M6-38-3: UpdateDestinationPassword sets password_via_env = true"
            );
            assert!(
                !cfg_after_edge.destinations[0].read_only,
                "writable destination stays read_only = false"
            );

            // While password_via_env = true: TestDestinationConnection(probe), backup, restore, and
            // ActivateRecoveryKit all work.
            let probe = client
                .test_destination_connection(&cfg_after_edge.destinations[0], "probe", "", &none)
                .expect("probe");
            assert!(probe.ok, "probe succeeds while password_via_env = true");

            client.start_backup(&backup_id_str).expect("start backup");
            let state = wait_for_state(client, Duration::from_secs(60), "backup ok", |s| {
                backup_summary(s, &backup_id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() != RunStatus::Running)
            });
            assert_eq!(
                backup_summary(&state, &backup_id)
                    .last_run
                    .as_ref()
                    .map(|r| r.status()),
                Some(RunStatus::Ok),
                "backup succeeds while password_via_env = true"
            );

            let snaps = client
                .list_backup_snapshots(&backup_id_str)
                .expect("snapshots");
            let restore_dir = work.join("restored");
            let restore_run = client
                .start_restore(&RestoreRequest {
                    destination_id: dest_id.clone(),
                    snapshot_id: snaps.current_snapshots[0].id.clone(),
                    selection: Vec::new(),
                    target: RestoreTarget::NewFolder {
                        dir: restore_dir.to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Never,
                    preview_id: None,
                })
                .expect("start restore");
            let state = wait_for_state(client, Duration::from_secs(60), "restore ok", |s| {
                s.recent_runs
                    .iter()
                    .find(|r| r.id().as_str() == restore_run)
                    .is_some_and(|r| r.status() != RunStatus::Running)
            });
            assert_eq!(
                state
                    .recent_runs
                    .iter()
                    .find(|r| r.id().as_str() == restore_run)
                    .map(|r| r.status()),
                Some(RunStatus::Ok),
                "restore succeeds while password_via_env = true"
            );
            assert_eq!(
                fs::read(restore_dir.join("note.txt")).expect("read restored"),
                b"hello-s38"
            );

            let kit_pw = new_kit_passphrase().expect("kit pw");
            client
                .activate_recovery_kit(&dest_id, &kit_pw, true, "")
                .expect("ActivateRecoveryKit while password_via_env = true");

            // Switch back to the normal password -> password_via_env resets to false.
            client
                .update_destination_password(&dest_id, &normal_pw)
                .expect("UpdateDestinationPassword back to normal password");
            let cfg_after_normal = load_config(&rig.daemon.config_path).expect("load config");
            assert!(
                !cfg_after_normal.destinations[0].password_via_env,
                "AC-M6-38-3: UpdateDestinationPassword clears password_via_env back to false"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-38-3: `AddDestination` in `"connect"` mode accepts existing edge-whitespace passwords via
/// `RESTIC_PASSWORD` fallback, sets `password_via_env = true` (keeping `read_only = false`), and
/// runs subsequent backups cleanly.
#[test]
fn ac_m6_38_3_add_destination_connect_edge_whitespace() {
    common::run_isolated_test(
        "ac_m6_38_3_add_destination_connect_edge_whitespace",
        "KESTIC_M6_38_3_ADD_CONNECT_INNER",
        |root| {
            let rig = rig(root, "S38P3AddConnect");
            let client = &rig.daemon.client;
            let work = root.join("work");
            let src = work.join("src");
            let repo = work.join("repo");
            fs::create_dir_all(&src).expect("mkdir src");
            fs::create_dir_all(&repo).expect("mkdir repo");
            fs::write(src.join("doc.txt"), b"add-connect-ws").expect("write doc");
            let edge_pw = format!(" {} ", strong_password());
            assert!(
                Command::new(&rig.variant.bin)
                    .arg("-r")
                    .arg(&repo)
                    .arg("init")
                    .env("RESTIC_PASSWORD", &edge_pw)
                    .env("RESTIC_CACHE_DIR", work.join("cache"))
                    .status()
                    .expect("run init")
                    .success()
            );

            let dest = Destination::new("EdgeAddConnect", DestinationKind::Local { path: repo })
                .expect("dest");
            let none = BackendSecrets::default();
            let probe = client
                .test_destination_connection(&dest, "connect", &edge_pw, &none)
                .expect("probe connect");
            assert!(probe.ok, "TestDestinationConnection connect succeeds");

            let added_id = client
                .add_destination(&dest, "connect", &edge_pw, &none)
                .expect("AC-M6-38-3: AddDestination(\"connect\") accepts edge-whitespace password");
            let cfg = load_config(&rig.daemon.config_path).expect("load config");
            let saved = cfg
                .destinations
                .iter()
                .find(|d| d.id.as_str() == added_id)
                .expect("saved dest");
            assert!(saved.password_via_env, "password_via_env persisted true");
            assert!(!saved.read_only, "AddDestination keeps read_only = false");

            let backup =
                Backup::new("EdgeBackup", Source::folder(src), saved.id.clone()).expect("backup");
            let bid = client.add_backup(&backup).expect("add backup");
            client.start_backup(&bid).expect("start backup");
            let state = wait_for_state(client, Duration::from_secs(60), "backup ok", |s| {
                backup_summary(s, &backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() != RunStatus::Running)
            });
            assert_eq!(
                backup_summary(&state, &backup.id)
                    .last_run
                    .as_ref()
                    .map(|r| r.status()),
                Some(RunStatus::Ok)
            );

            // Also verify pure-whitespace ("   ") in AddDestination("connect") and UpdateDestinationPassword.
            let ws_only = "   ";
            let repo2 = work.join("repo-ws-only");
            fs::create_dir_all(&repo2).expect("mkdir repo2");
            let normal2 = strong_password();
            let normal2_file = work.join("normal2.pw");
            fs::write(&normal2_file, &normal2).expect("write");
            fs::set_permissions(&normal2_file, fs::Permissions::from_mode(0o600)).expect("chmod");
            assert!(
                Command::new(&rig.variant.bin)
                    .arg("-r")
                    .arg(&repo2)
                    .arg("init")
                    .env("RESTIC_PASSWORD", ws_only)
                    .env("RESTIC_CACHE_DIR", work.join("cache2"))
                    .status()
                    .expect("init ws-only")
                    .success()
            );
            assert!(
                Command::new(&rig.variant.bin)
                    .arg("-r")
                    .arg(&repo2)
                    .args(["key", "add", "--new-password-file"])
                    .arg(&normal2_file)
                    .env("RESTIC_PASSWORD", ws_only)
                    .env("RESTIC_CACHE_DIR", work.join("cache2"))
                    .status()
                    .expect("add normal2 key")
                    .success()
            );
            let _ = fs::remove_file(&normal2_file);

            let dest2 = Destination::new("WsOnlyAdd", DestinationKind::Local { path: repo2 })
                .expect("dest2");
            let id2 = client
                .add_destination(&dest2, "connect", ws_only, &none)
                .expect("AddDestination(\"connect\") accepts whitespace-only password");
            assert!(
                load_config(&rig.daemon.config_path)
                    .expect("cfg2")
                    .destinations
                    .iter()
                    .find(|d| d.id.as_str() == id2)
                    .expect("d2")
                    .password_via_env
            );
            client
                .update_destination_password(&id2, &normal2)
                .expect("UpdateDestinationPassword clears password_via_env");
            client
                .update_destination_password(&id2, ws_only)
                .expect("UpdateDestinationPassword accepts whitespace-only password");
            assert!(
                load_config(&rig.daemon.config_path)
                    .expect("cfg2")
                    .destinations
                    .iter()
                    .find(|d| d.id.as_str() == id2)
                    .expect("d2")
                    .password_via_env
            );

            // UpdateDestination("init", "") must also refuse a stored BOM/edge-whitespace secret
            // before re-initializing (so `--password-file` never silently trims BOM on init).
            let d2_saved = load_config(&rig.daemon.config_path)
                .expect("cfg2 again")
                .destinations
                .into_iter()
                .find(|d| d.id.as_str() == id2)
                .expect("d2 saved");
            let rev2 = destination_revision(client, &d2_saved);
            let err_init = client
                .update_destination(&d2_saved, "init", "", &none, false, &rev2)
                .expect_err(
                    "UpdateDestination(\"init\", \"\") with stored whitespace-only password",
                );
            assert_dbus_error_name(&err_init, INVALID_PASSWORD);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-38-4: a destination whose saved password has a space at both edges (saved before the
/// check existed) (a) loads after a restart of the daemon and its backup runs as before (restic
/// trims what `kestic secret get` prints).
#[test]
fn ac_m6_38_4_dbus_stored_edge_space_loads_and_runs() {
    common::run_isolated_test(
        "ac_m6_38_4_dbus_stored_edge_space_loads_and_runs",
        "KESTIC_M6_38_4_INNER",
        |root| {
            let first = rig(root, "S38P4");
            let fx = first.add_backup("Docs", |_| {});
            let padded = format!(" {} ", fx.password);
            isolated_secret_store()
                .set_secret(
                    fx.dest.id.as_str(),
                    "repo",
                    &SecretValue::from_str_secret(padded.clone()),
                )
                .expect("store the padded password");
            first.daemon.stop();

            let rig = rig(root, "S38P4");
            let client = &rig.daemon.client;
            let state = client.get_state().expect("state after the restart");
            assert_eq!(
                dest_summary(&state, &fx.dest.id).destination.name,
                fx.dest.name,
                "AC-M6-38-4 (a): the destination loads"
            );
            assert!(
                stored_password(&fx.dest) == Some(padded.as_bytes().to_vec()),
                "AC-M6-38-4 (a): the saved password stays as it was"
            );
            client.start_backup(&fx.backup_id_str).expect("start run");
            let state = wait_for_state(client, Duration::from_secs(60), "run done", |s| {
                backup_summary(s, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() != RunStatus::Running)
            });
            assert_eq!(
                backup_summary(&state, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .map(|r| r.status()),
                Some(RunStatus::Ok),
                "AC-M6-38-4 (a): the backup runs as before"
            );
            assert!(
                !dest_summary(&state, &fx.dest.id).password_rejected,
                "AC-M6-38-4 (a): the password is not reported as rejected"
            );
            rig.daemon.stop();
        },
    );
}
