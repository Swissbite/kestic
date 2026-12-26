// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! SFTP destination setup, existing-repo connection, rejected SSH keys, stopped `sshd`
//! pre-check, `..` parent-segment validation, and non-writable path probes (`AC-M5-01-1` …
//! `AC-M5-01-3`, `AC-M5-01-5`, `AC-M6-19-1`, `AC-M6-19-3`, `AC-M6-21-1`, `AC-M6-21-2`).

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemon, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fixtures::{SftpDaemonRig, sftp_destination, trust_sftp_host_key};
use common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
};
use common::restic_spy::ResticWrapper;
use common::revision::destination_revision;
use common::run_isolated_test;
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, assert_dbus_error_name, backup_summary,
    dest_summary, wait_for_state,
};
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::{Backup, BackupId, Destination, DestinationId, DestinationKind, Source};
use kestic_daemon::dbus_api::{
    BackendSecrets, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticDbusError,
};
use kestic_i18n::codes::{BlockedReason, ConnectionTestCode, ErrorKind, ServiceErrorCode};
use kestic_i18n::messages::{SFTP_PATH_WITH_PARENT, UiText, connection_test_text};
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::write_executable;
use std::fs;
use std::io::ErrorKind as IoErrorKind;
use std::net::TcpListener;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use zbus::DBusError;

const PARENT_PATH: &str = "/srv/x/../repo";

struct SftpRig {
    daemon: TestDaemon,
    wrapper: ResticWrapper,
    server: SftpServerGuard,
    ssh_log: PathBuf,
    dir: PathBuf,
    bus: String,
    ssh_config: PathBuf,
    restic_bin: PathBuf,
}

fn real_ssh() -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|dir| dir.join("ssh"))
        .find(|p| p.is_file())
        .expect("ssh in PATH")
}

fn install_ssh_spy(dir: &Path, real_restic: &Path) -> (PathBuf, PathBuf) {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).expect("mkdir spy bin");
    let log = dir.join("ssh-calls.log");
    write_executable(
        &bin.join("ssh"),
        &format!(
            "#!/bin/sh\n{{ for a in \"$@\"; do printf '%s\\037' \"$a\"; done; printf '\\n'; }} >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real_ssh().display()
        ),
    );
    let restic = dir.join("restic-with-ssh-spy.sh");
    write_executable(
        &restic,
        &format!(
            "#!/bin/sh\nPATH='{}':\"$PATH\" exec '{}' \"$@\"\n",
            bin.display(),
            real_restic.display()
        ),
    );
    (restic, log)
}

fn start_sftp_rig(root: &Path, variant: &ResticVariant, base: &str) -> SftpRig {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let dir = root.join(&sub);
    let server = SftpServerGuard::start(&dir.join("sshd"));
    let ssh_config = dir.join("ssh_config_daemon");
    fs::copy(&server.ssh_config, &ssh_config).expect("copy ssh_config");
    let (spy, ssh_log) = install_ssh_spy(&dir.join("spy"), &variant.bin);
    let wrapper = ResticWrapper::create(&dir.join("wrapper"), &spy);
    let daemon = spawn_test_daemon(
        root,
        TestDaemonOpts {
            ssh_config: Some(ssh_config.clone()),
            ..TestDaemonOpts::on_request(&sub, &bus, &wrapper.path)
        },
    );
    SftpRig {
        daemon,
        wrapper,
        server,
        ssh_log,
        dir,
        bus,
        ssh_config,
        restic_bin: variant.bin.clone(),
    }
}

fn paths() -> KnownHostsPaths {
    KnownHostsPaths::from_env().expect("known_hosts paths of the test")
}

fn no_secrets() -> BackendSecrets {
    BackendSecrets::default()
}

impl SftpRig {
    fn use_ssh_config(&self, source: &Path) {
        fs::copy(source, &self.ssh_config).expect("swap ssh_config");
    }

    fn destination(&self, name: &str, repo: &str) -> Destination {
        sftp_destination(name, &self.server, &self.repo_dir(repo))
    }

    fn repo_dir(&self, repo: &str) -> PathBuf {
        self.dir.join(repo)
    }

    fn trust_server(&self, dest: &Destination) {
        trust_sftp_host_key(&self.daemon.client, dest, "init");
    }

    fn connect_template(&self, dest: &Destination, repo: &str) {
        self.trust_server(dest);
        let tpl = copy_template_repo(&self.restic_bin, &self.repo_dir(repo));
        self.daemon
            .client
            .add_destination(dest, "connect", &tpl.password, &no_secrets())
            .expect("AddDestination connect");
    }

    fn ssh_calls(&self) -> Vec<Vec<String>> {
        fs::read_to_string(&self.ssh_log)
            .unwrap_or_default()
            .lines()
            .map(|line| {
                line.split('\u{1f}')
                    .filter(|a| !a.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .collect()
    }

    fn configured_destinations(&self) -> usize {
        kestic_test_support::config::load_config(&self.daemon.config_path)
            .map_or(0, |config| config.destinations.len())
    }
}

fn expected_known_hosts_option(paths: &KnownHostsPaths) -> String {
    format!(
        "UserKnownHostsFile=\"{}\" \"{}\"",
        paths.kestic.display(),
        paths.user.display()
    )
}

fn has_option(call: &[String], value: &str) -> bool {
    call.windows(2)
        .any(|pair| pair[0] == "-o" && pair[1] == value)
}

fn effective_known_hosts(call: &[String]) -> String {
    let out = Command::new(real_ssh())
        .arg("-G")
        .args(call)
        .env_remove("SSH_AUTH_SOCK")
        .output()
        .expect("ssh -G");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("userknownhostsfile ")
                .map(ToOwned::to_owned)
        })
        .unwrap_or_default()
}

fn error_text(err: &zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(_, Some(text), _) => text.clone(),
        other => panic!("expected a D-Bus MethodError with a text, got {other:?}"),
    }
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set permissions");
}

struct RestoreModeGuard(Vec<PathBuf>);

impl Drop for RestoreModeGuard {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o755));
        }
    }
}

/// AC-M5-01-1 (FR-01, P24): SFTP connection test succeeds without creating a repo, `AddDestination`
/// runs `init`, and every ssh call carries `UserKnownHostsFile` through `sftp.args`.
#[test]
fn ac_m5_01_1_connection_test_succeeds_and_only_adding_runs_init() {
    run_isolated_test(
        "ac_m5_01_1_connection_test_succeeds_and_only_adding_runs_init",
        "KESTIC_M5_01_1_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let rig = start_sftp_rig(root, &variant, "M5SftpA");
                let dest = rig.destination("NAS", "repo");
                let client = &rig.daemon.client;
                rig.trust_server(&dest);

                let tested = client
                    .test_destination_connection(&dest, "init", "", &no_secrets())
                    .expect("TestDestinationConnection");
                assert!(tested.ok, "{}: (a) test failed: {tested:?}", variant.label);

                let connect = client
                    .test_destination_connection(
                        &dest,
                        "connect",
                        &strong_password(),
                        &no_secrets(),
                    )
                    .expect("TestDestinationConnection connect");
                assert_eq!(
                    connect.error_kind,
                    Some(ConnectionTestCode::RepositoryMissing),
                    "{}: (b) no repository found: {connect:?}",
                    variant.label
                );

                assert!(
                    !rig.repo_dir("repo").join("config").exists(),
                    "{}: (c) the test created a repository",
                    variant.label
                );
                assert!(rig.wrapper.of('S', "init").is_empty());
                assert_eq!(rig.configured_destinations(), 0);

                client
                    .add_destination(&dest, "init", &strong_password(), &no_secrets())
                    .expect("AddDestination");
                assert!(
                    rig.repo_dir("repo").join("config").is_file(),
                    "{}: (c) AddDestination created repository",
                    variant.label
                );
                assert_eq!(rig.wrapper.of('S', "init").len(), 1, "(c) one init");

                let expected = expected_known_hosts_option(&paths());
                let calls = rig.ssh_calls();
                assert!(!calls.is_empty(), "(d) restic made ssh calls");
                for call in &calls {
                    assert!(
                        has_option(call, &expected),
                        "{}: (d) ssh call without both known_hosts files: {call:?}",
                        variant.label
                    );
                }
                assert!(
                    rig.wrapper
                        .entries()
                        .iter()
                        .filter(|e| e.kind == 'S' && e.sub != "version")
                        .all(|e| e.detail.contains("sftp.args=")),
                    "(d) restic calls carry sftp.args"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-2 (FR-01): existing repository is connected without running `init`, and ssh uses
/// only the `known_hosts` paths Kestic passes.
#[test]
fn ac_m5_01_2_existing_repository_is_connected_with_only_the_given_known_hosts() {
    run_isolated_test(
        "ac_m5_01_2_existing_repository_is_connected_with_only_the_given_known_hosts",
        "KESTIC_M5_01_2_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_sftp_rig(root, &variant, "M5SftpB");
                let repo = copy_template_repo(&variant.bin, &rig.repo_dir("existing"));
                let dest = rig.destination("NAS", "existing");
                let client = &rig.daemon.client;
                rig.trust_server(&dest);
                let config_before = fs::read(repo.path.join("config")).ok();

                let tested = client
                    .test_destination_connection(&dest, "connect", &repo.password, &no_secrets())
                    .expect("TestDestinationConnection");
                assert!(
                    tested.ok,
                    "{}: connect test failed: {tested:?}",
                    variant.label
                );
                client
                    .add_destination(&dest, "connect", &repo.password, &no_secrets())
                    .expect("AddDestination connect");
                assert!(rig.wrapper.of('S', "init").is_empty(), "(a) init not run");
                assert_eq!(
                    fs::read(repo.path.join("config")).ok(),
                    config_before,
                    "(a) repository config unchanged"
                );
                assert_eq!(rig.configured_destinations(), 1);

                let p = paths();
                let expected = format!("{} {}", p.kestic.display(), p.user.display());
                let calls = rig.ssh_calls();
                assert!(!calls.is_empty(), "(b) restic made ssh calls");
                for call in &calls {
                    assert_eq!(effective_known_hosts(call), expected);
                }
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-3 (FR-01): rejected SSH key explains the refused login (SSH key + ssh-agent) and
/// creates no destination.
#[test]
fn ac_m5_01_3_rejected_ssh_key_is_explained_and_nothing_is_added() {
    run_isolated_test(
        "ac_m5_01_3_rejected_ssh_key_is_explained_and_nothing_is_added",
        "KESTIC_M5_01_3_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_sftp_rig(root, &variant, "M5SftpC");
                let dest = rig.destination("NAS", "repo");
                let client = &rig.daemon.client;
                rig.trust_server(&dest);
                rig.use_ssh_config(&rig.server.ssh_config_unknown_key);

                let tested = client
                    .test_destination_connection(&dest, "init", "", &no_secrets())
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::SshKeyRejected),
                    "{}: (a) {tested:?}",
                    variant.label
                );
                let UiText::Message(message) =
                    connection_test_text(tested.ok, tested.error_kind, &tested.detail)
                else {
                    panic!("(a) a raw text instead of the message");
                };
                let text = message.english();
                assert!(text.contains("SSH key"), "(a) hint on SSH key: {text}");
                assert!(text.contains("ssh-agent"), "(a) hint on ssh-agent: {text}");

                let err = client
                    .add_destination(&dest, "init", &strong_password(), &no_secrets())
                    .expect_err("AddDestination with a rejected key");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.AuthFailed");
                assert_eq!(rig.configured_destinations(), 0);
                assert!(!rig.repo_dir("repo").join("config").exists());
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-5 (FR-30, P32): stopped `sshd` blocks «Back Up Now» within 15 s after pre-check
/// timeout without starting `restic backup`.
#[test]
fn ac_m5_01_5_stopped_sshd_blocks_manual_run_within_15_seconds() {
    run_isolated_test(
        "ac_m5_01_5_stopped_sshd_blocks_manual_run_within_15_seconds",
        "KESTIC_M5_01_5_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let mut rig = start_sftp_rig(root, &variant, "M5SftpE");
                let dest = rig.destination("NAS", "repo");
                rig.connect_template(&dest, "repo");
                let src = rig.dir.join("src");
                fs::create_dir_all(&src).expect("mkdir src");
                fs::write(src.join("file.txt"), b"hello sftp").expect("write source");
                let backup = Backup::new("Documents", Source::folder(&src), dest.id.clone())
                    .expect("valid backup");
                let backup_id =
                    BackupId::parse(rig.daemon.client.add_backup(&backup).expect("AddBackup"))
                        .expect("backup id");
                let client = rig.daemon.client.clone();
                wait_for_state(&client, Duration::from_secs(20), "reachable", |s| {
                    dest_summary(s, &dest.id).availability.reachable
                });
                let signals =
                    KesticSignalCollector::start(&rig.bus, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
                let port = rig.server.port;
                rig.server.stop();
                let listener = TcpListener::bind(("127.0.0.1", port))
                    .expect("bind silent TCP server on stopped sshd port");
                listener.set_nonblocking(true).expect("set nonblocking");
                let stop_blackhole = Arc::new(AtomicBool::new(false));
                let accepted_connections = Arc::new(AtomicUsize::new(0));
                let blackhole = {
                    let stop = Arc::clone(&stop_blackhole);
                    let accepted = Arc::clone(&accepted_connections);
                    thread::spawn(move || {
                        let mut held = Vec::new();
                        while !stop.load(Ordering::Relaxed) {
                            match listener.accept() {
                                Ok((stream, _)) => {
                                    accepted.fetch_add(1, Ordering::Relaxed);
                                    held.push(stream);
                                }
                                Err(err) if err.kind() == IoErrorKind::WouldBlock => {
                                    thread::sleep(Duration::from_millis(20));
                                }
                                Err(_) => break,
                            }
                        }
                    })
                };
                let cat_before = rig.wrapper.of('S', "cat").len();
                let cat_end_before = rig.wrapper.of('E', "cat").len();
                let cat_term_before = rig.wrapper.of('T', "cat").len();

                let started = Instant::now();
                let err = client
                    .start_backup(backup_id.as_str())
                    .expect_err("StartBackup on a stopped server");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");

                let cats = rig.wrapper.of('E', "cat");
                assert!(rig.wrapper.of('S', "cat").len() > cat_before);
                assert!(rig.wrapper.of('T', "cat").len() > cat_term_before);
                for entry in &cats[cat_end_before..] {
                    assert_ne!(entry.detail.trim(), "0");
                }
                let precheck = rig.wrapper.of('S', "cat");
                assert!(
                    precheck
                        .last()
                        .is_some_and(|e| e.detail.contains("sftp.args=")
                            && e.detail.contains("ConnectTimeout=10")),
                    "(a) precheck with ConnectTimeout=10: {precheck:?}"
                );
                assert!(rig.wrapper.of('S', "backup").is_empty());

                let sigs = signals.wait_until(Duration::from_secs(22), |s| {
                    s.iter()
                        .any(|sig| matches!(sig, CapturedKesticSignal::ManualRunBlocked { .. }))
                });
                let elapsed = started.elapsed();
                assert!(accepted_connections.load(Ordering::Relaxed) >= 1);
                assert!(
                    elapsed >= Duration::from_secs(9) && elapsed <= Duration::from_secs(22),
                    "(c) elapsed {elapsed:?}"
                );
                assert!(sigs.iter().any(|s| matches!(
                    s,
                    CapturedKesticSignal::ManualRunBlocked { reason, .. }
                        if reason == BlockedReason::DestinationUnreachable.as_str()
                )));
                let state = client.get_state().expect("GetState");
                assert!(!dest_summary(&state, &dest.id).availability.reachable);
                let availability = &backup_summary(&state, &backup_id).availability;
                assert!(!availability.available);
                assert_eq!(
                    availability.blocked_reason,
                    Some(BlockedReason::DestinationUnreachable)
                );
                drop(signals);
                stop_blackhole.store(true, Ordering::Relaxed);
                let _ = blackhole.join();
                rig.daemon.stop();
            }
        },
    );
}

/// M5-S01: a backup run whose SSH key is rejected ends with `AuthFailed` (permanent error).
#[test]
fn m5_01_rejected_key_in_a_run_is_a_login_error() {
    run_isolated_test(
        "m5_01_rejected_key_in_a_run_is_a_login_error",
        "KESTIC_M5_01_RUNKEY_INNER",
        |root| {
            let variant = latest_variant();
            let rig = start_sftp_rig(root, &variant, "M5SftpJ");
            let dest = rig.destination("NAS", "repo");
            rig.connect_template(&dest, "repo");
            let src = rig.dir.join("src");
            fs::create_dir_all(&src).expect("mkdir src");
            fs::write(src.join("file.txt"), b"hello sftp").expect("write source");
            let backup =
                Backup::new("Documents", Source::folder(&src), dest.id).expect("valid backup");
            let backup_id =
                BackupId::parse(rig.daemon.client.add_backup(&backup).expect("AddBackup"))
                    .expect("backup id");
            rig.use_ssh_config(&rig.server.ssh_config_unknown_key);
            let client = &rig.daemon.client;

            let run_id = client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            let state = wait_for_state(client, Duration::from_secs(30), "run ended", |s| {
                let b = backup_summary(s, &backup_id);
                b.active_run.is_none()
                    && b.last_run
                        .as_ref()
                        .is_some_and(|r| r.id().as_str() == run_id)
            });
            let summary = backup_summary(&state, &backup_id);
            assert_eq!(summary.error_kind, Some(ErrorKind::AuthFailed));
            rig.daemon.stop();
        },
    );
}

/// AC-M6-19-1: SFTP path with a `..` folder is refused by `AddDestination`, `UpdateDestination`,
/// and `TestDestinationConnection` without starting restic or saving anything.
#[test]
fn ac_m6_19_1_parent_segment_in_sftp_path_is_refused() {
    run_isolated_test(
        "ac_m6_19_1_parent_segment_in_sftp_path_is_refused",
        "KESTIC_M6_19_1_INNER",
        |root| {
            let variant = latest_variant();
            let sftp_rig = SftpDaemonRig::start(root, &variant, "M6S19A");
            let dir = &sftp_rig.dir;
            let wrapper = &sftp_rig.wrapper;
            let daemon = sftp_rig.daemon;
            let client = &daemon.client;
            let at = |path: &Path| sftp_destination("Server", &sftp_rig.server, path);

            let repo_dir = dir.join("repo");
            let tpl = copy_template_repo(&variant.bin, &repo_dir);
            let saved = at(&repo_dir);
            trust_sftp_host_key(client, &saved, "connect");
            let starts = wrapper.entries().iter().filter(|e| e.kind == 'S').count();
            client
                .add_destination(&saved, "connect", &tpl.password, &no_secrets())
                .expect("AddDestination with a plain path");
            assert!(
                wrapper.entries().iter().filter(|e| e.kind == 'S').count() > starts,
                "plain path starts restic on this server"
            );

            let parent = dir.join("x").join("..").join("second");
            let new_dest = at(&parent);
            let mut edited = saved.clone();
            edited.kind = new_dest.kind.clone();
            let config_before = fs::read(&daemon.config_path).expect("config");
            let starts = wrapper.entries().iter().filter(|e| e.kind == 'S').count();

            let added = client
                .add_destination(&new_dest, "init", &strong_password(), &no_secrets())
                .expect_err("AddDestination refuses a `..` folder");
            assert_dbus_error_name(&added, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(error_text(&added), SFTP_PATH_WITH_PARENT);

            let revision = destination_revision(client, &saved);
            let updated = client
                .update_destination(&edited, "connect", "", &no_secrets(), true, &revision)
                .expect_err("UpdateDestination refuses a `..` folder");
            assert_dbus_error_name(&updated, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(error_text(&updated), SFTP_PATH_WITH_PARENT);

            for (dest, mode) in [(&new_dest, "init"), (&edited, "connect")] {
                let tested = client
                    .test_destination_connection(dest, mode, &strong_password(), &no_secrets())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::InvalidInput));
                assert_eq!(tested.detail, SFTP_PATH_WITH_PARENT);
            }

            assert_eq!(
                wrapper.entries().iter().filter(|e| e.kind == 'S').count(),
                starts,
                "(b) no restic started for `..` path"
            );
            assert_eq!(
                fs::read(&daemon.config_path).expect("config"),
                config_before
            );
            daemon.stop();
        },
    );
}

/// AC-M6-19-3 over D-Bus: a config whose SFTP path has a `..` folder loads and lists as saved.
#[test]
fn ac_m6_19_3_dbus_config_with_parent_segment_loads() {
    run_isolated_test(
        "ac_m6_19_3_dbus_config_with_parent_segment_loads",
        "KESTIC_M6_19_3_INNER",
        |root| {
            let (config_path, _) = daemon_paths(root, &latest_variant().sub("M6S19B"));
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../core/tests/fixtures/m6/config_sftp_parent.toml");
            fs::create_dir_all(config_path.parent().expect("config dir")).expect("mkdir config");
            fs::write(
                &config_path,
                fs::read_to_string(fixture).expect("read fixture"),
            )
            .expect("write config");
            let rig: DaemonRig =
                common::rigs::start_on_request_rig(root, &latest_variant(), "M6S19B", |_| {});
            let id = DestinationId::parse("sftpdots").expect("id");
            let state = rig.daemon.client.get_state().expect("GetState");
            let dest = state
                .destinations
                .iter()
                .find(|d| d.destination.id == id)
                .expect("(a) destination listed");
            assert_eq!(
                dest.destination.kind,
                DestinationKind::Sftp {
                    host: "backup.invalid".to_string(),
                    port: 22,
                    user: "anna".to_string(),
                    path: PARENT_PATH.to_string(),
                }
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-21-1 (#213): non-writable SFTP destination paths during `init` report `NotWritable`
/// instead of `InvalidInput` and leave no destination or repository behind.
#[test]
fn ac_m6_21_1_sftp_init_not_writable_reports_not_writable() {
    run_isolated_test(
        "ac_m6_21_1_sftp_init_not_writable_reports_not_writable",
        "KESTIC_M6_21_1_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig = SftpDaemonRig::start(root, &variant, "M6S21Init");
                let writable = rig.dir.join("writable-anchor");
                fs::create_dir_all(&writable).expect("mkdir writable");
                trust_sftp_host_key(
                    &rig.daemon.client,
                    &sftp_destination("Anchor", &rig.server, &writable),
                    "init",
                );

                let ro_existing = rig.dir.join("ro-existing");
                let ro_parent = rig.dir.join("ro-parent");
                let ro_forbidden = rig.dir.join("forbidden");
                let ro_timed_out = rig.dir.join("timed out");
                for dir in [&ro_existing, &ro_parent, &ro_forbidden, &ro_timed_out] {
                    fs::create_dir_all(dir).expect("mkdir ro");
                }
                let _restore = RestoreModeGuard(vec![
                    ro_existing.clone(),
                    ro_parent.clone(),
                    ro_forbidden.clone(),
                    ro_timed_out.clone(),
                ]);
                for dir in [&ro_existing, &ro_parent, &ro_forbidden, &ro_timed_out] {
                    set_mode(dir, 0o555);
                }
                let missing_under_ro = ro_parent.join("sub").join("repo");
                let missing_under_forbidden = ro_forbidden.join("repo");
                let missing_under_timed_out = ro_timed_out.join("repo");

                for (label, path) in [
                    ("existing-readonly", ro_existing.as_path()),
                    ("missing-under-readonly-parent", missing_under_ro.as_path()),
                    ("keyword-forbidden", missing_under_forbidden.as_path()),
                    ("keyword-timed-out", missing_under_timed_out.as_path()),
                ] {
                    let dest = sftp_destination(label, &rig.server, path);
                    let err = rig
                        .daemon
                        .client
                        .add_destination(&dest, "init", &strong_password(), &no_secrets())
                        .expect_err("AddDestination must fail for non-writable path");
                    let dbus_err = KesticDbusError::from(err);
                    assert_eq!(
                        dbus_err.code(),
                        ServiceErrorCode::NotWritable,
                        "{} ({label}): {:?}",
                        variant.label,
                        dbus_err.description()
                    );
                    assert!(!path.join("config").exists());
                }

                let config = kestic_test_support::config::load_config(&rig.daemon.config_path);
                assert_eq!(config.map_or(0, |c| c.destinations.len()), 0);

                set_mode(&ro_existing, 0o755);
                set_mode(&ro_parent, 0o755);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-21-2 (#213, FR-15) (a), (c): SFTP connection test for writable paths (existing folder,
/// nested non-existent folder, symlink to writable folder) succeeds without leaving files behind.
#[test]
fn ac_m6_21_2_sftp_connection_test_writable_paths_leave_no_files() {
    run_isolated_test(
        "ac_m6_21_2_sftp_connection_test_writable_paths_leave_no_files",
        "KESTIC_M6_21_2_RW_INNER",
        |root| {
            let rig = SftpDaemonRig::start(root, &latest_variant(), "M6S21ProbeRw");
            let writable_dir = rig.dir.join("writable");
            fs::create_dir_all(&writable_dir).expect("mkdir writable");
            trust_sftp_host_key(
                &rig.daemon.client,
                &sftp_destination("Anchor", &rig.server, &writable_dir),
                "init",
            );

            let res_ok = rig
                .daemon
                .client
                .test_destination_connection(
                    &sftp_destination("Writable", &rig.server, &writable_dir),
                    "init",
                    "",
                    &no_secrets(),
                )
                .expect("TestDestinationConnection writable");
            assert!(res_ok.ok, "(c) expected ok: {res_ok:?}");
            assert_eq!(res_ok.error_kind, None);
            assert_eq!(fs::read_dir(&writable_dir).expect("read_dir").count(), 0);

            let nested = writable_dir.join("new-sub").join("repo");
            let res_nested = rig
                .daemon
                .client
                .test_destination_connection(
                    &sftp_destination("Nested", &rig.server, &nested),
                    "init",
                    "",
                    &no_secrets(),
                )
                .expect("TestDestinationConnection nested writable");
            assert!(res_nested.ok, "(c) expected ok for nested: {res_nested:?}");
            assert!(!writable_dir.join("new-sub").exists());
            assert_eq!(fs::read_dir(&writable_dir).expect("read_dir").count(), 0);

            let link_target = rig.dir.join("link-target");
            fs::create_dir_all(&link_target).expect("mkdir link-target");
            let link_to_rw = writable_dir.join("link-to-rw");
            symlink(&link_target, &link_to_rw).expect("symlink rw");
            let res_symlink_ok = rig
                .daemon
                .client
                .test_destination_connection(
                    &sftp_destination("SymlinkWritable", &rig.server, &link_to_rw.join("repo")),
                    "init",
                    "",
                    &no_secrets(),
                )
                .expect("TestDestinationConnection symlink writable");
            assert!(res_symlink_ok.ok);
            assert_eq!(fs::read_dir(&link_target).expect("read_dir").count(), 0);
            fs::remove_file(&link_to_rw).expect("cleanup symlink");
            rig.daemon.stop();
        },
    );
}

/// AC-M6-21-2 (#213, FR-15) (b): SFTP connection test for non-writable paths (read-only dir,
/// under read-only parent, regular file, chmod 0000, dangling/loop/ro-target symlinks) reports
/// `not_writable`.
#[test]
fn ac_m6_21_2_sftp_connection_test_non_writable_paths_report_not_writable() {
    run_isolated_test(
        "ac_m6_21_2_sftp_connection_test_non_writable_paths_report_not_writable",
        "KESTIC_M6_21_2_RO_INNER",
        |root| {
            let rig = SftpDaemonRig::start(root, &latest_variant(), "M6S21ProbeRo");
            let writable_dir = rig.dir.join("writable");
            fs::create_dir_all(&writable_dir).expect("mkdir writable");
            trust_sftp_host_key(
                &rig.daemon.client,
                &sftp_destination("Anchor", &rig.server, &writable_dir),
                "init",
            );

            let ro_dir = rig.dir.join("ro-dir");
            let ro_parent = rig.dir.join("ro-parent");
            let under_ro = ro_parent.join("sub").join("repo");
            let file_path = writable_dir.join("not-a-dir");
            let blocked_dir = rig.dir.join("blocked-dir");
            let blocked_forbidden = rig.dir.join("forbidden-000");
            for dir in [&ro_dir, &ro_parent, &blocked_dir, &blocked_forbidden] {
                fs::create_dir_all(dir).expect("mkdir");
            }
            fs::write(&file_path, b"file").expect("write file");

            let dangling_link = writable_dir.join("dangling");
            symlink("/nonexistent_kestic_sftp_target", &dangling_link).expect("dangling symlink");
            let loop_link = writable_dir.join("loop");
            symlink("loop", &loop_link).expect("loop symlink");
            let loop_sub = loop_link.join("repo");
            let link_to_ro_missing = writable_dir.join("link-to-ro-missing");
            symlink(ro_dir.join("missing_sub"), &link_to_ro_missing).expect("ro-missing symlink");

            let _restore = RestoreModeGuard(vec![
                ro_dir.clone(),
                ro_parent.clone(),
                blocked_dir.clone(),
                blocked_forbidden.clone(),
            ]);
            set_mode(&ro_dir, 0o555);
            set_mode(&ro_parent, 0o555);
            set_mode(&blocked_dir, 0o000);
            set_mode(&blocked_forbidden, 0o000);

            for (label, path) in [
                ("ro-dir", ro_dir.as_path()),
                ("under-ro-parent", under_ro.as_path()),
                ("regular-file", file_path.as_path()),
                ("chmod-0000", blocked_dir.as_path()),
                ("chmod-0000-forbidden", blocked_forbidden.as_path()),
                ("dangling-symlink", dangling_link.as_path()),
                ("loop-symlink", loop_link.as_path()),
                ("loop-symlink-sub", loop_sub.as_path()),
                ("symlink-to-ro-missing", link_to_ro_missing.as_path()),
            ] {
                let dest = sftp_destination(label, &rig.server, path);
                let res = rig
                    .daemon
                    .client
                    .test_destination_connection(&dest, "init", "", &no_secrets())
                    .expect("TestDestinationConnection non-writable");
                assert!(!res.ok, "({label}): (b) must fail: {res:?}");
                assert_eq!(
                    res.error_kind,
                    Some(ConnectionTestCode::NotWritable),
                    "({label}): (b) expected not_writable, got {res:?}"
                );
            }

            set_mode(&ro_dir, 0o755);
            set_mode(&ro_parent, 0o755);
            set_mode(&blocked_dir, 0o755);
            rig.daemon.stop();
        },
    );
}
