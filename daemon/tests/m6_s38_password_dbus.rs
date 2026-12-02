// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S38 over D-Bus: the daemon refuses an entered password with whitespace at its edges or a
//! control character before any restic call or change of the password store (AC-M6-38-3), and a
//! password saved earlier with an edge space still loads and runs (AC-M6-38-4).

mod common;

use common::isolated_secret_store;
use common::m3::{
    M3Rig, assert_dbus_error_name, backup_summary, dest_summary, latest_variant, wait_for_state,
};
use common::revision::destination_revision;
use kestic_core::model::{Destination, DestinationKind, RunStatus};
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_test_support::config::load_config;
use kestic_test_support::repo_template::copy_template_repo;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

const INVALID_PASSWORD: &str = "net.daester.Kestic.Error.InvalidPassword";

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

/// AC-M6-38-3: `AddDestination`, `UpdateDestination` and `UpdateDestinationPassword` with a
/// refused password (a) fail with `Error.InvalidPassword`, (b) start no restic, and (c) change
/// nothing in the password store (nor in `config.toml`).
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
                for mode in ["connect", "init"] {
                    let err = client
                        .add_destination(&new_dest, mode, &password, &none)
                        .expect_err("AddDestination refused");
                    assert_dbus_error_name(&err, INVALID_PASSWORD);
                }
                let revision = destination_revision(client, &saved);
                for mode in ["init", "connect"] {
                    let err = client
                        .update_destination(&saved, mode, &password, &none, true, &revision)
                        .expect_err("UpdateDestination refused");
                    assert_dbus_error_name(&err, INVALID_PASSWORD);
                }
                let err = client
                    .update_destination_password(saved.id.as_str(), &password)
                    .expect_err("UpdateDestinationPassword refused");
                assert_dbus_error_name(&err, INVALID_PASSWORD);
            }

            assert_eq!(
                rig.wrapper.started_repo_count(),
                starts,
                "AC-M6-38-3 (b): no restic started"
            );
            assert_eq!(
                stored_password(&saved),
                saved_password,
                "AC-M6-38-3 (c): the saved password is unchanged"
            );
            assert_eq!(
                stored_password(&new_dest),
                None,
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
            assert_eq!(
                stored_password(&fx.dest),
                Some(padded.as_bytes().to_vec()),
                "AC-M6-38-4 (a): the saved password stays as it was"
            );
            client.start_backup(&fx.backup_id_str).expect("start run");
            let state = wait_for_state(client, Duration::from_secs(60), "run done", |s| {
                backup_summary(s, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status != RunStatus::Running)
            });
            assert_eq!(
                backup_summary(&state, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .map(|r| r.status),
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
