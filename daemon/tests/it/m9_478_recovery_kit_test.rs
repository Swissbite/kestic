// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Integration tests for #478 (`AC-M9-478-1`..`AC-M9-478-4`) over D-Bus:
//! - `TestRecoveryKit` verification outcomes (`matched`, `other_key`, `wrong_password`, `error`),
//!   locked `SecretStore` handling on local vs. authenticated REST destinations, `read_only`
//!   support, and secret redaction.
//! - Persistence of `recovery_kit_last_tested_at_unix` (SQLite v12), `StatusChanged`, survival
//!   across daemon restart, preservation on failed tests, and clearing on kit renewal, repo
//!   re-init, and destination removal.
//! - Non-blocking guarantees alongside backups, mutual exclusion with concurrent `TestRecoveryKit`,
//!   key flows, exclusive maintenance, `UnlockDestination`, edits, and removal.
//! - `SetRecoveryKitReminder(0|6|12)`, invalid interval refusal, and calm behavior (no overall
//!   status escalation, no notifications, no tray attention).

use crate::common;

use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::m3::{
    LockableSecretStore, M3Daemon, M3DaemonOpts, M3Rig, StdFakes, assert_dbus_error_name,
    latest_variant, restic_variants_latest, spawn_m3_daemon, wait_for_state,
};
use common::{CapturedKesticSignal, KesticSignalCollector, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::save_config;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    ActiveRecoveryKit, Backup, Destination, DestinationId, DestinationKind, PendingKeyRemoval,
    Source,
};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::proxy::{Kestic1Proxy, StatusChangedStream};
use kestic_daemon::dbus_api::{
    BackendSecrets, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticDbusError,
};
use kestic_i18n::codes::{OverallStatusKind, ServiceErrorCode, TestRecoveryKitStatus};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_markerless_secret, strong_password};
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::{RestServerGuard, write_executable};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const T0: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

fn spawn_with_store_and_clock(
    root: &Path,
    sub: &str,
    bus: &str,
    restic_bin: &Path,
    store: Arc<LockableSecretStore>,
    clock: Arc<FakeClock>,
) -> M3Daemon {
    let mut opts = M3DaemonOpts::new(sub, bus, restic_bin, clock);
    opts.enable_monitors = false;
    opts.enable_scheduler = false;
    opts.secret_store = Some(store);
    spawn_m3_daemon(root, opts)
}

fn dest_tested_at(daemon: &M3Daemon, dest_id: &DestinationId) -> Option<i64> {
    daemon
        .client
        .get_state()
        .expect("GetState")
        .destinations
        .into_iter()
        .find(|d| &d.destination.id == dest_id)
        .expect("dest summary")
        .recovery_kit_last_tested_at_unix
}

fn local_dest(name: &str, repo: &Path) -> Destination {
    fs::create_dir_all(repo).expect("mkdir repo");
    Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("dest")
}

/// AC-M9-478-1 (d), (e), (f) & AC-M9-478-2 (b), (c), (d), (e):
/// Local destination with locked SecretStore still succeeds, `other_key`/`wrong_password` preserve
/// previous timestamp, timestamp survives daemon restart and emits `StatusChanged`, and renewal,
/// repo re-init, and removal clear it.
#[test]
fn ac_m9_478_1_and_2_dbus_lifecycle_locked_local_and_clearing() {
    run_isolated_test(
        "ac_m9_478_1_and_2_dbus_lifecycle_locked_local_and_clearing",
        "KESTIC_M9_478_LIFECYCLE_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let work = root.join("life");
            fs::create_dir_all(&work).expect("work");
            let repo = work.join("repo");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let _copied = copy_template_repo_with_passwords(&variant.bin, &repo, &daily_pw, None);

            let store = Arc::new(LockableSecretStore::new(false));
            let clock = Arc::new(FakeClock::new(T0));
            let bus = variant.bus_name("M9_478_LIFE");
            let daemon = spawn_with_store_and_clock(
                root,
                "life",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );

            let dest = local_dest("LocalKit", &repo);
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw.clone()),
                )
                .expect("store daily");
            let mut cfg = load_config(&daemon.config_path).expect("load cfg");
            cfg.destinations.push(dest.clone());
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            // Activate K1 via the real flow so its recorded owner/created match `restic key list`.
            let daemon = spawn_with_store_and_clock(
                root,
                "life",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            daemon
                .client
                .activate_recovery_kit(dest.id.as_str(), &kit_pw, true, "")
                .expect("activate k1");
            let k1 = daemon
                .client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == dest.id)
                .expect("dest")
                .destination
                .recovery_kit_key()
                .expect("k1 key id")
                .to_owned();
            daemon.stop();

            // Restart with locked SecretStore: Local destination must still verify!
            store.locked.store(true, Ordering::SeqCst);
            let daemon = spawn_with_store_and_clock(
                root,
                "life",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            assert_eq!(dest_tested_at(&daemon, &dest.id), None);

            // Track StatusChanged signal emission on matched.
            let conn = zbus::block_on(zbus::Connection::session()).expect("session");
            let proxy = zbus::block_on(
                Kestic1Proxy::builder(&conn)
                    .destination(bus.as_str())
                    .path(kestic_daemon::dbus_api::KESTIC_OBJECT_PATH)
                    .build(),
            )
            .expect("proxy");
            let mut status_stream =
                zbus::block_on(proxy.receive_status_changed()).expect("status stream");

            let matched = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect("TestRecoveryKit matched");
            assert_eq!(matched.status, TestRecoveryKitStatus::Matched);
            assert_eq!(matched.matched_key_id.as_deref(), Some(k1.as_str()));
            assert_eq!(matched.tested_at_unix, Some(T0.unix_timestamp()));
            assert_eq!(dest_tested_at(&daemon, &dest.id), Some(T0.unix_timestamp()));
            let sig = zbus::block_on(tokio_like_next_status(&mut status_stream))
                .expect("StatusChanged must fire on TestRecoveryKit matched");
            assert!(!sig.is_empty());
            let after_matched = daemon.client.get_state().expect("GetState after matched");
            let dest_after_matched = after_matched
                .destinations
                .iter()
                .find(|d| d.destination.id == dest.id)
                .expect("dest in state after matched");
            assert!(
                !dest_after_matched.busy,
                "destination must not be reported busy after TestRecoveryKit matched"
            );
            assert_eq!(
                dest_after_matched.recovery_kit_last_tested_at_unix,
                Some(T0.unix_timestamp())
            );

            // Other key (daily password), wrong password, and error preserve prior timestamp T0.
            let other = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &daily_pw)
                .expect("TestRecoveryKit other");
            assert_eq!(other.status, TestRecoveryKitStatus::OtherKey);
            assert_eq!(other.tested_at_unix, None);
            assert_eq!(dest_tested_at(&daemon, &dest.id), Some(T0.unix_timestamp()));

            let wrong = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), "wrong-kit-pass-478")
                .expect("TestRecoveryKit wrong");
            assert_eq!(wrong.status, TestRecoveryKitStatus::WrongPassword);
            assert_eq!(dest_tested_at(&daemon, &dest.id), Some(T0.unix_timestamp()));

            let repo_cfg = repo.join("config");
            let repo_cfg_bak = repo.join("config.bak");
            fs::rename(&repo_cfg, &repo_cfg_bak).expect("hide repo config");
            let err_res = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect("TestRecoveryKit error");
            fs::rename(&repo_cfg_bak, &repo_cfg).expect("restore repo config");
            assert_eq!(err_res.status, TestRecoveryKitStatus::Error);
            assert_eq!(err_res.tested_at_unix, None);
            assert_eq!(dest_tested_at(&daemon, &dest.id), Some(T0.unix_timestamp()));

            // Passphrase never appears in config or history DB.
            let cfg_text = fs::read_to_string(&daemon.config_path).expect("read cfg");
            assert_no_markerless_secret(&cfg_text, &kit_pw, "config.toml");
            let db_bytes = fs::read(daemon.state_dir.join("history.db")).expect("read db");
            let db_lossy = String::from_utf8_lossy(&db_bytes);
            assert_no_markerless_secret(&db_lossy, &kit_pw, "history.db");

            // Restart daemon and confirm timestamp survives.
            daemon.stop();
            let daemon = spawn_with_store_and_clock(
                root,
                "life",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            assert_eq!(dest_tested_at(&daemon, &dest.id), Some(T0.unix_timestamp()));
            assert_clearing_on_renew_reinit_and_remove(&daemon, &dest, &repo, &store, &k1);
            daemon.stop();
        },
    );
}

fn assert_clearing_on_renew_reinit_and_remove(
    daemon: &M3Daemon,
    dest: &Destination,
    repo: &Path,
    store: &LockableSecretStore,
    k1: &str,
) {
    // Kit renewal clears recorded test timestamp.
    store.locked.store(false, Ordering::SeqCst);
    let k2_pw = new_kit_passphrase().expect("k2 pw");
    daemon
        .client
        .activate_recovery_kit(dest.id.as_str(), &k2_pw, true, k1)
        .expect("renew kit");
    assert_eq!(dest_tested_at(daemon, &dest.id), None);

    // Re-test K2, then repo re-init clears it.
    let k2_res = daemon
        .client
        .test_recovery_kit(dest.id.as_str(), &k2_pw)
        .expect("test k2");
    assert_eq!(k2_res.status, TestRecoveryKitStatus::Matched);
    assert_eq!(dest_tested_at(daemon, &dest.id), Some(T0.unix_timestamp()));

    let rev = daemon
        .client
        .get_state()
        .expect("state")
        .destinations
        .into_iter()
        .find(|d| d.destination.id == dest.id)
        .expect("dest")
        .revision;
    let new_repo_pw = strong_password();
    fs::remove_dir_all(repo).expect("clear old repo dir");
    fs::create_dir_all(repo).expect("recreate empty repo dir");
    let _ = daemon
        .client
        .update_destination(
            dest,
            "init",
            &new_repo_pw,
            &BackendSecrets::default(),
            false,
            &rev,
        )
        .expect("init update");
    assert_eq!(dest_tested_at(daemon, &dest.id), None);

    // Re-record a matched timestamp on the re-initialized repo, then confirm removal deletes
    // its destination_state row from history.db.
    let k3_pw = new_kit_passphrase().expect("k3 pw");
    daemon
        .client
        .activate_recovery_kit(dest.id.as_str(), &k3_pw, true, "")
        .expect("activate k3");
    let k3_res = daemon
        .client
        .test_recovery_kit(dest.id.as_str(), &k3_pw)
        .expect("test k3");
    assert_eq!(k3_res.status, TestRecoveryKitStatus::Matched);
    assert_eq!(dest_tested_at(daemon, &dest.id), Some(T0.unix_timestamp()));

    daemon
        .client
        .remove_destination(dest.id.as_str())
        .expect("remove dest");
    let history = RunHistory::open(&daemon.state_dir).expect("open history after remove");
    let after = history
        .get_destination_maintenance_state(&dest.id)
        .expect("query destination_state after remove");
    assert_eq!(after.recovery_kit_tested_at, None);
    assert_eq!(after.recovery_kit_tested_key_id, None);
}

async fn tokio_like_next_status(stream: &mut StatusChangedStream) -> Option<String> {
    use zbus::export::ordered_stream::OrderedStreamExt;
    let item = stream.next().await?;
    item.args().ok().map(|a| a.overall_status_json.to_string())
}

/// AC-M9-478-1 (d): authenticated REST backend loads only backend credentials (returning
/// `SecretStoreLocked` when locked and succeeding when unlocked); `read_only = true` destination
/// remains testable via `--no-lock`.
#[test]
fn ac_m9_478_1_d_rest_auth_backend_secret_and_read_only() {
    run_isolated_test(
        "ac_m9_478_1_d_rest_auth_backend_secret_and_read_only",
        "KESTIC_M9_478_REST_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rest_data = root.join("rest-data");
            let server = RestServerGuard::start_with_auth(&rest_data);
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");

            let store = Arc::new(LockableSecretStore::new(false));
            let clock = Arc::new(FakeClock::new(T0));
            let bus = variant.bus_name("M9_478_REST");
            let daemon = spawn_with_store_and_clock(
                root,
                "rest",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            let dest = Destination::new(
                "AuthRest",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: Some("alice".to_owned()),
                },
            )
            .expect("rest dest");
            let backend = BackendSecrets {
                rest_password: server.password().to_string(),
                ..BackendSecrets::default()
            };
            daemon
                .client
                .add_destination(&dest, "init", &daily_pw, &backend)
                .expect("add rest");
            daemon
                .client
                .activate_recovery_kit(dest.id.as_str(), &kit_pw, true, "")
                .expect("activate kit");

            // Mark read_only = true and restart with locked SecretStore.
            let mut cfg = load_config(&daemon.config_path).expect("cfg");
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == dest.id)
                .expect("find dest")
                .read_only = true;
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            store.locked.store(true, Ordering::SeqCst);
            let daemon = spawn_with_store_and_clock(
                root,
                "rest",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            let err = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect_err("locked rest backend must return SecretStoreLocked");
            assert_eq!(err.code(), ServiceErrorCode::SecretStoreLocked);

            // Unlock SecretStore: read_only = true destination must still verify!
            store.locked.store(false, Ordering::SeqCst);
            let res = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect("unlocked read-only rest must succeed");
            assert_eq!(res.status, TestRecoveryKitStatus::Matched);
            daemon.stop();

            // Anonymous REST (no username -> empty backend_secret_slots) must succeed while locked!
            let anon_data = root.join("rest-anon-data");
            let anon = RestServerGuard::start_no_auth(&anon_data);
            let anon_dest = Destination::new(
                "AnonRest",
                DestinationKind::Rest {
                    url: anon.url,
                    username: None,
                },
            )
            .expect("anon rest dest");
            let anon_bus = variant.bus_name("M9_478_REST_ANON");
            let anon_store = Arc::new(LockableSecretStore::new(false));
            let anon_daemon = spawn_with_store_and_clock(
                root,
                "rest-anon",
                &anon_bus,
                &variant.bin,
                Arc::clone(&anon_store),
                Arc::clone(&clock),
            );
            anon_daemon
                .client
                .add_destination(&anon_dest, "init", &daily_pw, &BackendSecrets::default())
                .expect("add anon rest");
            anon_daemon
                .client
                .activate_recovery_kit(anon_dest.id.as_str(), &kit_pw, true, "")
                .expect("activate anon kit");
            anon_daemon.stop();

            anon_store.locked.store(true, Ordering::SeqCst);
            let anon_daemon = spawn_with_store_and_clock(
                root,
                "rest-anon",
                &anon_bus,
                &variant.bin,
                Arc::clone(&anon_store),
                Arc::clone(&clock),
            );
            let anon_res = anon_daemon
                .client
                .test_recovery_kit(anon_dest.id.as_str(), &kit_pw)
                .expect("locked anonymous rest must succeed");
            assert_eq!(anon_res.status, TestRecoveryKitStatus::Matched);
            anon_daemon.stop();
        },
    );
}

/// AC-M9-478-3 (a), (b), (c): input validation errors, `NotFound`, non-blocking alongside backup,
/// and mutual exclusion with second `TestRecoveryKit`, key flows, exclusive maintenance,
/// `UnlockDestination`, edit, and removal.
#[test]
fn ac_m9_478_3_validation_and_concurrency_matrix() {
    run_isolated_test(
        "ac_m9_478_3_validation_and_concurrency_matrix",
        "KESTIC_M9_478_CONC_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = restic_variants_latest()
                .into_iter()
                .next()
                .expect("latest restic");
            let work = root.join("conc");
            let repo1 = work.join("repo1");
            let repo2 = work.join("repo2");
            let gate = work.join("gate");
            let started = work.join("started");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let r1 =
                copy_template_repo_with_passwords(&variant.bin, &repo1, &daily_pw, Some(&kit_pw));
            let r2 =
                copy_template_repo_with_passwords(&variant.bin, &repo2, &daily_pw, Some(&kit_pw));
            let k1 = r1.kit_key_id.expect("k1");
            let k2 = r2.kit_key_id.expect("k2");

            // Wrapper restic that pauses on `key list` for repo1 while `gate` exists.
            let real_bin = variant.bin.display().to_string();
            let wrap = work.join("gated-restic");
            write_executable(
                &wrap,
                &format!(
                    r#"#!/usr/bin/env bash
if [[ "$*" == *"key list"* && "$*" == *"{repo1}"* && -f "{gate}" ]]; then
  echo "1" > "{started}"
  while [[ -f "{gate}" ]]; do sleep 0.05; done
fi
exec "{real_bin}" "$@"
"#,
                    repo1 = repo1.display(),
                    gate = gate.display(),
                    started = started.display(),
                ),
            );

            let store = Arc::new(LockableSecretStore::new(false));
            let clock = Arc::new(FakeClock::new(T0));
            let bus = variant.bus_name("M9_478_CONC");
            let daemon = spawn_with_store_and_clock(
                root,
                "conc",
                &bus,
                &wrap,
                Arc::clone(&store),
                Arc::clone(&clock),
            );

            let pending_id = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
            let mut d1 = local_dest("Dest1", &repo1);
            d1.set_active_recovery_kit(
                ActiveRecoveryKit {
                    key_id: k1.parse().expect("k1"),
                    created: Some("2026-01-01 10:00:00".to_owned()),
                    owner: Some("u@h".parse().expect("owner")),
                },
                Some(PendingKeyRemoval {
                    key_id: pending_id.parse().expect("pending"),
                    owner: "u@h".parse().expect("owner"),
                    created: "2026-01-01 09:00:00".to_owned(),
                }),
            );
            let mut d2 = local_dest("Dest2", &repo2);
            d2.set_active_recovery_kit(
                ActiveRecoveryKit {
                    key_id: k2.parse().expect("k2"),
                    created: Some("2026-01-01 10:00:00".to_owned()),
                    owner: Some("u@h".parse().expect("owner")),
                },
                None,
            );
            let d_no_kit = local_dest("NoKit", &work.join("repo3"));

            store
                .set_secret(
                    &d1.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw.clone()),
                )
                .expect("s1");
            store
                .set_secret(
                    &d2.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw.clone()),
                )
                .expect("s2");
            let mut cfg = load_config(&daemon.config_path).expect("cfg");
            cfg.destinations
                .extend([d1.clone(), d2.clone(), d_no_kit.clone()]);
            let src_dir = work.join("src");
            fs::create_dir_all(&src_dir).expect("src");
            fs::write(src_dir.join("hello.txt"), b"hello").expect("write");
            let backup = Backup::new("B1", Source::folder(&src_dir), d1.id.clone()).expect("b1");
            cfg.backups.push(backup.clone());
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            let daemon = spawn_with_store_and_clock(
                root,
                "conc",
                &bus,
                &wrap,
                Arc::clone(&store),
                Arc::clone(&clock),
            );

            assert_invalid_and_not_found(&daemon, &d1, &d_no_kit, &kit_pw);

            // Gate a TestRecoveryKit on d1.
            fs::write(&gate, b"hold").expect("gate");
            let client_t = daemon.client.clone();
            let d1_id = d1.id.as_str().to_owned();
            let kit_pw_t = kit_pw.to_string();
            let handle = thread::spawn(move || client_t.test_recovery_kit(&d1_id, &kit_pw_t));
            wait_until_within(Duration::from_secs(10), "kit test gated", || {
                started.exists()
            });

            let gate_ctx = GatedConcurrencyCtx {
                d1: &d1,
                d2: &d2,
                backup: &backup,
                k1: &k1,
                kit_pw: &kit_pw,
                daily_pw: &daily_pw,
                gate: &gate,
            };
            assert_concurrency_while_gated(&daemon, &gate_ctx);
            let d1_res = handle.join().expect("join").expect("d1 result");
            assert_eq!(d1_res.status, TestRecoveryKitStatus::Matched);
            daemon.stop();
        },
    );
}

fn assert_invalid_and_not_found(
    daemon: &M3Daemon,
    d1: &Destination,
    d_no_kit: &Destination,
    kit_pw: &str,
) {
    assert_eq!(
        daemon
            .client
            .test_recovery_kit("BAD!", kit_pw)
            .unwrap_err()
            .code(),
        ServiceErrorCode::InvalidInput
    );
    assert_eq!(
        daemon
            .client
            .test_recovery_kit("ffffffff", kit_pw)
            .unwrap_err()
            .code(),
        ServiceErrorCode::NotFound
    );
    assert_eq!(
        daemon
            .client
            .test_recovery_kit(d_no_kit.id.as_str(), kit_pw)
            .unwrap_err()
            .code(),
        ServiceErrorCode::InvalidInput
    );
    assert_eq!(
        daemon
            .client
            .test_recovery_kit(d1.id.as_str(), "")
            .unwrap_err()
            .code(),
        ServiceErrorCode::InvalidInput
    );
}

struct GatedConcurrencyCtx<'a> {
    d1: &'a Destination,
    d2: &'a Destination,
    backup: &'a Backup,
    k1: &'a str,
    kit_pw: &'a str,
    daily_pw: &'a str,
    gate: &'a Path,
}

fn assert_concurrency_while_gated(daemon: &M3Daemon, ctx: &GatedConcurrencyCtx<'_>) {
    // (c) Exclusive ops & second test on d1 are rejected with AlreadyRunning.
    assert_eq!(
        daemon
            .client
            .test_recovery_kit(ctx.d1.id.as_str(), ctx.kit_pw)
            .unwrap_err()
            .code(),
        ServiceErrorCode::AlreadyRunning
    );
    let already = "net.daester.Kestic.Error.AlreadyRunning";
    assert_dbus_error_name(
        &daemon
            .client
            .run_destination_maintenance(ctx.d1.id.as_str())
            .unwrap_err(),
        already,
    );
    assert_dbus_error_name(
        &daemon
            .client
            .unlock_destination(ctx.d1.id.as_str())
            .unwrap_err(),
        already,
    );
    assert_dbus_error_name(
        &daemon
            .client
            .activate_recovery_kit(
                ctx.d1.id.as_str(),
                &new_kit_passphrase().expect("pw"),
                true,
                ctx.k1,
            )
            .unwrap_err(),
        already,
    );
    assert_dbus_error_name(
        &daemon
            .client
            .update_destination_password(ctx.d1.id.as_str(), ctx.daily_pw)
            .unwrap_err(),
        already,
    );
    assert_dbus_error_name(
        &daemon
            .client
            .remove_destination(ctx.d1.id.as_str())
            .unwrap_err(),
        already,
    );
    assert_dbus_error_name(
        &daemon
            .client
            .change_repository_password(ctx.d1.id.as_str(), &strong_password())
            .unwrap_err(),
        already,
    );
    let pending_id = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    assert_dbus_error_name(
        &daemon
            .client
            .remove_key(ctx.d1.id.as_str(), pending_id)
            .unwrap_err(),
        already,
    );
    let rev = daemon
        .client
        .get_state()
        .expect("state")
        .destinations
        .into_iter()
        .find(|d| d.destination.id == ctx.d1.id)
        .expect("d1")
        .revision;
    assert_dbus_error_name(
        &daemon
            .client
            .update_destination(
                ctx.d1,
                "connect",
                "",
                &BackendSecrets::default(),
                true,
                &rev,
            )
            .unwrap_err(),
        already,
    );

    // Concurrent TestRecoveryKit on d2 succeeds!
    let d2_res = daemon
        .client
        .test_recovery_kit(ctx.d2.id.as_str(), ctx.kit_pw)
        .expect("d2 kit test allowed");
    assert_eq!(d2_res.status, TestRecoveryKitStatus::Matched);

    // (b) Normal backup on d1 is NOT blocked while TestRecoveryKit runs!
    let run_id = daemon
        .client
        .start_backup(ctx.backup.id.as_str())
        .expect("StartBackup must not be blocked by TestRecoveryKit");
    assert!(!run_id.is_empty());

    // Release gate and confirm d1 test completes cleanly.
    fs::remove_file(ctx.gate).expect("release gate");
}

/// AC-M9-478-2 (d): post-`init_in_place` `set_secret` failure clears recorded test timestamp;
/// SQLite write failure returns `tested_at_unix: None` instead of reporting fake persistence.
#[test]
fn ac_m9_478_2_post_init_failure_clears_and_readonly_db_honest() {
    run_isolated_test(
        "ac_m9_478_2_post_init_failure_clears_and_readonly_db_honest",
        "KESTIC_M9_478_FAIL_CLEAR_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let work = root.join("fc");
            let repo = work.join("repo");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let _copied = copy_template_repo_with_passwords(&variant.bin, &repo, &daily_pw, None);

            let store = Arc::new(LockableSecretStore::new(false));
            let clock = Arc::new(FakeClock::new(T0));
            let bus = variant.bus_name("M9_478_FC");
            let daemon = spawn_with_store_and_clock(
                root,
                "fc",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            let dest = local_dest("FailClear", &repo);
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw),
                )
                .expect("store");
            let mut cfg = load_config(&daemon.config_path).expect("cfg");
            cfg.destinations.push(dest.clone());
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            let daemon = spawn_with_store_and_clock(
                root,
                "fc",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            daemon
                .client
                .activate_recovery_kit(dest.id.as_str(), &kit_pw, true, "")
                .expect("activate");
            let matched = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect("match");
            assert_eq!(matched.tested_at_unix, Some(T0.unix_timestamp()));

            // Lock SecretStore so init_in_place succeeds in prepare_repository and fails set_secret.
            store.locked.store(true, Ordering::SeqCst);
            let rev = daemon
                .client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == dest.id)
                .expect("dest")
                .revision;
            fs::remove_dir_all(&repo).expect("remove repo");
            fs::create_dir_all(&repo).expect("recreate repo");
            let err = daemon
                .client
                .update_destination(
                    &dest,
                    "init",
                    &strong_password(),
                    &BackendSecrets::default(),
                    false,
                    &rev,
                )
                .expect_err("locked set_secret must fail");
            let dbus_err: KesticDbusError = err.into();
            assert_eq!(dbus_err.code(), ServiceErrorCode::SecretStoreLocked);
            assert_eq!(dest_tested_at(&daemon, &dest.id), None);
            daemon.stop();

            // Separate isolated sub-dir for read-only history.db so WAL state cannot leak.
            assert_readonly_db_honest(
                root,
                &variant.bin,
                &variant.bus_name("M9_478_FC_RO"),
                &clock,
            );
        },
    );
}

fn assert_readonly_db_honest(root: &Path, restic_bin: &Path, bus: &str, clock: &Arc<FakeClock>) {
    use std::os::unix::fs::PermissionsExt;

    let work = root.join("fc-ro");
    let repo = work.join("repo");
    let daily_pw = strong_password();
    let kit_pw = new_kit_passphrase().expect("kit pw");
    let _copied = copy_template_repo_with_passwords(restic_bin, &repo, &daily_pw, None);
    let store = Arc::new(LockableSecretStore::new(false));
    let daemon = spawn_with_store_and_clock(
        root,
        "fc-ro",
        bus,
        restic_bin,
        Arc::clone(&store),
        Arc::clone(clock),
    );
    let dest = local_dest("ReadOnlyDb", &repo);
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(daily_pw),
        )
        .expect("store");
    let mut cfg = load_config(&daemon.config_path).expect("cfg");
    cfg.destinations.push(dest.clone());
    save_config(&daemon.config_path, &cfg).expect("save cfg");
    daemon.stop();

    let daemon = spawn_with_store_and_clock(
        root,
        "fc-ro",
        bus,
        restic_bin,
        Arc::clone(&store),
        Arc::clone(clock),
    );
    daemon
        .client
        .activate_recovery_kit(dest.id.as_str(), &kit_pw, true, "")
        .expect("activate");
    let db_path = daemon.state_dir.join("history.db");
    let wal_path = daemon.state_dir.join("history.db-wal");
    let shm_path = daemon.state_dir.join("history.db-shm");
    daemon.stop();
    wait_until_within(
        Duration::from_secs(5),
        "history.db WAL/SHM closed before chmod 0444",
        || !wal_path.exists() && !shm_path.exists(),
    );

    let orig_mode = fs::metadata(&db_path).expect("meta").permissions();
    fs::set_permissions(&db_path, fs::Permissions::from_mode(0o444)).expect("chmod 0444");
    let daemon = spawn_with_store_and_clock(
        root,
        "fc-ro",
        bus,
        restic_bin,
        Arc::clone(&store),
        Arc::clone(clock),
    );
    let res = daemon
        .client
        .test_recovery_kit(dest.id.as_str(), &kit_pw)
        .expect("test with readonly db");
    assert_eq!(res.status, TestRecoveryKitStatus::Matched);
    assert_eq!(
        res.tested_at_unix, None,
        "SQLite write failure must not report tested_at_unix"
    );
    daemon.stop();
    fs::set_permissions(&db_path, orig_mode).expect("restore mode");
}

/// AC-M9-478-3 (c) reverse direction: `TestRecoveryKit` returns `AlreadyRunning` while
/// `UpdateDestination` is running restic.
#[test]
fn ac_m9_478_3_reverse_update_destination_blocks_test_kit() {
    run_isolated_test(
        "ac_m9_478_3_reverse_update_destination_blocks_test_kit",
        "KESTIC_M9_478_REV_UPD_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = restic_variants_latest()
                .into_iter()
                .next()
                .expect("latest restic");
            let work = root.join("rev");
            let repo = work.join("repo");
            let gate = work.join("gate");
            let started = work.join("started");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let copied =
                copy_template_repo_with_passwords(&variant.bin, &repo, &daily_pw, Some(&kit_pw));
            let k1 = copied.kit_key_id.expect("k1");

            let real_bin = variant.bin.display().to_string();
            let wrap = work.join("gated-update-restic");
            write_executable(
                &wrap,
                &format!(
                    "#!/usr/bin/env bash\n\
                     if [[ \"$*\" == *\"cat\"*\"config\"* && -f \"{gate}\" ]]; then\n\
                       echo 1 > \"{started}\"\n\
                       while [[ -f \"{gate}\" ]]; do sleep 0.05; done\n\
                     fi\n\
                     exec \"{real_bin}\" \"$@\"\n",
                    gate = gate.display(),
                    started = started.display(),
                ),
            );

            let store = Arc::new(LockableSecretStore::new(false));
            let clock = Arc::new(FakeClock::new(T0));
            let bus = variant.bus_name("M9_478_REV");
            let daemon = spawn_with_store_and_clock(
                root,
                "rev",
                &bus,
                &wrap,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            let mut dest = local_dest("RevUpd", &repo);
            dest.set_active_recovery_kit(
                ActiveRecoveryKit {
                    key_id: k1.parse().expect("k1"),
                    created: Some("2026-01-01 10:00:00".to_owned()),
                    owner: Some("u@h".parse().expect("owner")),
                },
                None,
            );
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw),
                )
                .expect("secret");
            let mut cfg = load_config(&daemon.config_path).expect("cfg");
            cfg.destinations.push(dest.clone());
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            let daemon = spawn_with_store_and_clock(
                root,
                "rev",
                &bus,
                &wrap,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            let rev = daemon
                .client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == dest.id)
                .expect("dest")
                .revision;
            fs::write(&gate, b"hold").expect("gate");
            let client_t = daemon.client.clone();
            let dest_t = dest.clone();
            let handle = thread::spawn(move || {
                client_t.update_destination(
                    &dest_t,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    true,
                    &rev,
                )
            });
            wait_until_within(Duration::from_secs(10), "update gated", || started.exists());

            let err = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect_err("TestRecoveryKit must be refused during UpdateDestination");
            assert_eq!(err.code(), ServiceErrorCode::AlreadyRunning);

            fs::remove_file(&gate).expect("release");
            handle.join().expect("join").expect("update finished");
            daemon.stop();
        },
    );
}

/// AC-M9-478-4 (a), (c): `SetRecoveryKitReminder` validates 0/6/12, persists in `config.toml`,
/// and a due reminder never escalates `overall.kind`, sends notifications, or triggers tray attention.
#[test]
fn ac_m9_478_4_reminder_setting_and_calm_overall_status() {
    run_isolated_test(
        "ac_m9_478_4_reminder_setting_and_calm_overall_status",
        "KESTIC_M9_478_REM_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let work = root.join("rem");
            let repo = work.join("repo");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let copied =
                copy_template_repo_with_passwords(&variant.bin, &repo, &daily_pw, Some(&kit_pw));
            let k1 = copied.kit_key_id.expect("k1");

            let store = Arc::new(LockableSecretStore::new(false));
            // 14 months after kit creation so reminder is due for both 6 and 12 months.
            let clock = Arc::new(FakeClock::new(datetime!(2027-03-01 12:00:00 UTC)));
            let bus = variant.bus_name("M9_478_REM");
            let daemon = spawn_with_store_and_clock(
                root,
                "rem",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );

            let mut dest = local_dest("OldKit", &repo);
            dest.set_active_recovery_kit(
                ActiveRecoveryKit {
                    key_id: k1.parse().expect("k1"),
                    created: Some("2026-01-01 10:00:00".to_owned()),
                    owner: Some("u@h".parse().expect("owner")),
                },
                None,
            );
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw),
                )
                .expect("secret");
            let mut cfg = load_config(&daemon.config_path).expect("cfg");
            cfg.destinations.push(dest);
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            let daemon = spawn_with_store_and_clock(
                root,
                "rem",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );

            // Default Off.
            assert_eq!(
                daemon
                    .client
                    .get_state()
                    .expect("state")
                    .config
                    .recovery_kit_reminder_months,
                0
            );

            // Invalid rejected without changing config.
            let err = daemon
                .client
                .set_recovery_kit_reminder(3)
                .expect_err("interval 3 must fail");
            let dbus_err: KesticDbusError = err.into();
            assert_eq!(dbus_err.code(), ServiceErrorCode::InvalidInput);
            assert_eq!(
                daemon
                    .client
                    .get_state()
                    .expect("state")
                    .config
                    .recovery_kit_reminder_months,
                0
            );

            // Subscribe to StatusChanged and verify valid intervals persist with calm status and zero notifications.
            let conn = zbus::block_on(zbus::Connection::session()).expect("session");
            let proxy = zbus::block_on(
                Kestic1Proxy::builder(&conn)
                    .destination(bus.as_str())
                    .path(kestic_daemon::dbus_api::KESTIC_OBJECT_PATH)
                    .build(),
            )
            .expect("proxy");
            let mut status_stream =
                zbus::block_on(proxy.receive_status_changed()).expect("status stream");

            for months in [6u32, 12, 0] {
                daemon
                    .client
                    .set_recovery_kit_reminder(months)
                    .expect("set interval");
                let status_json = zbus::block_on(tokio_like_next_status(&mut status_stream))
                    .expect("StatusChanged must fire on SetRecoveryKitReminder");
                let status_val: serde_json::Value =
                    serde_json::from_str(&status_json).expect("status json");
                let tray = status_val["tray_status"]
                    .as_str()
                    .expect("tray_status string in StatusChanged");
                assert_ne!(
                    tray, "NeedsAttention",
                    "kit test reminder must not set tray attention: {status_json}"
                );
                let state = daemon.client.get_state().expect("state");
                assert_eq!(state.config.recovery_kit_reminder_months, months);
                assert_ne!(state.overall.kind, OverallStatusKind::Warning);
                assert_ne!(state.overall.kind, OverallStatusKind::Error);
                let on_disk = load_config(&daemon.config_path).expect("on disk");
                assert_eq!(on_disk.recovery_kit_reminder_months, months);
            }
            // quiet window: allow any unexpected async notification to arrive before asserting none were sent.
            std::thread::sleep(Duration::from_millis(200));
            let notifs = fakes.notif.snapshot();
            assert!(
                notifs.is_empty(),
                "kit test reminder must send no desktop notifications: {notifs:?}"
            );
            daemon.stop();
        },
    );
}

fn wait_for_status_not_busy(
    daemon: &M3Daemon,
    signals: &KesticSignalCollector,
    since_count: usize,
    dest_id: &DestinationId,
    label: &str,
) {
    wait_until_within(Duration::from_secs(10), label, || {
        signals
            .snapshot()
            .into_iter()
            .skip(since_count)
            .any(|sig| matches!(sig, CapturedKesticSignal::StatusChanged(_)))
    });
    let state = daemon
        .client
        .get_state()
        .expect("GetState after StatusChanged");
    let dest = state
        .destinations
        .iter()
        .find(|d| &d.destination.id == dest_id)
        .expect("dest in GetState");
    assert!(!dest.busy, "{label}: GetState must report busy == false");
}

/// AC-M9-478-2 (#771-0.2): `TestRecoveryKit` emits `StatusChanged` with `busy == false` on
/// `Matched`, `WrongPassword`, `OtherKey`, and `Error` so the GUI never stays stuck busy.
#[test]
fn ac_m9_478_test_recovery_kit_publishes_not_busy_on_all_outcomes() {
    run_isolated_test(
        "ac_m9_478_test_recovery_kit_publishes_not_busy_on_all_outcomes",
        "KESTIC_M9_478_BUSY_SIGNAL_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let work = root.join("sig");
            fs::create_dir_all(&work).expect("work");
            let repo = work.join("repo");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let _copied = copy_template_repo_with_passwords(&variant.bin, &repo, &daily_pw, None);

            let store = Arc::new(LockableSecretStore::new(false));
            let clock = Arc::new(FakeClock::new(T0));
            let bus = variant.bus_name("M9_478_SIG");
            let daemon = spawn_with_store_and_clock(
                root,
                "sig",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            let dest = local_dest("LocalSig", &repo);
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(daily_pw.clone()),
                )
                .expect("store daily");
            let mut cfg = load_config(&daemon.config_path).expect("load cfg");
            cfg.destinations.push(dest.clone());
            save_config(&daemon.config_path, &cfg).expect("save cfg");
            daemon.stop();

            let daemon = spawn_with_store_and_clock(
                root,
                "sig",
                &bus,
                &variant.bin,
                Arc::clone(&store),
                Arc::clone(&clock),
            );
            daemon
                .client
                .activate_recovery_kit(dest.id.as_str(), &kit_pw, true, "")
                .expect("activate kit");

            let signals =
                KesticSignalCollector::start(&bus, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);

            let before = signals.snapshot().len();
            let res = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect("Matched");
            assert_eq!(res.status, TestRecoveryKitStatus::Matched);
            wait_for_status_not_busy(
                &daemon,
                &signals,
                before,
                &dest.id,
                "StatusChanged after Matched",
            );

            let before = signals.snapshot().len();
            let res = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), "wrong-kit-pass-02")
                .expect("WrongPassword");
            assert_eq!(res.status, TestRecoveryKitStatus::WrongPassword);
            wait_for_status_not_busy(
                &daemon,
                &signals,
                before,
                &dest.id,
                "StatusChanged after WrongPassword",
            );

            let before = signals.snapshot().len();
            let res = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &daily_pw)
                .expect("OtherKey");
            assert_eq!(res.status, TestRecoveryKitStatus::OtherKey);
            wait_for_status_not_busy(
                &daemon,
                &signals,
                before,
                &dest.id,
                "StatusChanged after OtherKey",
            );

            let before = signals.snapshot().len();
            let repo_cfg = repo.join("config");
            let repo_cfg_bak = repo.join("config.bak");
            fs::rename(&repo_cfg, &repo_cfg_bak).expect("hide repo config");
            let res = daemon
                .client
                .test_recovery_kit(dest.id.as_str(), &kit_pw)
                .expect("Error");
            fs::rename(&repo_cfg_bak, &repo_cfg).expect("restore repo config");
            assert_eq!(res.status, TestRecoveryKitStatus::Error);
            wait_for_status_not_busy(
                &daemon,
                &signals,
                before,
                &dest.id,
                "StatusChanged after Error",
            );

            daemon.stop();
        },
    );
}

/// AC-M9-706-3 (#771-1.4): `TestRecoveryKit` across a USB mountpoint shift probes and follows
/// the shifted path and persists `recovery_kit_last_tested_at_unix`.
#[test]
fn ac_m9_706_3_test_recovery_kit_across_mountpoint_shift_persists_tested_at() {
    run_isolated_test(
        "ac_m9_706_3_test_recovery_kit_across_mountpoint_shift_persists_tested_at",
        "KESTIC_M9_706_3_KIT_SHIFT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9KITSH", T0, |o| {
                o.enable_scheduler = false;
            });

            let mount_a = root.join(&rig.sub).join("media").join("ShiftA");
            let mount_b = root.join(&rig.sub).join("media").join("ShiftB");
            let repo_a = mount_a.join("kestic-repo");
            let repo_b = mount_b.join("kestic-repo");
            fs::create_dir_all(&repo_a).expect("mkdir repo_a");

            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "ShiftDrive".to_string(),
                uuid: "uuid-kit-shift-14".to_string(),
                mount_points: vec![mount_a.to_string_lossy().into_owned()],
                drive_name: "drive_sdb1".to_string(),
                size_bytes: 64 * 1024 * 1024 * 1024,
                removable: true,
                connection_bus: "usb".to_string(),
            });

            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            let dest = Destination::new(
                "UsbKit",
                DestinationKind::Local {
                    path: repo_a.clone(),
                },
            )
            .expect("dest");
            let dest_id = DestinationId::parse(
                rig.daemon
                    .client
                    .add_destination(&dest, "init", &daily_pw, &BackendSecrets::default())
                    .expect("AddDestination"),
            )
            .expect("dest id");
            rig.daemon
                .client
                .activate_recovery_kit(dest_id.as_str(), &kit_pw, true, "")
                .expect("ActivateRecoveryKit");

            // Shift the mountpoint without calling RefreshAvailability first so
            // TestRecoveryKit itself must probe and follow the shift.
            fs::create_dir_all(&mount_b).expect("mkdir mount_b");
            fs::rename(&repo_a, &repo_b).expect("move repo to shifted mount");
            udisks.unmount_filesystem("sdb1");
            udisks.mount_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "ShiftDrive".to_string(),
                uuid: "uuid-kit-shift-14".to_string(),
                mount_points: vec![mount_b.to_string_lossy().into_owned()],
                drive_name: "drive_sdb1".to_string(),
                size_bytes: 64 * 1024 * 1024 * 1024,
                removable: true,
                connection_bus: "usb".to_string(),
            });

            let res = rig
                .daemon
                .client
                .test_recovery_kit(dest_id.as_str(), &kit_pw)
                .expect("TestRecoveryKit across shift");
            assert_eq!(res.status, TestRecoveryKitStatus::Matched);
            assert_eq!(
                res.tested_at_unix,
                Some(T0.unix_timestamp()),
                "TestRecoveryKit across mountpoint shift must persist recovery_kit_tested_at"
            );

            let state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "tested_at persisted",
                |s| {
                    s.destinations
                        .iter()
                        .find(|d| d.destination.id == dest_id)
                        .is_some_and(|d| {
                            d.recovery_kit_last_tested_at_unix == Some(T0.unix_timestamp())
                                && !d.busy
                        })
                },
            );
            let summary = state
                .destinations
                .iter()
                .find(|d| d.destination.id == dest_id)
                .expect("dest summary");
            assert_eq!(
                summary.destination.kind,
                DestinationKind::Local { path: repo_b },
                "shifted mountpoint persisted on destination"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-3: `RemoveOldDailyKey` succeeds when a connected USB destination shifts mountpoint
/// (`/ShiftA` -> `/ShiftB`, same `fs_uuid` + `mount_relative_path`) between `ConnectDestination`
/// and `RemoveOldDailyKey`, without burning the one-time `removal_token`.
#[test]
fn ac_m9_706_3_remove_old_daily_key_succeeds_across_mountpoint_shift() {
    run_isolated_test(
        "ac_m9_706_3_remove_old_daily_key_succeeds_across_mountpoint_shift",
        "KESTIC_M9_706_3_RM_OLD_SHIFT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9R478O", T0, |o| {
                o.enable_monitors = false;
                o.enable_meta_snapshots = true;
            });

            let mount_a = root.join(&rig.sub).join("media").join("ShiftOldA");
            let mount_b = root.join(&rig.sub).join("media").join("ShiftOldB");
            let repo_a = mount_a.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src-old");
            fs::create_dir_all(&repo_a).expect("mkdir repo_a");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), b"payload").expect("write src");

            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "ShiftOld".to_string(),
                uuid: "uuid-shift-old-key".to_string(),
                mount_points: vec![mount_a.to_string_lossy().into_owned()],
                drive_name: "drive_sdb1".to_string(),
                size_bytes: 128 * 1024 * 1024 * 1024,
                removable: true,
                connection_bus: "usb".to_string(),
            });

            // Initialize destination, create a backup + recovery kit (writes kestic-meta with
            // daily_key_id and recovery_key_id), then remove the destination to simulate a new
            // computer connecting with the recovery passphrase.
            let initial_dest = Destination::new(
                "ShiftOldInit",
                DestinationKind::Local {
                    path: repo_a.clone(),
                },
            )
            .expect("dest");
            let init_pw = strong_password();
            let init_id = DestinationId::parse(
                rig.daemon
                    .client
                    .add_destination(&initial_dest, "init", &init_pw, &BackendSecrets::default())
                    .expect("AddDestination"),
            )
            .expect("dest id");
            let backup = Backup::new("ShiftOldBk", Source::folder(&src_dir), init_id.clone())
                .expect("backup");
            let bk_id = rig.daemon.client.add_backup(&backup).expect("AddBackup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "initial meta snapshot written",
                |s| {
                    s.recent_runs.iter().any(|r| {
                        matches!(r.kind(), kestic_core::model::RunKind::Meta { .. })
                            && r.status() == kestic_core::model::RunStatus::Ok
                    }) && !s.destinations.iter().any(|d| d.busy)
                },
            );

            let kit_pw = new_kit_passphrase().expect("kit passphrase");
            rig.daemon
                .client
                .activate_recovery_kit(init_id.as_str(), kit_pw.as_str(), true, "")
                .expect("ActivateRecoveryKit");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "post-kit meta snapshot written",
                |s| {
                    s.recent_runs
                        .iter()
                        .filter(|r| {
                            matches!(r.kind(), kestic_core::model::RunKind::Meta { .. })
                                && r.status() == kestic_core::model::RunStatus::Ok
                        })
                        .count()
                        >= 2
                        && !s.destinations.iter().any(|d| d.busy)
                },
            );
            rig.daemon
                .client
                .remove_backup(&bk_id)
                .expect("RemoveBackup");
            rig.daemon
                .client
                .remove_destination(init_id.as_str())
                .expect("RemoveDestination");

            let dest = Destination::new("ShiftOldUsb", DestinationKind::Local { path: repo_a })
                .expect("dest");
            let connected = rig
                .daemon
                .client
                .connect_destination(&dest, kit_pw.as_str(), &BackendSecrets::default(), false)
                .expect("ConnectDestination with recovery passphrase");
            let old_key_id = connected
                .old_daily_key
                .as_ref()
                .expect("old daily key offered")
                .id
                .clone();
            let token = connected.removal_token.expect("removal token");

            // Shift mountpoint before calling RemoveOldDailyKey.
            fs::rename(&mount_a, &mount_b).expect("rename mount_a -> mount_b");
            udisks.remove_filesystem("sdb1");
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "ShiftOld".to_string(),
                uuid: "uuid-shift-old-key".to_string(),
                mount_points: vec![mount_b.to_string_lossy().into_owned()],
                drive_name: "drive_sdb1".to_string(),
                size_bytes: 128 * 1024 * 1024 * 1024,
                removable: true,
                connection_bus: "usb".to_string(),
            });

            rig.daemon
                .client
                .remove_old_daily_key(&connected.destination_id, &old_key_id, &token)
                .expect("RemoveOldDailyKey must succeed across USB mountpoint shift");
            rig.daemon.stop();
        },
    );
}
