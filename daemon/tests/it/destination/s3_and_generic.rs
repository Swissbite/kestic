// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M5-S02 («S3-compatible» against `rclone serve s3`) and M5-S03 (generic form with rclone /
//! cloud credentials) over D-Bus against an in-process daemon on an isolated session bus.

use crate::common;

use common::daemon_rig::{TestDaemon, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
};
use common::restic_spy::ResticWrapper;
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, UpdateNow, assert_dbus_error_name, backup_summary,
    dest_summary, wait_for_state,
};
use common::{isolated_secret_store, run_isolated_test, run_isolated_test_with_keyring};
use kestic_core::destination::DEFAULT_CONNECT_TIMEOUT;
use kestic_core::destination::generic::EnvVar;
use kestic_core::model::{Backup, BackupId, Destination, DestinationKind, RunStatus, Source};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH};
use kestic_i18n::codes::{BlockedReason, ConnectionNoteCode, ConnectionTestCode};
use kestic_i18n::messages::{UiText, connection_test_text};
use kestic_test_support::password::{s3_key, strong_password};
use kestic_test_support::s3_server::{S3ServerGuard, rclone_binary};
use kestic_test_support::tools::write_executable;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const BUCKET: &str = "kestic-backup";
const TOKEN_VAR: &str = "KESTIC_TEST_TOKEN";
const AZURE_NEEDS: &str = "AZURE_ACCOUNT_KEY, AZURE_ACCOUNT_SAS, AZURE_FORCE_CLI_CREDENTIAL=true";
const GS_NEEDS: &str = "GOOGLE_ACCESS_TOKEN, GOOGLE_APPLICATION_CREDENTIALS";

fn add_one_file_backup(
    daemon: &TestDaemon,
    root: &Path,
    sub: &str,
    dest_id: &kestic_core::model::DestinationId,
    content: &[u8],
) -> BackupId {
    let src = root.join(sub).join("src");
    fs::create_dir_all(&src).expect("mkdir src");
    fs::write(src.join("file.txt"), content).expect("write source");
    let backup = Backup::new("Documents", Source::folder(&src), dest_id.clone()).expect("backup");
    let backup_id = daemon.client.add_backup(&backup).expect("AddBackup");
    BackupId::parse(&backup_id).expect("backup id")
}

fn start_and_wait_backup(
    daemon: &TestDaemon,
    backup_id: &BackupId,
) -> kestic_daemon::dbus_api::DaemonStateDto {
    daemon
        .client
        .start_backup(backup_id.as_str())
        .expect("StartBackup");
    wait_for_state(
        &daemon.client,
        Duration::from_secs(60),
        "backup done",
        |s| {
            let b = backup_summary(s, backup_id);
            b.active_run.is_none() && b.last_run.is_some()
        },
    )
}

/// Daemon (real clock, runs on request) behind a restic wrapper, plus an S3 server.
struct S3Rig {
    daemon: TestDaemon,
    wrapper: ResticWrapper,
    server: S3ServerGuard,
    sub: String,
    bus: String,
}

fn start_s3_rig(root: &Path, variant: &ResticVariant, base: &str) -> S3Rig {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let wrapper = ResticWrapper::create(&root.join(&sub).join("wrapper"), &variant.bin);
    let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &wrapper.path));
    let server = S3ServerGuard::start(&root.join(&sub).join("s3-data"), BUCKET);
    S3Rig {
        daemon,
        wrapper,
        server,
        sub,
        bus,
    }
}

impl S3Rig {
    fn destination(&self, name: &str) -> Destination {
        Destination::new(
            name,
            DestinationKind::S3 {
                endpoint: self.server.endpoint.clone(),
                bucket: BUCKET.to_string(),
                path: None,
                region: None,
            },
        )
        .expect("S3 destination")
    }

    fn keys(&self) -> BackendSecrets {
        BackendSecrets::s3(&self.server.access_key, &self.server.secret_key)
    }

    fn bucket_dir(&self) -> PathBuf {
        self.server.bucket_dir(BUCKET)
    }

    fn add_destination_and_backup(&self, root: &Path) -> (Destination, BackupId) {
        let dest = self.destination("Cloud");
        self.daemon
            .client
            .add_destination(&dest, "init", &strong_password(), &self.keys())
            .expect("AddDestination");
        let backup_id = add_one_file_backup(&self.daemon, root, &self.sub, &dest.id, b"hello s3");
        (dest, backup_id)
    }
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |entries| entries.flatten().map(|e| e.path()).collect(),
    )
}

/// AC-M5-02-1 (FR-01): with `rclone serve s3`, entering endpoint, bucket, access key and secret
/// key and adding the destination (a) runs `init` successfully, and (b) a following backup creates
/// a snapshot in the bucket.
#[test]
fn ac_m5_02_1_s3_destination_is_initialised_and_backup_creates_snapshot_in_bucket() {
    run_isolated_test(
        "ac_m5_02_1_s3_destination_is_initialised_and_backup_creates_snapshot_in_bucket",
        "KESTIC_M5_02_1_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_s3_rig(root, &variant, "M5S3A");
                let dest = rig.destination("Cloud");
                let client = &rig.daemon.client;

                let tested = client
                    .test_destination_connection(&dest, "init", &strong_password(), &rig.keys())
                    .expect("TestDestinationConnection");
                assert!(
                    tested.ok,
                    "{}: connection test failed: {tested:?}",
                    variant.label
                );
                client
                    .add_destination(&dest, "init", &strong_password(), &rig.keys())
                    .expect("AddDestination");
                assert!(
                    rig.bucket_dir().join("config").is_file(),
                    "{}: (a) no repository config in the bucket: {:?}",
                    variant.label,
                    files_in(&rig.bucket_dir())
                );

                let backup_id =
                    add_one_file_backup(&rig.daemon, root, &rig.sub, &dest.id, b"hello s3");
                let state = start_and_wait_backup(&rig.daemon, &backup_id);
                let last = backup_summary(&state, &backup_id)
                    .last_run
                    .clone()
                    .expect("last run");
                assert_eq!(
                    last.status(),
                    RunStatus::Ok,
                    "{}: run {last:?}",
                    variant.label
                );
                assert_eq!(
                    files_in(&rig.bucket_dir().join("snapshots")).len(),
                    1,
                    "{}: (b) exactly one snapshot in the bucket",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-02-2 (FR-01, FR-08): for the S3 destination, `config.toml` (a) contains endpoint and
/// bucket, (b) contains neither the access key nor the secret key, (c) both keys are in the
/// Secret Service, and (d) no restic call has a key in its arguments.
#[test]
fn ac_m5_02_2_keys_only_in_secret_service_and_never_in_restic_arguments() {
    run_isolated_test_with_keyring(
        "ac_m5_02_2_keys_only_in_secret_service_and_never_in_restic_arguments",
        "KESTIC_M5_02_2_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_s3_rig(root, &variant, "M5S3B");
                let (dest, backup_id) = rig.add_destination_and_backup(root);
                let state = start_and_wait_backup(&rig.daemon, &backup_id);
                let config = fs::read_to_string(&rig.daemon.config_path).expect("read config.toml");

                assert!(
                    config.contains(&format!("endpoint = \"{}\"", rig.server.endpoint)),
                    "(a) endpoint missing in config"
                );
                assert!(
                    config.contains(&format!("bucket = \"{BUCKET}\"")),
                    "(a) bucket missing in config"
                );
                assert!(
                    !config.contains(&rig.server.access_key),
                    "(b) access key in config.toml"
                );
                assert!(
                    !config.contains(&rig.server.secret_key),
                    "(b) secret key in config.toml"
                );

                let store = isolated_secret_store();
                let stored = |kind: &SecretKind| {
                    store
                        .get_secret(&dest.id, kind)
                        .expect("read Secret Service")
                        .map(|v| v.as_str().expect("utf-8").to_string())
                };
                assert!(
                    stored(&SecretKind::S3AccessKey).as_deref()
                        == Some(rig.server.access_key.as_str()),
                    "(c) access key in the Secret Service"
                );
                assert!(
                    stored(&SecretKind::S3SecretKey).as_deref()
                        == Some(rig.server.secret_key.as_str()),
                    "(c) secret key in the Secret Service"
                );
                assert_eq!(
                    backup_summary(&state, &backup_id)
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::status),
                    Some(RunStatus::Ok),
                    "(d) the backup reached the bucket"
                );
                let calls = fs::read_to_string(&rig.wrapper.log).expect("read wrapper log");
                assert!(calls.contains(" backup "), "(d) the wrapper saw the backup");
                assert!(
                    !calls.contains(&rig.server.access_key),
                    "(d) access key in restic arguments"
                );
                assert!(
                    !calls.contains(&rig.server.secret_key),
                    "(d) secret key in restic arguments"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-02-3 (FR-01): with a wrong secret key, the connection test (a) fails with a message
/// that tells what to do and does not wait for restic's retries, and (b) no destination is created.
#[test]
fn ac_m5_02_3_wrong_secret_key_fails_with_action_and_creates_nothing() {
    run_isolated_test(
        "ac_m5_02_3_wrong_secret_key_fails_with_action_and_creates_nothing",
        "KESTIC_M5_02_3_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig = start_s3_rig(root, &variant, "M5S3C");
                let dest = rig.destination("Cloud");
                let wrong = BackendSecrets::s3(&rig.server.access_key, &s3_key(40));
                let client = &rig.daemon.client;
                let config_before = fs::read(&rig.daemon.config_path).ok();

                let password = strong_password();
                for (mode, repo_password) in [
                    ("init", password.as_str()),
                    ("connect", password.as_str()),
                    ("connect", ""),
                ] {
                    let started = Instant::now();
                    let tested = client
                        .test_destination_connection(&dest, mode, repo_password, &wrong)
                        .expect("TestDestinationConnection");
                    assert_eq!(
                        tested.error_kind,
                        Some(ConnectionTestCode::AuthFailed),
                        "(a) {mode}: {tested:?}"
                    );
                    assert!(
                        started.elapsed() < Duration::from_secs(15),
                        "(a) {mode}: the test waited {:?} for restic's retries",
                        started.elapsed()
                    );
                    let text =
                        match connection_test_text(tested.ok, tested.error_kind, &tested.detail) {
                            UiText::Message(m) => m.english(),
                            UiText::Raw(raw) => raw,
                        };
                    assert_eq!(
                        text,
                        "The destination rejected the login. Check the access data and test again.",
                        "(a) {mode}: message with what to do"
                    );
                }

                let err = client
                    .add_destination(&dest, "init", &strong_password(), &wrong)
                    .expect_err("AddDestination with a wrong secret key");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.AuthFailed");
                assert_eq!(
                    fs::read(&rig.daemon.config_path).ok(),
                    config_before,
                    "(b) config.toml unchanged"
                );
                assert!(
                    client
                        .get_state()
                        .expect("GetState")
                        .destinations
                        .is_empty(),
                    "(b) no destination"
                );
                assert!(
                    !rig.bucket_dir().join("config").exists(),
                    "(b) no repository in the bucket"
                );
                assert_eq!(
                    isolated_secret_store()
                        .get_secret(&dest.id, &SecretKind::S3SecretKey)
                        .expect("read Secret Service"),
                    None,
                    "(b) no key in the Secret Service"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-02-4 (FR-30, P32): an S3 destination whose server was stopped while its status still
/// says reachable blocks «Back Up Now» within 15 s without starting restic.
#[test]
fn ac_m5_02_4_stopped_s3_server_blocks_manual_run_within_15_seconds() {
    run_isolated_test(
        "ac_m5_02_4_stopped_s3_server_blocks_manual_run_within_15_seconds",
        "KESTIC_M5_02_4_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let mut rig = start_s3_rig(root, &variant, "M5S3D");
                manual_run_blocked_within_15_seconds(root, &mut rig, |rig| rig.server.stop());
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-02-4 (FR-30, P32), a server that accepts TCP and never answers HTTP:
/// (a) the pre-check gives up after its time limit (connect timeout 10 s), (b)–(e) as with a
/// stopped server.
#[test]
fn ac_m5_02_4_hanging_s3_server_blocks_manual_run_within_15_seconds() {
    run_isolated_test(
        "ac_m5_02_4_hanging_s3_server_blocks_manual_run_within_15_seconds",
        "KESTIC_M5_02_4_HANG_INNER",
        |root| {
            let mut rig = start_s3_rig(root, &latest_variant(), "M5S3H");
            let (hole, refused_after) =
                manual_run_blocked_within_15_seconds(root, &mut rig, |rig| {
                    rig.server.stop();
                    SilentServer::bind(rig.server.port)
                });
            assert!(hole.accepted() > 0, "(a) the pre-check never connected");
            assert!(
                refused_after >= DEFAULT_CONNECT_TIMEOUT,
                "(a) gave up after {refused_after:?}"
            );
            rig.daemon.stop();
        },
    );
}

fn manual_run_blocked_within_15_seconds<T>(
    root: &Path,
    rig: &mut S3Rig,
    cut: impl FnOnce(&mut S3Rig) -> T,
) -> (T, Duration) {
    let (dest, backup_id) = rig.add_destination_and_backup(root);
    let client = rig.daemon.client.clone();
    let before = client.get_state().expect("GetState");
    assert!(
        dest_summary(&before, &dest.id).availability.reachable,
        "the status still says reachable"
    );
    let signals = KesticSignalCollector::start(&rig.bus, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
    let kept = cut(rig);
    let restic_before = rig.wrapper.started_repo_count();

    let started = Instant::now();
    let err = client
        .start_backup(backup_id.as_str())
        .expect_err("StartBackup on an unreachable server");
    let refused_after = started.elapsed();
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");
    assert_eq!(
        rig.wrapper.started_repo_count(),
        restic_before,
        "(b) no restic call: {:?}",
        rig.wrapper.entries()
    );
    let sigs = signals.wait_until(Duration::from_secs(15), |s| {
        s.iter()
            .any(|sig| matches!(sig, CapturedKesticSignal::ManualRunBlocked { .. }))
    });
    assert!(
        started.elapsed() <= Duration::from_secs(15),
        "(c) blocked after {:?}",
        started.elapsed()
    );
    assert!(
        sigs.iter().any(|s| matches!(
            s,
            CapturedKesticSignal::ManualRunBlocked { reason, .. }
                if reason == BlockedReason::DestinationUnreachable.as_str()
        )),
        "(c) ManualRunBlocked «destination unreachable»: {sigs:?}"
    );
    let state = client.get_state().expect("GetState");
    assert!(
        !dest_summary(&state, &dest.id).availability.reachable,
        "(d) status unreachable"
    );
    let availability = &backup_summary(&state, &backup_id).availability;
    assert!(!availability.available, "(e) «Back Up Now» disabled");
    assert_eq!(
        availability.blocked_reason,
        Some(BlockedReason::DestinationUnreachable),
        "(e) with the reason"
    );
    (kept, refused_after)
}

struct SilentServer {
    accepted: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl SilentServer {
    fn bind(port: u16) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind the silent server");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let accepted = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (accepted_bg, stop_bg) = (Arc::clone(&accepted), Arc::clone(&stop));
        let thread = thread::spawn(move || {
            let mut open = Vec::new();
            while !stop_bg.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        open.push(stream);
                        accepted_bg.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Self {
            accepted,
            stop,
            thread: Some(thread),
        }
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

impl Drop for SilentServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().expect("silent server thread");
        }
    }
}

/// M5-S02, missing bucket: the connection test of a new repository in a bucket that does not
/// exist passes with the note `bucket_missing` naming the bucket; adding creates it.
#[test]
fn m5_02_missing_bucket_is_named_before_adding_creates_it() {
    run_isolated_test(
        "m5_02_missing_bucket_is_named_before_adding_creates_it",
        "KESTIC_M5_02_BUCKET_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig = start_s3_rig(root, &variant, "M5S3E");
                let new_bucket = "kestic-new-bucket";
                let dest = Destination::new(
                    "Cloud",
                    DestinationKind::S3 {
                        endpoint: rig.server.endpoint.clone(),
                        bucket: new_bucket.to_string(),
                        path: None,
                        region: None,
                    },
                )
                .expect("S3 destination");
                let client = &rig.daemon.client;

                let tested = client
                    .test_destination_connection(&dest, "init", &strong_password(), &rig.keys())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "{}: {tested:?}", variant.label);
                assert_eq!(
                    tested.notes,
                    vec![ConnectionNoteCode::BucketMissing],
                    "{}: the result says the bucket is missing",
                    variant.label
                );
                assert_eq!(
                    ConnectionNoteCode::BucketMissing
                        .message(new_bucket)
                        .english(),
                    "Bucket ‘kestic-new-bucket’ does not exist yet. Kestic creates it when the destination is added.",
                    "the text names the bucket"
                );
                assert!(
                    !rig.server.bucket_dir(new_bucket).exists(),
                    "{}: the test created the bucket",
                    variant.label
                );

                client
                    .add_destination(&dest, "init", &strong_password(), &rig.keys())
                    .expect("AddDestination");
                assert!(
                    rig.server.bucket_dir(new_bucket).join("config").is_file(),
                    "{}: adding the destination created bucket and repository",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// Daemon (real clock, runs on request) whose restic logs each call's environment, puts rclone on
/// `PATH`, and calls a [`ResticWrapper`] around the real restic.
struct GenericRig {
    daemon: TestDaemon,
    wrapper: ResticWrapper,
    env_log: PathBuf,
    repo: PathBuf,
    sub: String,
    bus: String,
}

fn start_generic_rig(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    with_rclone: bool,
) -> GenericRig {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let dir = root.join(&sub);
    let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
    let rclone = rclone_binary();
    let rclone_dir = rclone.parent().expect("rclone directory").to_path_buf();
    let env_log = dir.join("restic-env.log");
    let script = dir.join("restic-generic.sh");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n( /usr/bin/flock 9 && {{ printf '== %s\\n' \"$*\"; /usr/bin/env; }} ) 9>>'{log}.lock' >> '{log}'\nPATH='{rclone}':\"$PATH\"\nexport PATH\nexec '{wrapper}' \"$@\"\n",
            log = env_log.display(),
            rclone = rclone_dir.display(),
            wrapper = wrapper.path.display()
        ),
    );
    let programs = dir.join("programs");
    fs::create_dir_all(&programs).expect("mkdir programs");
    let search_path = if with_rclone { rclone_dir } else { programs };
    let mut opts = TestDaemonOpts::on_request(&sub, &bus, &script);
    opts.program_search_path = Some(search_path.into_os_string());
    let daemon = spawn_test_daemon(root, opts);
    GenericRig {
        daemon,
        wrapper,
        env_log,
        repo: dir.join("repo"),
        sub,
        bus,
    }
}

impl GenericRig {
    fn destination(&self) -> Destination {
        Destination::new(
            "Cloud",
            DestinationKind::Generic {
                url: format!("rclone::local:{}", self.repo.display()),
                env: vec![
                    EnvVar {
                        name: TOKEN_VAR.to_string(),
                        secret: true,
                        value: None,
                    },
                    EnvVar {
                        name: "KESTIC_TEST_PLAIN".to_string(),
                        secret: false,
                        value: Some("visible".to_string()),
                    },
                ],
            },
        )
        .expect("generic destination")
    }

    fn add_destination_and_backup(&self, root: &Path, token: &str) -> (Destination, BackupId) {
        let dest = self.destination();
        self.daemon
            .client
            .add_destination(
                &dest,
                "init",
                &strong_password(),
                &BackendSecrets::env(&[(TOKEN_VAR, token)]),
            )
            .expect("AddDestination");
        let backup_id =
            add_one_file_backup(&self.daemon, root, &self.sub, &dest.id, b"hello generic");
        (dest, backup_id)
    }

    fn env_of(&self, sub: &str) -> Vec<String> {
        let log = fs::read_to_string(&self.env_log).expect("read env log");
        log.split("== ")
            .find(|call| call.lines().next().is_some_and(|args| args.contains(sub)))
            .map_or_else(Vec::new, |call| {
                call.lines().skip(1).map(ToOwned::to_owned).collect()
            })
    }
}

/// AC-M5-03-2 (FR-01, FR-08): a generic destination with a secret variable: (a) secret is in the
/// Secret Service, (b) not in `config.toml`, and (c) restic receives it in its environment only.
#[test]
fn ac_m5_03_2_secret_variable_in_secret_service_and_restic_environment() {
    run_isolated_test_with_keyring(
        "ac_m5_03_2_secret_variable_in_secret_service_and_restic_environment",
        "KESTIC_M5_03_2_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_generic_rig(root, &variant, "M5G2", true);
                let token = strong_password();
                let (dest, backup_id) = rig.add_destination_and_backup(root, &token);
                let state = start_and_wait_backup(&rig.daemon, &backup_id);
                assert_eq!(
                    backup_summary(&state, &backup_id)
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::status),
                    Some(RunStatus::Ok),
                    "{}: the backup ran",
                    variant.label
                );

                let stored = isolated_secret_store()
                    .get_secret(&dest.id, &SecretKind::generic_env(TOKEN_VAR).expect("var"))
                    .expect("read Secret Service");
                assert!(
                    stored.is_some_and(|v| v.as_str().expect("utf-8") == token),
                    "(a) secret value in the Secret Service"
                );
                let config = fs::read_to_string(&rig.daemon.config_path).expect("read config");
                assert!(!config.contains(&token), "(b) secret value in config.toml");
                assert!(config.contains(TOKEN_VAR), "(b) the variable is named");
                let backup_env = rig.env_of(" backup ");
                assert!(
                    backup_env.contains(&format!("{TOKEN_VAR}={token}")),
                    "(c) restic got the secret variable"
                );
                assert!(
                    backup_env.contains(&"KESTIC_TEST_PLAIN=visible".to_string()),
                    "(c) and the plain variable"
                );
                let calls = fs::read_to_string(&rig.wrapper.log).expect("read wrapper log");
                assert!(
                    !calls.contains(&token),
                    "(c) secret value in restic arguments"
                );
                assert_eq!(
                    fs::read_dir(rig.repo.join("snapshots")).map_or(0, Iterator::count),
                    1,
                    "(c) the backup reached the rclone remote"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-03-3 (FR-01), daemon part: without `rclone` in `PATH`, (a) connection test reports
/// `program_missing` for `rclone` and adding is refused, and (b) restic is not started.
#[test]
fn ac_m5_03_3_rclone_missing_is_reported_and_restic_not_started() {
    run_isolated_test(
        "ac_m5_03_3_rclone_missing_is_reported_and_restic_not_started",
        "KESTIC_M5_03_3_INNER",
        |root| {
            let rig = start_generic_rig(root, &latest_variant(), "M5G3", false);
            let dest = rig.destination();
            let secrets = BackendSecrets::env(&[(TOKEN_VAR, "x")]);
            let client = &rig.daemon.client;
            let restic_before = rig.wrapper.started_repo_count();

            let tested = client
                .test_destination_connection(&dest, "init", &strong_password(), &secrets)
                .expect("TestDestinationConnection");
            assert_eq!(
                tested.error_kind,
                Some(ConnectionTestCode::ProgramMissing),
                "(a) {tested:?}"
            );
            assert_eq!(
                tested.program.as_deref(),
                Some("rclone"),
                "(a) program named"
            );
            let err = client
                .add_destination(&dest, "init", &strong_password(), &secrets)
                .expect_err("AddDestination without rclone");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(
                rig.wrapper.started_repo_count(),
                restic_before,
                "(b) restic started: {:?}",
                rig.wrapper.entries()
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M5-03-5 (FR-30, P32): unanswered `restic cat config` blocks manual run after 15 s without
/// starting `restic backup`, and (f) when restic answers within 15 s the run starts normally.
#[test]
fn ac_m5_03_5_unanswered_preflight_blocks_run_after_15_seconds() {
    run_isolated_test(
        "ac_m5_03_5_unanswered_preflight_blocks_run_after_15_seconds",
        "KESTIC_M5_03_5_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_generic_rig(root, &variant, "M5G5", true);
                let (dest, backup_id) = rig.add_destination_and_backup(root, &strong_password());
                let client = rig.daemon.client.clone();
                let signals =
                    KesticSignalCollector::start(&rig.bus, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
                rig.wrapper.hold("cat");
                let cat_before = rig.wrapper.of('S', "cat").len();

                let started = Instant::now();
                let err = client
                    .start_backup(backup_id.as_str())
                    .expect_err("StartBackup on a destination that does not answer");
                let blocked_after = started.elapsed();
                let cats = rig.wrapper.of('S', "cat");
                assert!(
                    cats.iter().skip(cat_before).any(|call| {
                        let mut args = call.detail.split_whitespace();
                        args.any(|arg| arg == "cat")
                            && args.find(|arg| !arg.starts_with('-')) == Some("config")
                    }),
                    "(a) restic cat config ran: {:?}",
                    rig.wrapper.entries()
                );
                assert!(
                    blocked_after >= Duration::from_secs(15),
                    "(b) stopped after {blocked_after:?}, before the 15 s limit"
                );
                assert!(
                    blocked_after < Duration::from_secs(22),
                    "(b) stopped only after {blocked_after:?}"
                );
                assert!(
                    !rig.wrapper.of('T', "cat").is_empty(),
                    "(b) the held restic got SIGTERM: {:?}",
                    rig.wrapper.entries()
                );
                assert!(
                    rig.wrapper.of('S', "backup").is_empty(),
                    "(c) restic backup started"
                );
                let state = client.get_state().expect("GetState");
                assert!(
                    !dest_summary(&state, &dest.id).availability.reachable,
                    "(d) status unreachable"
                );
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");
                let sigs = signals.wait_until(Duration::from_secs(5), |s| {
                    s.iter()
                        .any(|sig| matches!(sig, CapturedKesticSignal::ManualRunBlocked { .. }))
                });
                assert!(
                    sigs.iter().any(|s| matches!(
                        s,
                        CapturedKesticSignal::ManualRunBlocked { reason, .. }
                            if reason == BlockedReason::DestinationUnreachable.as_str()
                    )),
                    "(e) ManualRunBlocked «destination unreachable»: {sigs:?}"
                );

                rig.wrapper.release("cat");
                let state = start_and_wait_backup(&rig.daemon, &backup_id);
                assert_eq!(
                    backup_summary(&state, &backup_id)
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::status),
                    Some(RunStatus::Ok),
                    "(f) the run started normally"
                );
                assert_eq!(
                    rig.wrapper.of('S', "backup").len(),
                    1,
                    "(f) one restic backup"
                );
                drop(signals);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-03-7 (FR-01, NFR-02), D-Bus part: reserved or invalid environment variable names are
/// refused by connection test and `AddDestination` without starting restic.
#[test]
fn ac_m5_03_7_reserved_variable_is_refused_over_dbus() {
    run_isolated_test(
        "ac_m5_03_7_reserved_variable_is_refused_over_dbus",
        "KESTIC_M5_03_7_INNER",
        |root| {
            let rig = start_generic_rig(root, &latest_variant(), "M5G7", true);
            let client = &rig.daemon.client;
            let config_before = fs::read(&rig.daemon.config_path).ok();
            let restic_before = rig.wrapper.started_repo_count();
            for name in [
                "RESTIC_PASSWORD_COMMAND",
                "RESTIC_REPOSITORY_FILE",
                "PATH",
                "HOME",
                "LD_PRELOAD",
                "my_var",
                "1TOKEN",
                "B2-KEY",
                "",
            ] {
                let mut dest = rig.destination();
                dest.kind = DestinationKind::Generic {
                    url: format!("rclone::local:{}", rig.repo.display()),
                    env: vec![EnvVar {
                        name: name.to_string(),
                        secret: false,
                        value: Some("/tmp/x".to_string()),
                    }],
                };
                let tested = client
                    .test_destination_connection(
                        &dest,
                        "init",
                        &strong_password(),
                        &BackendSecrets::default(),
                    )
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::ReservedVariable),
                    "(a) {name}: {tested:?}"
                );
                assert_eq!(tested.detail, name, "(a) the name is the detail");
                let err = client
                    .add_destination(
                        &dest,
                        "init",
                        &strong_password(),
                        &BackendSecrets::default(),
                    )
                    .expect_err("AddDestination with a reserved variable");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            }
            assert_eq!(
                fs::read(&rig.daemon.config_path).ok(),
                config_before,
                "(a) nothing saved"
            );
            assert_eq!(
                rig.wrapper.started_repo_count(),
                restic_before,
                "(c) restic started: {:?}",
                rig.wrapper.entries()
            );
            rig.daemon.stop();
        },
    );
}

fn seed_azure_destinations(root: &Path, sub: &str) -> (Destination, Destination, BackupId) {
    let account = EnvVar {
        name: "AZURE_ACCOUNT_NAME".to_string(),
        secret: false,
        value: Some("kestic".to_string()),
    };
    let dest = Destination::new(
        "Old Azure",
        DestinationKind::Generic {
            url: "azure:kestic-container:/laptop".to_string(),
            env: vec![account.clone()],
        },
    )
    .expect("azure destination");
    let keyed = Destination::new(
        "Keyed Azure",
        DestinationKind::Generic {
            url: "azure:keyed-container:/laptop".to_string(),
            env: vec![
                account,
                EnvVar {
                    name: "AZURE_ACCOUNT_KEY".to_string(),
                    secret: true,
                    value: None,
                },
            ],
        },
    )
    .expect("azure destination with a key");
    let store = isolated_secret_store();
    for saved in [&dest, &keyed] {
        store
            .set_secret(
                &saved.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(strong_password()),
            )
            .expect("store the repository password");
    }
    store
        .set_secret(
            &keyed.id,
            &SecretKind::generic_env("AZURE_ACCOUNT_KEY").expect("var"),
            &SecretValue::from_str_secret(strong_password()),
        )
        .expect("store the account key");
    let src = root.join(sub).join("azure-src");
    fs::create_dir_all(&src).expect("mkdir src");
    fs::write(src.join("file.txt"), b"azure").expect("write source");
    let mut backup =
        Backup::new("Azure Docs", Source::folder(&src), dest.id.clone()).expect("valid backup");
    backup.schedule = kestic_core::model::Schedule::ManualOnly;
    let backup_id = backup.id.clone();
    let mut config = kestic_core::config::AppConfig::default();
    config.destinations.push(dest.clone());
    config.destinations.push(keyed.clone());
    config.backups.push(backup);
    kestic_core::config::save_config(&daemon_paths(root, sub).0, &config).expect("save config");
    (dest, keyed, backup_id)
}

/// AC-M5-03-8 (FR-01, NFR-02), D-Bus part: `azure:` and `gs:` destinations without a credential
/// variable are refused over D-Bus without starting restic, while saved destinations still load.
#[test]
fn ac_m5_03_8_cloud_destination_without_credential_variable_is_refused_over_dbus() {
    run_isolated_test(
        "ac_m5_03_8_cloud_destination_without_credential_variable_is_refused_over_dbus",
        "KESTIC_M5_03_8_INNER",
        |root| {
            let variant = latest_variant();
            let (saved, keyed, backup_id) = seed_azure_destinations(root, &variant.sub("M5G8"));
            let rig = start_generic_rig(root, &variant, "M5G8", true);
            let client = &rig.daemon.client;
            let restic_before = rig.wrapper.started_repo_count();

            let state = client.get_state().expect("GetState");
            assert_eq!(
                dest_summary(&state, &saved.id).destination.name,
                "Old Azure",
                "(d) the saved destination is loaded"
            );

            let forced_off = EnvVar {
                name: "AZURE_FORCE_CLI_CREDENTIAL".to_string(),
                secret: false,
                value: Some("false".to_string()),
            };
            let cases = [
                ("azure:other:/laptop", vec![], AZURE_NEEDS),
                ("azure:other:/laptop", vec![forced_off], AZURE_NEEDS),
                ("gs:kestic-bucket:/laptop", vec![], GS_NEEDS),
            ];
            let config_before = fs::read(&rig.daemon.config_path).expect("read config");
            for (url, env, needs) in cases {
                let mut dest = rig.destination();
                dest.kind = DestinationKind::Generic {
                    url: url.to_string(),
                    env,
                };
                let tested = client
                    .test_destination_connection(
                        &dest,
                        "init",
                        &strong_password(),
                        &BackendSecrets::default(),
                    )
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::CredentialsNotEntered),
                    "(c) {url}: {tested:?}"
                );
                assert_eq!(
                    tested.detail, needs,
                    "(c) {url}: the variables are the detail"
                );
                let err = client
                    .add_destination(
                        &dest,
                        "init",
                        &strong_password(),
                        &BackendSecrets::default(),
                    )
                    .expect_err("AddDestination without a credential variable");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            }
            let mut moved = saved.clone();
            moved.kind = DestinationKind::Generic {
                url: "azure:other-container:/laptop".to_string(),
                env: match &saved.kind {
                    DestinationKind::Generic { env, .. } => env.clone(),
                    other => panic!("not generic: {other:?}"),
                },
            };
            let edited = client
                .test_destination_connection(&moved, "connect", "", &BackendSecrets::default())
                .expect("TestDestinationConnection of the edited destination");
            assert_eq!(
                edited.error_kind,
                Some(ConnectionTestCode::CredentialsNotEntered),
                "(c) edited destination: {edited:?}"
            );
            assert_eq!(
                edited.detail, AZURE_NEEDS,
                "(c) edited destination: the variables are the detail"
            );
            let mut renamed = saved;
            renamed.name = "Renamed Azure".to_string();
            let err = client
                .update_destination_now(&renamed, "connect", "", &BackendSecrets::default(), false)
                .expect_err("UpdateDestination without a credential variable");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(
                fs::read(&rig.daemon.config_path).expect("read config"),
                config_before,
                "(b) nothing saved"
            );

            let mut keyed_renamed = keyed;
            keyed_renamed.name = "Renamed Keyed Azure".to_string();
            client
                .update_destination_now(
                    &keyed_renamed,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                )
                .expect("UpdateDestination of a destination whose key is saved");
            assert!(
                fs::read_to_string(&rig.daemon.config_path)
                    .expect("read config")
                    .contains("Renamed Keyed Azure"),
                "(b) the destination with a saved key is renamed"
            );

            let state = start_and_wait_backup(&rig.daemon, &backup_id);
            let last_run = backup_summary(&state, &backup_id)
                .last_run
                .clone()
                .expect("last run");
            assert_eq!(last_run.status(), RunStatus::Error, "(c) the run failed");
            assert_eq!(
                last_run.summary_message(),
                Some(
                    format!(
                        "Enter one of these variables in this destination: {AZURE_NEEDS}. \
                         Kestic uses no other access data."
                    )
                    .as_str()
                ),
                "(c) the run names the variables"
            );
            assert_eq!(
                rig.wrapper.started_repo_count(),
                restic_before,
                "(c) restic started: {:?}",
                rig.wrapper.entries()
            );
            rig.daemon.stop();
        },
    );
}
