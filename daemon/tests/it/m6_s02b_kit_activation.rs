// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S02b over D-Bus with real restic: the calls «Ziel hinzufügen» makes
//! when it finishes with the kit step (`AddDestination`, then `ActivateRecoveryKit` through
//! `KesticClient::activate_kit`) give a new and a connected repository a recovery key that opens
//! it, and the passphrase is stored and shown nowhere.

use crate::common;
use common::VersionDependent;

use common::m3::{M3DaemonOpts, restic_variants_all, restic_variants_latest, spawn_m3_daemon};
use common::{
    find_kestic_binary, isolated_secret_store, run_isolated_test, run_isolated_test_planted,
};
use kestic_core::destination::credentials::SECRET_KIND_REST;
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::provider::check_binary_version;
use kestic_core::restic::SECRET_KIND_REPO;
use kestic_core::restic::command_kinds::{
    CommandContext, CommandKind, shell_environment, show_command,
};
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::{BackendSecrets, KesticClient, KitActivation};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// `restic -r repo <args>` with `password` in a 0600 file that is removed afterwards.
fn restic(bin: &Path, repo: &Path, password: &str, args: &[&str], dir: &Path) -> Output {
    let file = dir.join("direct.pw");
    fs::write(&file, password).expect("password file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("mode");
    let out = Command::new(bin)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&file)
        .args(args)
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .output()
        .expect("run restic");
    fs::remove_file(&file).expect("remove password file");
    out
}

fn keys(bin: &Path, repo: &Path, password: &str, dir: &Path) -> KeyList {
    let out = restic(bin, repo, password, &["key", "list", "--json"], dir);
    assert!(out.status.success(), "key list with the saved password");
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list parses")
}

/// A local destination in `repo`, a folder that exists (the form only offers existing ones).
fn local(name: &str, repo: &Path) -> Destination {
    fs::create_dir_all(repo).expect("repository folder");
    Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("destination")
}

/// What «Ziel hinzufügen» does when it finishes: save the destination, then activate the kit.
fn finish_wizard(
    client: &KesticClient,
    dest: &Destination,
    mode: &str,
    password: &str,
    passphrase: &str,
) -> KitActivation {
    client
        .add_destination(dest, mode, password, &BackendSecrets::default())
        .expect("AddDestination");
    client.activate_kit(dest.id.as_str(), passphrase, "")
}

/// The recorded kit key of `dest`: it is listed, and it is not the key the saved password opens.
fn recorded_kit_id(config_path: &Path, dest: &Destination) -> Option<String> {
    let config = load_config(config_path).expect("config");
    config
        .destination(&dest.id)
        .expect("destination saved")
        .recovery_kit_key()
        .map(str::to_owned)
}

/// AC-M6-02-1 (a), (b): a new repository (`init`) finished with the kit step has two keys, and
/// the config holds the ID of the recovery key, which is not the key of the saved password.
#[test]
fn ac_m6_02_1_new_repository_gets_a_recovery_key() {
    run_isolated_test(
        "ac_m6_02_1_new_repository_gets_a_recovery_key",
        "KESTIC_M6_02B_NEW_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("M6B1");
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("M6B1"), &variant.bin),
                );
                let work = root.join(&sub);
                let repo = work.join("repo");
                let password = strong_password();
                let passphrase = new_kit_passphrase().expect("passphrase");
                let dest = local("New", &repo);
                let outcome = finish_wizard(&daemon.client, &dest, "init", &password, &passphrase);
                assert!(
                    matches!(outcome, KitActivation::Active),
                    "{label}: kit active: {outcome:?}"
                );
                let listed = keys(&variant.bin, &repo, &password, &work);
                assert_eq!(listed.entries().len(), 2, "(a) {label}: two keys");
                let kit_id = recorded_kit_id(&daemon.config_path, &dest);
                let kit_id = kit_id.expect("(b) recovery key ID in the config");
                let entry = listed.get(&kit_id);
                assert!(entry.is_some(), "(b) {label}: the recorded ID is listed");
                assert_ne!(
                    listed.current().id,
                    kit_id,
                    "(b) {label}: the recorded key is not the saved password's key"
                );
                daemon.stop();
            }
        },
    );
}

/// AC-M6-02-2 (a): an existing repository connected through «Ziel hinzufügen» gets a recovery
/// key by `key add`: one key more, its ID in the config.
#[test]
fn ac_m6_02_2_connected_repository_gets_a_recovery_key() {
    run_isolated_test(
        "ac_m6_02_2_connected_repository_gets_a_recovery_key",
        "KESTIC_M6_02B_CONNECT_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("M6B2");
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("M6B2"), &variant.bin),
                );
                let work = root.join(&sub);
                let repo = work.join("repo");
                let password = strong_password();
                let out = restic(&variant.bin, &repo, &password, &["init"], &work);
                assert!(out.status.success(), "{label}: init");
                let before = keys(&variant.bin, &repo, &password, &work);
                let passphrase = new_kit_passphrase().expect("passphrase");
                let dest = local("Existing", &repo);
                let outcome =
                    finish_wizard(&daemon.client, &dest, "connect", &password, &passphrase);
                assert!(
                    matches!(outcome, KitActivation::Active),
                    "{label}: kit active: {outcome:?}"
                );
                let after = keys(&variant.bin, &repo, &password, &work);
                let added = after.new_since(&before);
                assert_eq!(added.len(), 1, "(a) {label}: one key added");
                assert_eq!(
                    recorded_kit_id(&daemon.config_path, &dest).as_deref(),
                    Some(added[0].id.as_str()),
                    "(a) {label}: the added key is the recorded recovery key"
                );
                daemon.stop();
            }
        },
    );
}

/// AC-M6-02-3 (a): the passphrase of the kit opens the repository on its own: `restic snapshots`
/// with it in a password file exits 0.
#[test]
fn ac_m6_02_3_passphrase_opens_the_repository() {
    run_isolated_test(
        "ac_m6_02_3_passphrase_opens_the_repository",
        "KESTIC_M6_02B_OPENS_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let label = variant.label;
                let sub = variant.sub("M6B3");
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("M6B3"), &variant.bin),
                );
                let work = root.join(&sub);
                let repo = work.join("repo");
                let passphrase = new_kit_passphrase().expect("passphrase");
                let dest = local("Opens", &repo);
                let outcome = finish_wizard(
                    &daemon.client,
                    &dest,
                    "init",
                    &strong_password(),
                    &passphrase,
                );
                assert!(matches!(outcome, KitActivation::Active), "{label}: active");
                let out = restic(&variant.bin, &repo, &passphrase, &["snapshots"], &work);
                assert_eq!(out.status.code(), Some(0), "(a) {label}: snapshots exit 0");
                daemon.stop();
            }
        },
    );
}

/// Every regular file below `dir`, with links not followed.
fn files_below(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            files_below(&entry.path(), out);
        } else if kind.is_file() {
            out.push(entry.path());
        }
    }
}

/// Asserts that no file below `root` holds `secret`, also without its dashes.
fn assert_no_file_holds(root: &Path, secret: &str, what: &str) {
    let mut files = Vec::new();
    files_below(root, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("config.toml")),
        "{what}: the scan reaches the config"
    );
    let undashed = secret.replace('-', "");
    // The harness hands the planted passphrases to the test through this one file.
    for file in files.iter().filter(|f| !f.ends_with("planted-secrets")) {
        let bytes = fs::read(file).expect("read file");
        let text = String::from_utf8_lossy(&bytes);
        assert_no_secret(&text, secret, &format!("{what}: {}", file.display()));
        assert!(
            !text.contains(&undashed),
            "{what}: {} holds the passphrase without dashes",
            file.display()
        );
    }
}

/// AC-M6-02-4 (a), (b): after a kit was made, and after a kit whose `key add` failed, the
/// passphrase is in no file of the test's home, config, state, run history or runtime folder,
/// not in the daemon log (the test output, checked by the harness), not in the password store,
/// not in the D-Bus error, and not in any command or the shell environment shown for the
/// destination.
#[test]
fn ac_m6_02_4_passphrase_is_stored_nowhere() {
    run_isolated_test_planted(
        "ac_m6_02_4_passphrase_is_stored_nowhere",
        "KESTIC_M6_02B_NOWHERE_INNER",
        2,
        |root, planted| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M6B4");
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request(&sub, &variant.bus_name("M6B4"), &variant.bin),
            );
            let work = root.join(&sub);
            let (kit, failed_kit) = (&planted[0], &planted[1]);

            let password = strong_password();
            let repo = work.join("repo");
            let dest = local("Made", &repo);
            let outcome = finish_wizard(&daemon.client, &dest, "init", &password, kit);
            assert!(matches!(outcome, KitActivation::Active), "kit active");

            let other = work.join("other");
            let out = restic(&variant.bin, &other, &password, &["init"], &work);
            assert!(out.status.success(), "init of the second repository");
            fs::set_permissions(other.join("keys"), fs::Permissions::from_mode(0o555))
                .expect("read-only keys folder");
            let failing = local("Failing", &other);
            let outcome = finish_wizard(&daemon.client, &failing, "connect", &password, failed_kit);
            fs::set_permissions(other.join("keys"), fs::Permissions::from_mode(0o755))
                .expect("writable keys folder");
            let KitActivation::NotActive(err) = outcome else {
                panic!("a refused key add is not active: {outcome:?}");
            };
            assert_no_secret(&format!("{err:?} {err}"), failed_kit, "(a) the D-Bus error");

            let store = isolated_secret_store();
            for d in [&dest, &failing] {
                for kind in [SECRET_KIND_REPO, SECRET_KIND_REST] {
                    let stored = store.get_secret(d.id.as_str(), kind).expect("store read");
                    for secret in [kit, failed_kit] {
                        assert_ne!(
                            stored.as_ref().map(|v| v.as_bytes()),
                            Some(secret.as_bytes()),
                            "(a) the password store holds a kit passphrase"
                        );
                    }
                }
            }
            for secret in [kit, failed_kit] {
                assert_no_file_holds(root, secret, "(a) temp tree");
            }

            let config = load_config(&daemon.config_path).expect("config");
            let saved = config.destination(&dest.id).expect("destination");
            let resolved = check_binary_version(&variant.bin).expect("restic version");
            let kestic = find_kestic_binary();
            let state = work.join("state");
            let ctx = CommandContext {
                destination: saved,
                backup: None,
                resolved: &resolved,
                kestic_binary: &kestic,
                state_dir: &state,
            };
            let mut shown: Vec<String> = CommandKind::ALL
                .iter()
                .filter_map(|kind| show_command(*kind, &ctx).ok())
                .collect();
            assert!(
                shown.len() > 5,
                "(b) the commands of the destination are shown"
            );
            shown.push(shell_environment(saved, "# session"));
            for text in &shown {
                assert_no_secret(text, kit, "(b) a shown command");
            }
            daemon.stop();
        },
    );
}
