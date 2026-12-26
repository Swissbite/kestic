// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Secret Service, password store unlock, `kestic secret get`, and D-Bus password validation.

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fakes::{LockableSecretStore, StdFakes};
use common::isolation::{
    find_kestic_binary, isolated_secret_store, latest_variant, restic_binaries_latest,
    run_isolated_test, run_isolated_test_with_keyring,
};
use common::revision::destination_revision;
use common::state_wait::{assert_dbus_error_name, backup_summary, dest_summary, wait_for_state};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationSetupMode, setup_destination};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, Destination, DestinationId, DestinationKind, KeyId, KeyOwner, PendingKeyRemoval,
    ResticProvider, RetentionPolicy, Run, RunStatus, Source,
};
use kestic_core::provider::resolve_and_check;
use kestic_core::secrets::{FileSecretStore, SecretError, SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    BackendSecrets, KesticDbusError, KitActivation, RestoreOverwrite, RestoreRequest, RestoreTarget,
};
use kestic_daemon::secrets::SecretServiceStore;
use kestic_i18n::codes::{ConnectionTestCode, DestinationUpdateOutcome, ServiceErrorCode};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::tools::RestServerGuard;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::{OwnedObjectPath, OwnedVariant, block_on, interface};

const INVALID_PASSWORD: &str = "net.daester.Kestic.Error.InvalidPassword";
const WRONG_PASSWORD: &str = "net.daester.Kestic.Error.WrongPassword";

fn kestic_cmd(args: &[&str]) -> Command {
    let mut cmd = Command::new(find_kestic_binary());
    cmd.args(args);
    cmd
}

fn rig(root: &Path, base: &str) -> DaemonRig {
    common::rigs::start_on_request_rig(root, &latest_variant(), base, |_| {})
}

fn stored_password(dest: &Destination) -> Option<Vec<u8>> {
    isolated_secret_store()
        .get_secret(&dest.id, &SecretKind::Repo)
        .expect("read password store")
        .map(|v| v.as_bytes().to_vec())
}

fn refused_passwords(valid: &str) -> Vec<String> {
    vec![
        format!(" {valid}"),
        format!("{valid} "),
        format!("{valid}\n"),
        format!("a\t{valid}"),
        format!("{valid}\u{1b}"),
    ]
}

fn init_repo_with_primary_and_secondary_key(
    restic: &Path,
    repo: &Path,
    cache_dir: &Path,
    primary_pw: &str,
    secondary_pw: &str,
) {
    fs::create_dir_all(repo).expect("mkdir repo");
    let init = Command::new(restic)
        .args(["-r", &repo.to_string_lossy(), "init"])
        .env("RESTIC_PASSWORD", primary_pw)
        .env("RESTIC_CACHE_DIR", cache_dir)
        .output()
        .expect("restic init");
    assert!(init.status.success(), "restic init failed");

    let pw_file = repo.with_extension("secondary.pw");
    fs::write(&pw_file, secondary_pw).expect("write secondary pw");
    fs::set_permissions(&pw_file, fs::Permissions::from_mode(0o600)).expect("chmod");
    let add = Command::new(restic)
        .args(["-r", &repo.to_string_lossy(), "key", "add"])
        .arg("--new-password-file")
        .arg(&pw_file)
        .env("RESTIC_PASSWORD", primary_pw)
        .env("RESTIC_CACHE_DIR", cache_dir)
        .output()
        .expect("restic key add");
    let _ = fs::remove_file(&pw_file);
    assert!(add.status.success(), "restic key add failed");
}

/// AC-M1-05-2 (`kestic secret get` outputs the exact password with Exit 0 and fails with Exit 1
/// and empty stdout for an unknown id) and AC-M1-05-3 (real restic reads the repository password
/// through `RESTIC_PASSWORD_COMMAND`), against the headless keyring on the private session bus.
#[test]
fn ac_m1_05_1_05_2_05_3_05_4_kestic_secret_get_over_isolated_dbus_keyring_and_restic() {
    run_isolated_test_with_keyring(
        "ac_m1_05_1_05_2_05_3_05_4_kestic_secret_get_over_isolated_dbus_keyring_and_restic",
        "KESTIC_M1_S05_SECRET_GET_INNER",
        |root| {
            let restic_exe = restic_binaries_latest().pop().expect("latest restic").1;
            let repo_dir = root.join("repo");
            let bin = find_kestic_binary();

            let store = isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xa").expect("dest id");
            let pw = SecretValue::from_str_secret(strong_password());
            store
                .set_secret(&dest_id, &SecretKind::Repo, &pw)
                .expect("set secret in isolated keyring");

            let ok_out = kestic_cmd(&["secret", "get", dest_id.as_str()])
                .output()
                .expect("run kestic secret get");
            assert_eq!(ok_out.status.code(), Some(0));
            assert_eq!(
                ok_out.stdout,
                pw.as_str().unwrap().as_bytes(),
                "kestic secret get printed a different value"
            );

            let miss_out = kestic_cmd(&["secret", "get", "zzzzzzzz"])
                .output()
                .expect("run kestic secret get missing");
            assert_eq!(miss_out.status.code(), Some(1));
            assert!(miss_out.stdout.is_empty());

            let pw_cmd = format!("{} secret get {dest_id}", bin.display());
            let init_out = Command::new(&restic_exe)
                .args(["-r", &repo_dir.to_string_lossy(), "init"])
                .env_remove("RESTIC_PASSWORD")
                .env("RESTIC_PASSWORD_COMMAND", &pw_cmd)
                .output()
                .expect("restic init");
            assert!(
                init_out.status.success(),
                "restic init failed: {}",
                String::from_utf8_lossy(&init_out.stderr)
            );

            let snap_out = Command::new(&restic_exe)
                .args(["-r", &repo_dir.to_string_lossy(), "snapshots", "--json"])
                .env_remove("RESTIC_PASSWORD")
                .env("RESTIC_PASSWORD_COMMAND", &pw_cmd)
                .output()
                .expect("restic snapshots");
            assert!(snap_out.status.success());
        },
    );
}

/// AC-M1-05-1 (FR-08): against the headless keyring a secret can be (a) written and read back,
/// (b) replaced by a new value and (c) deleted, after which it reads as absent.
#[test]
fn ac_m1_05_1_secret_service_set_replace_and_delete_on_headless_keyring() {
    run_isolated_test_with_keyring(
        "ac_m1_05_1_secret_service_set_replace_and_delete_on_headless_keyring",
        "KESTIC_M1_S05_KEYRING_INNER",
        |_root| {
            let store: &dyn SecretStore = &isolated_secret_store();
            let dest_id = DestinationId::parse("nasprod2").expect("dest id");
            let initial = SecretValue::from_str_secret(strong_password());
            let updated = SecretValue::from_str_secret(strong_password());

            store
                .set_secret(&dest_id, &SecretKind::Repo, &initial)
                .expect("write secret to headless keyring");
            assert_eq!(
                store
                    .get_secret(&dest_id, &SecretKind::Repo)
                    .expect("read secret"),
                Some(initial),
                "(a) the written secret reads back identically"
            );

            store
                .set_secret(&dest_id, &SecretKind::Repo, &updated)
                .expect("replace secret");
            assert_eq!(
                store
                    .get_secret(&dest_id, &SecretKind::Repo)
                    .expect("read replaced secret"),
                Some(updated),
                "(b) a second write replaces the value"
            );

            store
                .delete_secret(&dest_id, &SecretKind::Repo)
                .expect("delete secret");
            assert_eq!(
                store
                    .get_secret(&dest_id, &SecretKind::Repo)
                    .expect("read deleted secret"),
                None,
                "(c) a deleted secret reads as absent"
            );
        },
    );
}

/// AC-M1-05-1 (FR-08) under parallel load: many short-lived Secret Service connections at once.
/// (a) Every read returns the stored password and (b) every availability check succeeds.
#[test]
fn ac_m1_05_1_parallel_short_lived_clients_keep_the_keyring_serving() {
    run_isolated_test_with_keyring(
        "ac_m1_05_1_parallel_short_lived_clients_keep_the_keyring_serving",
        "KESTIC_M1_S05_PARALLEL_INNER",
        |_root| {
            const CLIENTS: usize = 16;
            const ROUNDS: usize = 100;
            let store = isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xa").expect("dest id");
            let password = SecretValue::from_str_secret(strong_password());
            store
                .set_secret(&dest_id, &SecretKind::Repo, &password)
                .expect("write secret to headless keyring");

            let first_error: Mutex<Option<String>> = Mutex::new(None);
            let record = |error: String| {
                first_error
                    .lock()
                    .expect("first error lock")
                    .get_or_insert(error);
            };
            let (reads_ok, checks_ok) = std::thread::scope(|s| {
                let clients: Vec<_> = (0..CLIENTS)
                    .map(|_| {
                        s.spawn(|| {
                            let (mut reads, mut checks) = (0, 0);
                            for _ in 0..ROUNDS {
                                match store.check_availability() {
                                    Ok(()) => checks += 1,
                                    Err(e) => record(format!("check_availability: {e}")),
                                }
                                match store.get_secret(&dest_id, &SecretKind::Repo) {
                                    Ok(read) if read.as_ref() == Some(&password) => reads += 1,
                                    Ok(_) => record("get_secret: wrong or missing value".into()),
                                    Err(e) => record(format!("get_secret: {e}")),
                                }
                            }
                            (reads, checks)
                        })
                    })
                    .collect();
                clients
                    .into_iter()
                    .map(|c| c.join().expect("client thread"))
                    .fold((0, 0), |(r, c), (reads, checks)| (r + reads, c + checks))
            });

            let first_error = first_error.into_inner().expect("first error lock");
            assert_eq!(
                reads_ok,
                CLIENTS * ROUNDS,
                "(a) every parallel read returns the stored password; first error: {first_error:?}"
            );
            assert_eq!(
                checks_ok,
                CLIENTS * ROUNDS,
                "(b) every parallel availability check succeeds; first error: {first_error:?}"
            );
        },
    );
}

/// AC-M1-05-1 (FR-08, Q5): the file backend (a) stores a secret that reads back identically,
/// (b) keeps the secret file at mode 0600 and (c) reads a deleted secret as absent.
#[test]
fn ac_m1_05_1_file_backend_roundtrips_with_mode_0600() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store_path = temp.path().join("secrets.hex");
    let store = FileSecretStore::new(&store_path);
    let dest_id = DestinationId::parse("s3archiv").expect("dest id");
    let secret = SecretValue::from_str_secret(strong_password());

    store
        .set_secret(&dest_id, &SecretKind::S3SecretKey, &secret)
        .expect("write fallback secret");

    assert_eq!(
        store
            .get_secret(&dest_id, &SecretKind::S3SecretKey)
            .expect("read fallback secret"),
        Some(secret),
        "(a) the written secret reads back identically"
    );
    let mode = fs::metadata(&store_path)
        .expect("stat secret file")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "(b) the secret file must be 0600");

    store
        .delete_secret(&dest_id, &SecretKind::S3SecretKey)
        .expect("delete fallback secret");
    assert_eq!(
        store
            .get_secret(&dest_id, &SecretKind::S3SecretKey)
            .expect("read deleted fallback secret"),
        None,
        "(c) a deleted secret reads as absent"
    );
}

struct FakeLockedSecretService;

#[interface(name = "org.freedesktop.Secret.Service")]
impl FakeLockedSecretService {
    #[zbus(name = "OpenSession")]
    fn open_session(
        &self,
        _algorithm: &str,
        _input: OwnedVariant,
    ) -> (OwnedVariant, OwnedObjectPath) {
        (
            OwnedVariant::from(zbus::Str::from("")),
            OwnedObjectPath::try_from("/org/freedesktop/secrets/session/s1").expect("path"),
        )
    }

    #[zbus(name = "ReadAlias")]
    fn read_alias(&self, _name: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/org/freedesktop/secrets/collection/locked").expect("path")
    }

    #[zbus(name = "Unlock")]
    fn unlock(&self, _objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        (
            Vec::new(),
            OwnedObjectPath::try_from("/org/freedesktop/secrets/prompt/p1").expect("prompt"),
        )
    }

    #[zbus(name = "SearchItems")]
    fn search_items(
        &self,
        _attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        (Vec::new(), Vec::new())
    }
}

struct FakeLockedCollection {
    locked: Arc<AtomicBool>,
}

#[interface(name = "org.freedesktop.Secret.Collection")]
impl FakeLockedCollection {
    #[zbus(property, name = "Locked")]
    fn locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }
}

struct FakeSecretSession;

#[interface(name = "org.freedesktop.Secret.Session")]
impl FakeSecretSession {
    #[zbus(name = "Close")]
    fn close(&self) {}
}

struct FakeSecretPrompt {
    locked: Arc<AtomicBool>,
    dismiss: Arc<AtomicBool>,
}

#[interface(name = "org.freedesktop.Secret.Prompt")]
impl FakeSecretPrompt {
    #[zbus(name = "Prompt")]
    async fn prompt(
        &self,
        _window_id: &str,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) {
        let dismissed = self.dismiss.load(Ordering::SeqCst);
        if !dismissed {
            self.locked.store(false, Ordering::SeqCst);
        }
        let result: OwnedVariant = zbus::Variant::from(vec![
            OwnedObjectPath::try_from("/org/freedesktop/secrets/collection/locked").expect("path"),
        ])
        .try_into()
        .expect("owned variant");
        let _ = Self::completed(&emitter, dismissed, result).await;
    }

    #[zbus(signal, name = "Completed")]
    async fn completed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        dismissed: bool,
        result: OwnedVariant,
    ) -> zbus::Result<()>;
}

/// AC-M1-05-1 (FR-08, ADR-0004): a locked Secret Service collection that needs a prompt (a) fails
/// `check_availability` and (b) fails `set_secret` with `LockedOrPromptRequired` instead of
/// hanging; (c) a dismissed unlock prompt keeps it locked; (d) an accepted prompt unlocks it.
#[test]
fn ac_m1_05_1_locked_collection_reports_prompt_required_until_the_prompt_is_accepted() {
    run_isolated_test_with_keyring(
        "ac_m1_05_1_locked_collection_reports_prompt_required_until_the_prompt_is_accepted",
        "KESTIC_M1_S05_LOCKED_INNER",
        |_root| {
            let locked = Arc::new(AtomicBool::new(true));
            let dismiss = Arc::new(AtomicBool::new(true));
            let _conn = block_on(async {
                zbus::connection::Builder::session()
                    .name("net.daester.Kestic.FakeLockedSecrets")
                    .serve_at("/org/freedesktop/secrets", FakeLockedSecretService)
                    .serve_at(
                        "/org/freedesktop/secrets/collection/locked",
                        FakeLockedCollection {
                            locked: Arc::clone(&locked),
                        },
                    )
                    .serve_at("/org/freedesktop/secrets/session/s1", FakeSecretSession)
                    .serve_at(
                        "/org/freedesktop/secrets/prompt/p1",
                        FakeSecretPrompt {
                            locked: Arc::clone(&locked),
                            dismiss: Arc::clone(&dismiss),
                        },
                    )
                    .build()
                    .await
                    .expect("build fake locked secret service")
            });
            let store = SecretServiceStore::new("net.daester.Kestic.FakeLockedSecrets", "default");

            let avail_err = store
                .check_availability()
                .expect_err("locked collection must fail check_availability");
            assert!(
                matches!(avail_err, SecretError::LockedOrPromptRequired(_)),
                "(a) expected LockedOrPromptRequired from check_availability, got {avail_err:?}"
            );

            let set_err = store
                .set_secret(
                    &DestinationId::parse("nasdest2").expect("dest id"),
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect_err("locked collection must reject the write");
            assert!(
                matches!(set_err, SecretError::LockedOrPromptRequired(_)),
                "(b) expected LockedOrPromptRequired from set_secret, got {set_err:?}"
            );

            let cancel_err = store
                .unlock_interactive()
                .expect_err("dismissed prompt must stay locked");
            assert!(
                matches!(cancel_err, SecretError::LockedOrPromptRequired(_)),
                "(c) expected LockedOrPromptRequired after dismissing, got {cancel_err:?}"
            );

            dismiss.store(false, Ordering::SeqCst);
            store
                .unlock_interactive()
                .expect("(d) accepted prompt must unlock the collection");
            store
                .check_availability()
                .expect("(d) check_availability must succeed after the unlock");
        },
    );
}

/// AC-M7-528-4 (b): typed `SecretStore` keys preserve exact Secret Service D-Bus attributes
/// across all five `SecretKind` variants, and `kestic secret get` preserves its exit codes.
#[test]
fn ac_m7_528_4_b_secret_service_attributes_and_cli_exit_codes() {
    run_isolated_test_with_keyring(
        "ac_m7_528_4_b_secret_service_attributes_and_cli_exit_codes",
        "KESTIC_M7_528_4B_INNER",
        |_root| {
            let store = isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xb").expect("dest id");
            let kinds = [
                (SecretKind::Repo, "repo"),
                (SecretKind::Rest, "rest"),
                (SecretKind::S3AccessKey, "s3_access_key"),
                (SecretKind::S3SecretKey, "s3_secret_key"),
                (
                    SecretKind::generic_env("B2_ACCOUNT_KEY").expect("valid generic env"),
                    "env_B2_ACCOUNT_KEY",
                ),
            ];
            let values: Vec<(SecretKind, &str, SecretValue)> = kinds
                .into_iter()
                .map(|(k, wire)| (k, wire, SecretValue::from_str_secret(strong_password())))
                .collect();

            for (kind, wire, val) in &values {
                store
                    .set_secret(&dest_id, kind, val)
                    .expect("store typed secret");
                assert_eq!(
                    store.get_secret(&dest_id, kind).expect("read typed secret"),
                    Some(val.clone()),
                    "(b) typed SecretServiceStore round-trip for {wire}"
                );
            }

            block_on(async {
                let conn = zbus::Connection::session().await.expect("session bus");
                let service = zbus::Proxy::new(
                    &conn,
                    "org.freedesktop.secrets",
                    "/org/freedesktop/secrets",
                    "org.freedesktop.Secret.Service",
                )
                .await
                .expect("secret service proxy");

                for (_, wire, _) in &values {
                    let mut attrs: HashMap<String, String> = HashMap::new();
                    attrs.insert("application".to_string(), "net.daester.Kestic".to_string());
                    attrs.insert("target_id".to_string(), dest_id.as_str().to_string());
                    attrs.insert("kind".to_string(), (*wire).to_string());
                    let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = service
                        .call("SearchItems", &(attrs,))
                        .await
                        .expect("SearchItems");
                    assert_eq!(
                        unlocked.len(),
                        1,
                        "(b) exact Secret Service item attributes for kind={wire} (locked={locked:?})"
                    );
                }
            });

            let repo_out = kestic_cmd(&["secret", "get", dest_id.as_str()])
                .output()
                .expect("run kestic secret get repo");
            assert_eq!(repo_out.status.code(), Some(0), "(b) repo exit 0");
            assert_eq!(
                repo_out.stdout,
                values[0].2.as_str().expect("utf8").as_bytes(),
                "(b) repo secret bytes"
            );

            let env_out = kestic_cmd(&["secret", "get", dest_id.as_str(), "env_B2_ACCOUNT_KEY"])
                .output()
                .expect("run kestic secret get env");
            assert_eq!(env_out.status.code(), Some(0), "(b) generic env exit 0");
            assert_eq!(
                env_out.stdout,
                values[4].2.as_str().expect("utf8").as_bytes(),
                "(b) generic env secret bytes"
            );

            for missing_id in ["zzzzzzzz", "not-a-valid-id"] {
                let out = kestic_cmd(&["secret", "get", missing_id])
                    .output()
                    .expect("run kestic secret get missing");
                assert_eq!(out.status.code(), Some(1));
                assert!(out.stdout.is_empty());
            }

            let bad_kind = kestic_cmd(&["secret", "get", dest_id.as_str(), "not_a_kind"])
                .output()
                .expect("run kestic secret get unknown kind");
            assert_eq!(bad_kind.status.code(), Some(2));
            assert!(bad_kind.stdout.is_empty());
        },
    );
}

/// AC-M6-11-3 (a), (b), (c): locked password store reports `SecretStoreLocked` on connection test
/// and kit actions, and `UnlockSecretStore` resumes them without restarting the daemon.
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
            let env =
                common::TempResticEnv::new(root, time::macros::datetime!(2026-12-01 10:00:00 UTC));
            let runtime = env.runtime(&resolved, store.as_ref());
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

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    secret_store: Some(store),
                    ..TestDaemonOpts::on_request("", "net.daester.KesticM6S11ConnKit", &restic_bin)
                },
            );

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

/// AC-M6-38-3: `AddDestination` and `UpdateDestination` in mode `"init"` with a refused new
/// password (a) fail with `Error.InvalidPassword`, (b) start no restic, and (c) change nothing in
/// the password store or `config.toml`; existing-password calls accept edge-whitespace inputs.
#[test]
fn ac_m6_38_3_dbus_refuses_password() {
    run_isolated_test(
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
            assert_eq!(
                stored_password(&saved),
                saved_password,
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

            let revision = destination_revision(client, &saved);
            let upd = client
                .update_destination(&saved, "connect", &wrong_ws, &none, false, &revision)
                .expect("UpdateDestination connect accepts existing password parameter");
            assert_eq!(upd.outcome, DestinationUpdateOutcome::Saved);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-38-3 + AC-M6-06-11: `UpdateDestinationPassword` accepts an existing edge-whitespace
/// password (`password_via_env` becomes `true`), keeps operations working, and clears
/// `password_via_env` back to `false` when updated to a normal password.
#[test]
fn ac_m6_38_3_update_destination_password_toggles_password_via_env() {
    run_isolated_test(
        "ac_m6_38_3_update_destination_password_toggles_password_via_env",
        "KESTIC_M6_38_3_TOGGLE_INNER",
        |root| {
            let rig = rig(root, "S38P3T");
            let client = &rig.daemon.client;
            let work = root.join("keywork");
            let repo_dir = work.join("repo");
            let src_dir = work.join("src");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("note.txt"), b"hello-s38").expect("write src");

            let edge_pw = format!(" {} ", strong_password());
            let normal_pw = strong_password();
            init_repo_with_primary_and_secondary_key(
                &rig.variant.bin,
                &repo_dir,
                &work.join("cache"),
                &edge_pw,
                &normal_pw,
            );

            let dest = Destination::new("Vault", DestinationKind::Local { path: repo_dir })
                .expect("destination");
            let none = BackendSecrets::default();
            let dest_id = client
                .add_destination(&dest, "connect", &normal_pw, &none)
                .expect("AddDestination connect with normal_pw");
            let mut backup = Backup::new(
                "Docs",
                Source::folder(src_dir),
                DestinationId::parse(&dest_id).expect("dest id"),
            )
            .expect("backup");
            backup.retention = RetentionPolicy::default();
            let backup_id_str = client.add_backup(&backup).expect("AddBackup");
            let backup_id = kestic_core::model::BackupId::parse(&backup_id_str).expect("backup id");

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
                    .map(Run::status),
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
                    .map(Run::status),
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
    run_isolated_test(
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
                    .map(Run::status),
                Some(RunStatus::Ok)
            );

            let ws_only = "   ";
            let repo2 = work.join("repo-ws-only");
            let normal2 = strong_password();
            init_repo_with_primary_and_secondary_key(
                &rig.variant.bin,
                &repo2,
                &work.join("cache2"),
                ws_only,
                &normal2,
            );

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
/// check existed) (a) loads after a restart of the daemon and its backup runs as before.
#[test]
fn ac_m6_38_4_dbus_stored_edge_space_loads_and_runs() {
    run_isolated_test_with_keyring(
        "ac_m6_38_4_dbus_stored_edge_space_loads_and_runs",
        "KESTIC_M6_38_4_INNER",
        |root| {
            let first = rig(root, "S38P4");
            let fx = first.add_backup("Docs", |_| {});
            let padded = format!(" {} ", fx.password);
            isolated_secret_store()
                .set_secret(
                    &fx.dest.id,
                    &SecretKind::Repo,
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
                    .is_some_and(|r| r.status() != RunStatus::Running)
            });
            assert_eq!(
                backup_summary(&state, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .map(Run::status),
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
