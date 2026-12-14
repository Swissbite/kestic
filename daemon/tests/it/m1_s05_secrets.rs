// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::common;

use common::{find_kestic_binary, run_isolated_test_with_keyring};
use kestic_core::model::DestinationId;
use kestic_core::secrets::{FileSecretStore, SecretError, SecretKind, SecretStore, SecretValue};
use kestic_daemon::secrets::SecretServiceStore;
use kestic_test_support::password::strong_password;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use zbus::{OwnedObjectPath, OwnedVariant, block_on, interface};

/// `kestic` command reading from the isolated test keyring over D-Bus.
fn kestic_cmd(args: &[&str]) -> Command {
    let mut cmd = Command::new(find_kestic_binary());
    cmd.args(args);
    cmd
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
            let restic_exe = common::restic_binaries_latest()
                .pop()
                .expect("latest restic")
                .1;
            let repo_dir = root.join("repo");
            let bin = find_kestic_binary();

            let store = common::isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xa").expect("dest id");
            let pw = SecretValue::from_str_secret(strong_password());
            store
                .set_secret(&dest_id, &SecretKind::Repo, &pw)
                .expect("set secret in isolated keyring");

            // AC-M1-05-2: `kestic secret get <ziel-id>` outputs exact password + Exit 0.
            let ok_out = kestic_cmd(&["secret", "get", dest_id.as_str()])
                .output()
                .expect("run kestic secret get");
            assert_eq!(ok_out.status.code(), Some(0));
            assert!(
                ok_out.stdout == pw.as_str().unwrap().as_bytes(),
                "kestic secret get printed a different value"
            );

            // AC-M1-05-2: Unknown `<ziel-id>` -> Exit 1, empty stdout.
            let miss_out = kestic_cmd(&["secret", "get", "zzzzzzzz"])
                .output()
                .expect("run kestic secret get missing");
            assert_eq!(miss_out.status.code(), Some(1));
            assert!(miss_out.stdout.is_empty());

            // AC-M1-05-3: Real restic init + snapshots via `RESTIC_PASSWORD_COMMAND`.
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
            let store: &dyn SecretStore = &common::isolated_secret_store();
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

/// AC-M1-05-1 (FR-08) under parallel load: many short-lived Secret Service connections at once,
/// as when several restic runs call `kestic secret get` (the same client) while the daemon checks
/// the password store. gnome-keyring aborts when a connection's `OpenSession` is handled before
/// the keyring has registered that connection; the race is statistical, so this load makes it
/// likely rather than certain. (a) Every read returns the stored password and (b) every
/// availability check succeeds.
#[test]
fn ac_m1_05_1_parallel_short_lived_clients_keep_the_keyring_serving() {
    run_isolated_test_with_keyring(
        "ac_m1_05_1_parallel_short_lived_clients_keep_the_keyring_serving",
        "KESTIC_M1_S05_PARALLEL_INNER",
        |_root| {
            const CLIENTS: usize = 16;
            const ROUNDS: usize = 100;
            let store = common::isolated_secret_store();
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

/// AC-M7-528-4 (b): typed `SecretStore` keys (`&DestinationId`, `&SecretKind`) preserve exact
/// Secret Service D-Bus attributes (`application`, `target_id`, `kind`) across all five
/// `SecretKind` variants, and `kestic secret get` preserves its documented exit codes (0 on hit,
/// 1 on missing/invalid destination ID with empty stdout, 2 on unknown secret kind).
#[test]
fn ac_m7_528_4_b_secret_service_attributes_and_cli_exit_codes() {
    run_isolated_test_with_keyring(
        "ac_m7_528_4_b_secret_service_attributes_and_cli_exit_codes",
        "KESTIC_M7_528_4B_INNER",
        |_root| {
            let store = common::isolated_secret_store();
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

            // Inspect raw `org.freedesktop.Secret.Service::SearchItems` attributes on the private bus.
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

            // `kestic secret get` exit code 0 for repo (default + explicit) and generic env kind.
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

            // Exit code 1 with empty stdout for unknown valid ID and non-Base32 ID.
            for missing_id in ["zzzzzzzz", "not-a-valid-id"] {
                let out = kestic_cmd(&["secret", "get", missing_id])
                    .output()
                    .expect("run kestic secret get missing");
                assert_eq!(
                    out.status.code(),
                    Some(1),
                    "(b) exit 1 for destination id {missing_id:?}"
                );
                assert!(
                    out.stdout.is_empty(),
                    "(b) empty stdout for destination id {missing_id:?}"
                );
            }

            // Exit code 2 with empty stdout for unknown secret kind.
            let bad_kind = kestic_cmd(&["secret", "get", dest_id.as_str(), "not_a_kind"])
                .output()
                .expect("run kestic secret get unknown kind");
            assert_eq!(
                bad_kind.status.code(),
                Some(2),
                "(b) exit 2 for unknown secret kind"
            );
            assert!(
                bad_kind.stdout.is_empty(),
                "(b) empty stdout for unknown secret kind"
            );
        },
    );
}
