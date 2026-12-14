// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S11 (`AC-M6-11-3` (b), (c)): locked password store offers «Unlock…» (`UnlockSecretStore`)
//! and resumes the blocked action (backup run, connection test, kit action) without restarting.

use crate::common;

use common::m3::{LockableSecretStore, M3DaemonOpts, StdFakes, daemon_paths, spawn_m3_daemon};
use common::{find_kestic_binary, restic_binaries_latest, run_isolated_test_with_keyring};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationSetupMode, setup_destination};
use kestic_core::model::{
    Backup, Destination, DestinationKind, KeyId, KeyOwner, PendingKeyRemoval, ResticProvider,
    RunStatus, Source,
};
use kestic_core::provider::resolve_and_check;
use kestic_core::restic::ResticRuntime;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError, KitActivation};
use kestic_i18n::codes::{ConnectionTestCode, ServiceErrorCode};
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[test]
fn ac_m6_11_3_b_c_gui_unlock_resumes_blocked_backup() {
    run_isolated_test_with_keyring(
        "ac_m6_11_3_b_c_gui_unlock_resumes_blocked_backup",
        "KESTIC_M6_S11_GUI_UNLOCK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let (_, restic_bin) = restic_binaries_latest()
                .into_iter()
                .next()
                .expect("restic binary");

            let repo_dir = root.join("repo");
            let src_dir = root.join("src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), "hello").expect("write source file");

            let dest =
                Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
            let backup = Backup::new("Documents", Source::folder(&src_dir), dest.id.clone())
                .expect("backup");
            let backup_id = backup.id.to_string();

            let store = Arc::new(LockableSecretStore::new(false));
            let pw = SecretValue::from_str_secret(strong_password());
            let resolved = resolve_and_check(&ResticProvider::Custom {
                path: restic_bin.clone(),
            })
            .expect("resolve restic");
            let rt_dir = private_runtime_dir();
            let runtime = ResticRuntime {
                resolved: &resolved,
                secret_store: store.as_ref(),
                kestic_binary: Path::new("/nonexistent/kestic"),
                clock: &kestic_core::clock::SystemClock,
                cache_dir: None,
                runtime_dir: Some(rt_dir),
                ssh_config: None,
            };
            setup_destination(
                &dest,
                DestinationSetupMode::InitNew,
                &pw,
                &BackendCredentials::none(),
                &runtime,
            )
            .expect("init repo");

            store.locked.store(true, Ordering::SeqCst);

            let mut cfg = AppConfig::default();
            cfg.destinations.push(dest);
            cfg.backups.push(backup);
            save_config(&daemon_paths(root, "").0, &cfg).expect("save config");

            let bus_name = "net.daester.KesticM6S11Unlock";
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    secret_store: Some(store),
                    ..M3DaemonOpts::on_request("", bus_name, &restic_bin)
                },
            );

            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &IsolatedEnv::adopt(root),
                dbus_addr: &dbus_addr,
            }
            .run_with_env(
                "m6-secret-store-unlock",
                "wide",
                "en",
                "target/smoke-artifacts/m6-secret-store-unlock-wide-en.png",
                &["--bus-name", bus_name, "--no-autostart"],
                &[("KESTIC_TEST_BACKUP_ID", &backup_id)],
            );

            // (c) Verify the resumed backup actually ran and succeeded in the daemon.
            wait_until_within(Duration::from_secs(20), "resumed backup finished", || {
                daemon.client.get_state().is_ok_and(|st| {
                    st.backups
                        .iter()
                        .find(|b| b.backup.id.as_str() == backup_id)
                        .is_some_and(|b| {
                            b.last_run
                                .as_ref()
                                .is_some_and(|r| r.status() == RunStatus::Ok)
                        })
                })
            });
            let state = daemon.client.get_state().expect("get_state after unlock");
            let summary = state
                .backups
                .iter()
                .find(|b| b.backup.id.as_str() == backup_id)
                .expect("backup summary");
            assert_eq!(
                summary.last_run.as_ref().map(|r| r.status()),
                Some(RunStatus::Ok),
                "(c) blocked backup must complete with Ok after unlock"
            );

            daemon.stop();
        },
    );
}

#[test]
fn ac_m6_11_3_a_b_c_connection_test_and_kit_unlock() {
    run_isolated_test_with_keyring(
        "ac_m6_11_3_a_b_c_connection_test_and_kit_unlock",
        "KESTIC_M6_S11_CONN_KIT_UNLOCK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let (_, restic_bin) = restic_binaries_latest()
                .into_iter()
                .next()
                .expect("restic binary");

            let server = RestServerGuard::start_with_auth(&root.join("rest-data"));
            let mut dest = Destination::new(
                "RestAuth",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: Some("alice".to_string()),
                },
            )
            .expect("dest");
            dest.set_pending_kit_removal(PendingKeyRemoval {
                key_id: KeyId::parse("deadbeef".repeat(8)).expect("key id"),
                owner: KeyOwner::new("test", "host").expect("owner"),
                created: "2026-12-01".to_string(),
            });

            let store = Arc::new(LockableSecretStore::new(false));
            let pw = SecretValue::from_str_secret(strong_password());
            let rest_pw = SecretValue::from_str_secret(server.password());
            store
                .set_secret(&dest.id, &SecretKind::Rest, &rest_pw)
                .expect("store rest pw");
            let resolved = resolve_and_check(&ResticProvider::Custom {
                path: restic_bin.clone(),
            })
            .expect("resolve restic");
            let rt_dir = private_runtime_dir();
            let runtime = ResticRuntime {
                resolved: &resolved,
                secret_store: store.as_ref(),
                kestic_binary: Path::new("/nonexistent/kestic"),
                clock: &kestic_core::clock::SystemClock,
                cache_dir: None,
                runtime_dir: Some(rt_dir),
                ssh_config: None,
            };
            setup_destination(
                &dest,
                DestinationSetupMode::InitNew,
                &pw,
                &BackendCredentials::rest(Some(rest_pw)),
                &runtime,
            )
            .expect("init repo");
            store.locked.store(true, Ordering::SeqCst);

            let mut cfg = AppConfig::default();
            cfg.destinations.push(dest.clone());
            save_config(&daemon_paths(root, "").0, &cfg).expect("save config");

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    secret_store: Some(store),
                    ..M3DaemonOpts::on_request("", "net.daester.KesticM6S11ConnKit", &restic_bin)
                },
            );

            // Connection test with locked store -> ConnectionTestCode::SecretStoreLocked
            let test_res = daemon
                .client
                .test_destination_connection(&dest, "connect", "", &BackendSecrets::default())
                .expect("test_destination_connection");
            assert!(!test_res.ok, "expected failure, got: {test_res:?}");
            assert_eq!(
                test_res.error_kind,
                Some(ConnectionTestCode::SecretStoreLocked),
                "(a) connection test reports SecretStoreLocked"
            );

            // Kit action with locked store -> SecretStoreLocked
            let kit_res = daemon
                .client
                .activate_kit(dest.id.as_str(), "kit-passphrase-123", "");
            assert!(
                matches!(
                    kit_res,
                    KitActivation::NotActive(KesticDbusError::SecretStoreLocked(_))
                ),
                "(a) kit activation reports SecretStoreLocked, got {kit_res:?}"
            );
            let pending_key_id = "deadbeef".repeat(8);
            let remove_err = daemon
                .client
                .remove_key(dest.id.as_str(), &pending_key_id)
                .expect_err("remove_key must fail when locked");
            assert_eq!(
                KesticDbusError::from(remove_err).code(),
                ServiceErrorCode::SecretStoreLocked,
                "(a) remove_key reports SecretStoreLocked"
            );

            // (b) UnlockSecretStore unlocks and (c) connection test succeeds without restart
            assert!(
                daemon
                    .client
                    .unlock_secret_store()
                    .expect("UnlockSecretStore"),
                "(b) UnlockSecretStore returns true"
            );
            let after = daemon
                .client
                .test_destination_connection(&dest, "connect", "", &BackendSecrets::default())
                .expect("test_destination_connection after unlock");
            assert!(
                after.ok,
                "(c) connection test succeeds after unlock: {after:?}"
            );

            daemon.stop();
        },
    );
}
