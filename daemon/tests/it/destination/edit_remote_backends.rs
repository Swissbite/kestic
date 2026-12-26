// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Editing remote destination connections (SFTP, S3, Generic) and secret rollback on failed
//! config writes (`AC-M5-01-6`, `AC-M5-01-8`, `AC-M5-02-5`, `AC-M5-03-6`, `AC-M5-09-2`).

use crate::common;

use common::daemon_rig::{TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fixtures::{SftpDaemonRig, trust_sftp_host_key};
use common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
};
use common::restic_spy::ResticWrapper;
use common::revision::UpdateNow;
use common::state_wait::assert_dbus_error_name;
use common::{isolated_secret_store, run_isolated_test, run_isolated_test_with_keyring};
use kestic_core::destination::generic::EnvVar;
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_i18n::codes::{ConnectionTestCode, DestinationUpdateOutcome};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{s3_key, strong_password};
use kestic_test_support::repo_template::{copy_template_repo, copy_template_repo_with_passwords};
use kestic_test_support::s3_server::{S3ServerGuard, rclone_binary};
use kestic_test_support::tools::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn init_repo(bin: &Path, dir: &Path, password: &str) {
    let out = Command::new(bin)
        .args(["-r", &dir.to_string_lossy(), "--no-cache", "init"])
        .env("RESTIC_PASSWORD", password)
        .env_remove("RESTIC_PASSWORD_COMMAND")
        .output()
        .expect("run restic init");
    assert!(
        out.status.success(),
        "restic init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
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

fn spawn(root: &Path, variant: &ResticVariant, base: &str) -> (TestDaemon, ResticWrapper, String) {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let wrapper = ResticWrapper::create(&root.join(&sub).join("wrapper"), &variant.bin);
    let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &wrapper.path));
    (daemon, wrapper, sub)
}

impl SftpDaemonRig {
    fn kind(&self, host: &str, repo: &str) -> DestinationKind {
        DestinationKind::Sftp {
            host: host.to_string(),
            port: self.server.port,
            user: self.server.user.clone(),
            path: self.dir.join(repo).to_string_lossy().into_owned(),
        }
    }

    fn trust(&self, dest: &Destination) {
        trust_sftp_host_key(&self.daemon.client, dest, "connect");
    }

    fn add(&self, variant: &ResticVariant, repo: &str) -> (Destination, String) {
        self.add_at(variant, "127.0.0.1", repo)
    }

    fn add_at(&self, variant: &ResticVariant, host: &str, repo: &str) -> (Destination, String) {
        let created = copy_template_repo(&variant.bin, &self.dir.join(repo));
        let dest = Destination::new(format!("Server {repo}"), self.kind(host, repo)).expect("SFTP");
        self.trust(&dest);
        self.daemon
            .client
            .add_destination(&dest, "connect", &created.password, &none())
            .expect("AddDestination");
        (dest, created.password)
    }
}

/// AC-M5-09-2 (FR-56, P42, P24): changing SFTP host asks for the new host key first, trusts it,
/// checks repository ID, and removes the old host's line when no destination uses it.
#[test]
fn ac_m5_09_2_sftp_new_host_asks_for_host_key_then_saves() {
    run_isolated_test(
        "ac_m5_09_2_sftp_new_host_asks_for_host_key_then_saves",
        "KESTIC_M5_09_092_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = SftpDaemonRig::start(root, &variant, "M5E092");
                let client = &rig.daemon.client;
                let (dest, _) = rig.add(&variant, "repo");
                let mut edited = dest.clone();
                edited.kind = rig.kind("localhost", "repo");
                let before = config_bytes(&rig.daemon);

                let tested = client
                    .test_destination_connection(&edited, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::UnknownHostKey));
                let err = client
                    .update_destination_now(&edited, "connect", "", &none(), true)
                    .expect_err("(a) UpdateDestination before the key is trusted");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.HostKeyUnknown");
                assert_eq!(config_bytes(&rig.daemon), before, "(a) nothing saved");
                client
                    .trust_host_key(&tested.host_key.expect("host key").host_key_id)
                    .expect("TrustHostKey");

                let tested = client
                    .test_destination_connection(&edited, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(b) same repository: {tested:?}");

                let result = client
                    .update_destination_now(&edited, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(c)");
                assert_eq!(saved(&rig.daemon, &dest).kind, edited.kind, "(c) new host");

                let known = fs::read_to_string(
                    KnownHostsPaths::from_env()
                        .expect("known_hosts paths")
                        .kestic,
                )
                .expect("Kestic's known_hosts");
                assert!(!known.contains(&rig.server.known_hosts_name()));
                assert!(known.contains(&format!("[localhost]:{}", rig.server.port)));
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-8 (a): removing the only saved destination on a server while an `UpdateDestination`
/// moving another destination to that server is running keeps the `known_hosts` line.
#[test]
fn ac_m5_01_8_line_stays_for_a_destination_moved_meanwhile() {
    run_isolated_test(
        "ac_m5_01_8_line_stays_for_a_destination_moved_meanwhile",
        "KESTIC_M5_09_018_MOVE_INNER",
        |root| {
            let variant = latest_variant();
            let rig = SftpDaemonRig::start(root, &variant, "M5E018");
            let (moving, password) = rig.add_at(&variant, "127.0.0.1", "a");
            let (other, _) = rig.add_at(&variant, "localhost", "b");
            let kestic = KnownHostsPaths::from_env().expect("paths").kestic;
            let localhost_line = || {
                fs::read_to_string(&kestic)
                    .unwrap_or_default()
                    .lines()
                    .any(|l| l.starts_with(&format!("[localhost]:{} ", rig.server.port)))
            };
            assert!(localhost_line(), "the trusted line of localhost");
            let mut moved = moving;
            moved.kind = rig.kind("localhost", "a");
            let cats_before = rig.wrapper.of('S', "cat").len();
            rig.wrapper.hold("cat");
            let client = rig.daemon.client.clone();
            let updating = std::thread::spawn(move || {
                client.update_destination_now(&moved, "connect", &password, &none(), true)
            });
            rig.wrapper
                .wait_for('S', "cat", cats_before + 1, Duration::from_secs(30));

            rig.daemon
                .client
                .remove_destination(other.id.as_str())
                .expect("RemoveDestination");
            rig.wrapper.release("cat");
            let result = updating
                .join()
                .expect("UpdateDestination thread")
                .expect("UpdateDestination");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "moved");
            assert!(localhost_line(), "(a) line stays for moved destination");
            rig.daemon.stop();
        },
    );
}

/// AC-M5-01-6 (FR-56, U18): SFTP path change runs connection test and repository-ID check before
/// saving; failures keep config unchanged.
#[test]
fn ac_m5_01_6_sftp_path_change_is_checked_before_saving() {
    run_isolated_test(
        "ac_m5_01_6_sftp_path_change_is_checked_before_saving",
        "KESTIC_M5_09_016_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let rig = SftpDaemonRig::start(root, &variant, "M5E016");
                let client = &rig.daemon.client;
                let (dest, password) = rig.add(&variant, "repo");
                let before = config_bytes(&rig.daemon);

                fs::create_dir_all(rig.dir.join("empty")).expect("mkdir");
                let mut empty = dest.clone();
                empty.kind = rig.kind("127.0.0.1", "empty");
                let tested = client
                    .test_destination_connection(&empty, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::RepositoryMissing)
                );
                let err = client
                    .update_destination_now(&empty, "connect", "", &none(), true)
                    .expect_err("(c) UpdateDestination fails");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
                assert!(err.to_string().contains("repository missing"));
                assert_eq!(config_bytes(&rig.daemon), before, "(c) config unchanged");

                let other_password =
                    copy_template_repo(&variant.bin, &rig.dir.join("other")).password;
                assert!(!other_password.is_empty());
                let mut other = dest.clone();
                other.kind = rig.kind("127.0.0.1", "other");
                let tested = client
                    .test_destination_connection(&other, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::WrongPassword));
                let err = client
                    .update_destination_now(&other, "connect", "", &none(), true)
                    .expect_err("(c) UpdateDestination fails");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.WrongPassword");
                assert_eq!(config_bytes(&rig.daemon), before, "(c) config unchanged");

                init_repo(&variant.bin, &rig.dir.join("own-init"), &password);
                let mut own_init = dest.clone();
                own_init.kind = rig.kind("127.0.0.1", "own-init");
                assert_other_repository(&rig.daemon, &own_init, &before, "(a), (c)");

                copy_dir(&rig.dir.join("repo"), &rig.dir.join("moved"));
                let mut moved = dest.clone();
                moved.kind = rig.kind("127.0.0.1", "moved");
                let tested = client
                    .test_destination_connection(&moved, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(a) {tested:?}");
                let result = client
                    .update_destination_now(&moved, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(b)");
                assert_eq!(saved(&rig.daemon, &dest).kind, moved.kind, "(b) new path");
                rig.daemon.stop();
            }
        },
    );
}

fn s3_kind(endpoint: &str, bucket: &str) -> DestinationKind {
    DestinationKind::S3 {
        endpoint: endpoint.to_string(),
        bucket: bucket.to_string(),
        path: None,
        region: None,
    }
}

fn seed_s3_for_edit(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
) -> (
    TestDaemon,
    ResticWrapper,
    S3ServerGuard,
    Destination,
    String,
) {
    let (daemon, wrapper, sub) = spawn(root, variant, base);
    let mut server = S3ServerGuard::start(&root.join(&sub).join("s3-data"), "one");
    let keys = BackendSecrets::s3(&server.access_key, &server.secret_key);
    let dest = Destination::new("Cloud", s3_kind(&server.endpoint, "one")).expect("S3 destination");
    let tpl = copy_template_repo_with_passwords(
        &variant.bin,
        &server.bucket_dir("one"),
        &strong_password(),
        None,
    );
    let password = tpl.password;
    daemon
        .client
        .add_destination(&dest, "connect", &password, &keys)
        .expect("AddDestination");
    copy_dir(&server.bucket_dir("one"), &server.bucket_dir("two"));
    init_repo(&variant.bin, &server.bucket_dir("three"), &password);
    server.stop();
    let server = server.restart();
    (daemon, wrapper, server, dest, password)
}

/// AC-M5-02-5 (FR-56, U18) (a), (b), (d): S3 bucket/endpoint change checks repository ID, refuses
/// wrong keys, never leaks saved keys to another endpoint, and saves same-repo bucket changes.
#[test]
fn ac_m5_02_5_s3_change_checks_keys_endpoint_and_repository_id() {
    run_isolated_test_with_keyring(
        "ac_m5_02_5_s3_change_checks_keys_endpoint_and_repository_id",
        "KESTIC_M5_09_025_CHK_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let (daemon, wrapper, server, dest, _) =
                    seed_s3_for_edit(root, &variant, "M5E025A");
                let client = &daemon.client;
                let store = isolated_secret_store();
                let stored_secret = || {
                    store
                        .get_secret(&dest.id, &SecretKind::S3SecretKey)
                        .expect("read Secret Service")
                        .map(|v| v.as_str().expect("utf-8").to_string())
                };

                let before = config_bytes(&daemon);
                let mut other_bucket = dest.clone();
                other_bucket.kind = s3_kind(&server.endpoint, "two");
                let wrong = BackendSecrets::s3(&server.access_key, &s3_key(40));
                let tested = client
                    .test_destination_connection(&other_bucket, "connect", "", &wrong)
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::AuthFailed));
                let err = client
                    .update_destination_now(&other_bucket, "connect", "", &wrong, true)
                    .expect_err("(d) UpdateDestination with a wrong key");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.AuthFailed");
                assert_eq!(config_bytes(&daemon), before, "(d) config unchanged");
                assert_eq!(
                    stored_secret().as_deref(),
                    Some(server.secret_key.as_str()),
                    "(d) saved key stays"
                );

                let other_endpoint = server.endpoint.replace("127.0.0.1", "localhost");
                assert_ne!(other_endpoint, server.endpoint);
                let mut moved = dest.clone();
                moved.kind = s3_kind(&other_endpoint, "one");
                let calls_before = wrapper.entries().len();
                let tested = client
                    .test_destination_connection(&moved, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::CredentialsRequired)
                );
                let err = client
                    .update_destination_now(&moved, "connect", "", &none(), true)
                    .expect_err("UpdateDestination without keys for a new endpoint");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
                assert_eq!(wrapper.entries().len(), calls_before);

                let mut own_init = dest.clone();
                own_init.kind = s3_kind(&server.endpoint, "three");
                assert_other_repository(&daemon, &own_init, &before, "(a)");

                let tested = client
                    .test_destination_connection(&other_bucket, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(a) {tested:?}");
                let result = client
                    .update_destination_now(&other_bucket, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(b)");
                assert_eq!(saved(&daemon, &dest).kind, other_bucket.kind);
                daemon.stop();
            }
        },
    );
}

/// AC-M5-02-5 (FR-56, U18) (c): S3 endpoint/key updates store entered keys in the Secret Service
/// only (never in `config.toml`), including when `verify_connection = false`.
#[test]
fn ac_m5_02_5_s3_change_updates_keys_in_secret_service_only() {
    run_isolated_test_with_keyring(
        "ac_m5_02_5_s3_change_updates_keys_in_secret_service_only",
        "KESTIC_M5_09_025_SEC_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, _wrapper, server, dest, _) = seed_s3_for_edit(root, &variant, "M5E025B");
            let client = &daemon.client;
            let keys = BackendSecrets::s3(&server.access_key, &server.secret_key);
            let wrong = BackendSecrets::s3(&server.access_key, &s3_key(40));
            let store = isolated_secret_store();
            let stored = |kind: &SecretKind| {
                store
                    .get_secret(&dest.id, kind)
                    .expect("read Secret Service")
                    .map(|v| v.as_str().expect("utf-8").to_string())
            };

            let sub = variant.sub("M5E025B");
            let mut server2 = S3ServerGuard::start(&root.join(&sub).join("s3-data-2"), "one");
            let _ = fs::remove_dir_all(server2.bucket_dir("one"));
            copy_dir(&server.bucket_dir("one"), &server2.bucket_dir("one"));
            server2.stop();
            let server2 = server2.restart();
            assert_ne!(server2.access_key, server.access_key);
            assert_ne!(server2.secret_key, server.secret_key);
            let keys2 = BackendSecrets::s3(&server2.access_key, &server2.secret_key);
            let mut moved2 = dest.clone();
            moved2.kind = s3_kind(&server2.endpoint, "one");
            let result = client
                .update_destination_now(&moved2, "connect", "", &keys2, true)
                .expect("UpdateDestination with different keys");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(c)");
            let config_text = fs::read_to_string(&daemon.config_path).expect("config");
            assert!(
                !config_text.contains(&server2.secret_key)
                    && !config_text.contains(&server2.access_key),
                "(c) no key in config.toml"
            );
            assert_eq!(
                stored(&SecretKind::S3AccessKey).as_deref(),
                Some(server2.access_key.as_str())
            );
            assert_eq!(
                stored(&SecretKind::S3SecretKey).as_deref(),
                Some(server2.secret_key.as_str())
            );

            let other_endpoint = server.endpoint.replace("127.0.0.1", "localhost");
            let mut moved = dest.clone();
            moved.kind = s3_kind(&other_endpoint, "one");
            let result = client
                .update_destination_now(&moved, "connect", "", &keys, true)
                .expect("UpdateDestination with keys");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(c)");
            let config_text = fs::read_to_string(&daemon.config_path).expect("config");
            assert!(
                !config_text.contains(&server.secret_key)
                    && !config_text.contains(&server.access_key),
                "(c) no key in config.toml"
            );
            assert_eq!(
                stored(&SecretKind::S3AccessKey).as_deref(),
                Some(server.access_key.as_str())
            );

            store
                .set_secret(
                    &dest.id,
                    &SecretKind::S3SecretKey,
                    &SecretValue::from_str_secret("stale-key"),
                )
                .expect("stale key");
            let err = client
                .update_destination_now(&moved, "connect", "", &wrong, false)
                .expect_err("wrong keys without verify_connection");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.AuthFailed");
            assert_eq!(
                stored(&SecretKind::S3SecretKey).as_deref(),
                Some("stale-key")
            );
            let result = client
                .update_destination_now(&moved, "connect", "", &keys, false)
                .expect("keys without verify_connection");
            assert_eq!(result.outcome, DestinationUpdateOutcome::Saved);
            assert_eq!(
                stored(&SecretKind::S3SecretKey).as_deref(),
                Some(server.secret_key.as_str())
            );
            daemon.stop();
        },
    );
}

fn spawn_generic(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
) -> (TestDaemon, ResticWrapper, PathBuf) {
    let sub = variant.sub(base);
    let dir = root.join(&sub);
    let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
    let rclone_dir = rclone_binary()
        .parent()
        .expect("rclone directory")
        .to_path_buf();
    let script = dir.join("restic-generic.sh");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\nPATH='{rclone}':\"$PATH\"\nexport PATH\nexec '{wrapper}' \"$@\"\n",
            rclone = rclone_dir.display(),
            wrapper = wrapper.path.display()
        ),
    );
    let bus = variant.bus_name(base);
    let mut opts = TestDaemonOpts::on_request(&sub, &bus, &script);
    opts.program_search_path = Some(rclone_dir.into_os_string());
    (spawn_test_daemon(root, opts), wrapper, dir)
}

fn generic_kind(repo: &Path, plain: &str) -> DestinationKind {
    DestinationKind::Generic {
        url: format!("rclone::local:{}", repo.display()),
        env: vec![
            EnvVar {
                name: "KESTIC_TEST_TOKEN".to_string(),
                secret: true,
                value: None,
            },
            EnvVar {
                name: "KESTIC_TEST_PLAIN".to_string(),
                secret: false,
                value: Some(plain.to_string()),
            },
        ],
    }
}

/// AC-M5-03-6 (FR-56, U18): generic destination change runs `restic cat config` (15 s) and
/// compares repository ID before saving; changing a plain variable requires re-entering secrets.
#[test]
fn ac_m5_03_6_generic_change_is_checked_before_saving() {
    run_isolated_test(
        "ac_m5_03_6_generic_change_is_checked_before_saving",
        "KESTIC_M5_09_036_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let (daemon, wrapper, dir) = spawn_generic(root, &variant, "M5E036");
                let client = &daemon.client;
                let token = strong_password();
                let secrets = BackendSecrets::env(&[("KESTIC_TEST_TOKEN", token.as_str())]);
                let dest = Destination::new("Cloud", generic_kind(&dir.join("repo"), "one"))
                    .expect("generic destination");
                let tpl = copy_template_repo(&variant.bin, &dir.join("repo"));
                let password = tpl.password;
                client
                    .add_destination(&dest, "connect", &password, &secrets)
                    .expect("AddDestination");
                let before = config_bytes(&daemon);

                copy_dir(&dir.join("repo"), &dir.join("moved"));
                let mut moved = dest.clone();
                moved.kind = generic_kind(&dir.join("moved"), "one");
                wrapper.hold("cat");
                let started = Instant::now();
                let tested = client
                    .test_destination_connection(&moved, "connect", "", &none())
                    .expect("TestDestinationConnection");
                wrapper.release("cat");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::NotResponding));
                let elapsed = started.elapsed();
                assert!(elapsed >= Duration::from_secs(15) && elapsed < Duration::from_secs(22));
                assert_eq!(config_bytes(&daemon), before);

                let mut plain_changed = dest.clone();
                plain_changed.kind = generic_kind(&dir.join("repo"), "two");
                let tested = client
                    .test_destination_connection(&plain_changed, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::CredentialsRequired)
                );

                let mut secret_url = dest.clone();
                secret_url.kind = DestinationKind::Generic {
                    url: "rclone::sftp,host=nas,pass=hunter2:backup".to_string(),
                    env: Vec::new(),
                };
                let tested = client
                    .test_destination_connection(&secret_url, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::SecretInUrl));

                init_repo(&variant.bin, &dir.join("own-init"), &password);
                let mut own_init = dest.clone();
                own_init.kind = generic_kind(&dir.join("own-init"), "one");
                assert_other_repository(&daemon, &own_init, &before, "(a)");

                let tested = client
                    .test_destination_connection(&moved, "connect", "", &none())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "(a) {tested:?}");
                let result = client
                    .update_destination_now(&moved, "connect", "", &none(), true)
                    .expect("UpdateDestination");
                assert_eq!(result.outcome, DestinationUpdateOutcome::Saved, "(b)");
                assert_eq!(saved(&daemon, &dest).kind, moved.kind, "(b) saved");
                assert_eq!(
                    isolated_secret_store()
                        .get_secret(
                            &dest.id,
                            &SecretKind::generic_env("KESTIC_TEST_TOKEN").expect("var"),
                        )
                        .expect("read")
                        .map(|v| v.as_str().expect("utf-8").to_string()),
                    Some(token)
                );
                daemon.stop();
            }
        },
    );
}

/// When `config.toml` cannot be written after secrets were updated, secrets roll back to their
/// previous values (or are removed if previously absent).
#[test]
fn m5_09_failed_config_write_restores_secrets() {
    run_isolated_test(
        "m5_09_failed_config_write_restores_secrets",
        "KESTIC_M5_09_CW_INNER",
        |root| {
            let variant = latest_variant();
            let (daemon, _wrapper, sub) = spawn(root, &variant, "M5ECW");
            let client = &daemon.client;
            let server = S3ServerGuard::start(&root.join(&sub).join("s3-data"), "one");
            let keys = BackendSecrets::s3(&server.access_key, &server.secret_key);
            let dest = Destination::new("Cloud", s3_kind(&server.endpoint, "one"))
                .expect("S3 destination");
            let tpl = copy_template_repo(&variant.bin, &server.bucket_dir("one"));
            client
                .add_destination(&dest, "connect", &tpl.password, &keys)
                .expect("AddDestination");
            let store = isolated_secret_store();
            store
                .delete_secret(&dest.id, &SecretKind::S3AccessKey)
                .expect("delete");
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::S3SecretKey,
                    &SecretValue::from_str_secret("old-secret-key"),
                )
                .expect("old value");
            let config_dir = daemon
                .config_path
                .parent()
                .expect("config dir")
                .to_path_buf();
            fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o555)).expect("chmod");
            let result = client.update_destination_now(&dest, "connect", "", &keys, true);
            fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o755)).expect("chmod");
            let err = result.expect_err("the config write failed");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.Internal");
            assert_eq!(
                store
                    .get_secret(&dest.id, &SecretKind::S3AccessKey)
                    .expect("read"),
                None
            );
            assert_eq!(
                store
                    .get_secret(&dest.id, &SecretKind::S3SecretKey)
                    .expect("read")
                    .map(|v| v.as_str().expect("utf-8").to_string()),
                Some("old-secret-key".to_string())
            );
            daemon.stop();
        },
    );
}
