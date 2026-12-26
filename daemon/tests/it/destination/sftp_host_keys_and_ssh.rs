// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! SFTP host-key trust, replacement, isolation, SSH config resolution, and SFTP error codes
//! (`AC-M5-01-4`, `AC-M5-01-7`, `AC-M5-01-8`, `AC-M6-20-2`, `AC-M6-20-3`, `AC-M6-62-1`,
//! `AC-M6-62-2`, `AC-M6-62-4`).

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fakes::StdFakes;
use common::fixtures::{
    SftpDaemonRig, sftp_destination, trust_sftp_host_key, trust_sftp_host_key_if_unknown,
};
use common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, restic_variants_latest,
};
use common::restic_spy::ResticWrapper;
use common::run_isolated_test;
use common::state_wait::{assert_dbus_error_name, backup_summary, dest_summary, wait_for_state};
use kestic_core::clock::FakeClock;
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::{Backup, BackupId, Destination, DestinationKind, RunKind, Source};
use kestic_daemon::dbus_api::{
    BackendSecrets, ConnectionTestResultDto, HostKeyDto, KesticDbusError,
};
use kestic_i18n::codes::{ConnectionTestCode, ErrorKind, ServiceErrorCode};
use kestic_i18n::messages::{UiText, connection_test_text};
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::sftp_server::{
    SftpServerGuard, fingerprint_of_key_line as fingerprint, public_key,
};
use kestic_test_support::wait::wait_for_value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const T0: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

struct SftpRig {
    daemon: TestDaemon,
    wrapper: ResticWrapper,
    server: SftpServerGuard,
    dir: PathBuf,
    ssh_config: PathBuf,
    restic_bin: PathBuf,
}

fn start_sftp_rig(root: &Path, variant: &ResticVariant, base: &str) -> SftpRig {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let dir = root.join(&sub);
    let server = SftpServerGuard::start(&dir.join("sshd"));
    let ssh_config = dir.join("ssh_config_daemon");
    fs::copy(&server.ssh_config, &ssh_config).expect("copy ssh_config");
    let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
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
        dir,
        ssh_config,
        restic_bin: variant.bin.clone(),
    }
}

fn paths() -> KnownHostsPaths {
    KnownHostsPaths::from_env().expect("known_hosts paths of the test")
}

fn read(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

fn no_secrets() -> BackendSecrets {
    BackendSecrets::default()
}

impl SftpRig {
    fn use_ssh_config(&self, source: &Path) {
        fs::copy(source, &self.ssh_config).expect("swap ssh_config");
    }

    fn destination(&self, name: &str, repo: &str) -> Destination {
        sftp_destination(name, &self.server, &self.dir.join(repo))
    }

    fn connect_template(&self, dest: &Destination, repo: &str) {
        trust_sftp_host_key(&self.daemon.client, dest, "init");
        let tpl = copy_template_repo(&self.restic_bin, &self.dir.join(repo));
        self.daemon
            .client
            .add_destination(dest, "connect", &tpl.password, &no_secrets())
            .expect("AddDestination connect");
    }

    fn configured_destinations(&self) -> usize {
        kestic_test_support::config::load_config(&self.daemon.config_path)
            .map_or(0, |config| config.destinations.len())
    }
}

impl SftpDaemonRig {
    fn repo_destination(&self) -> Destination {
        sftp_destination("NAS", &self.server, &self.dir.join("repo"))
    }

    fn test_connection(&self, dest: &Destination) -> ConnectionTestResultDto {
        self.daemon
            .client
            .test_destination_connection(dest, "init", "", &no_secrets())
            .expect("TestDestinationConnection")
    }

    fn add_backup(&self, dest: &Destination) -> BackupId {
        trust_sftp_host_key(&self.daemon.client, dest, "init");
        self.daemon
            .client
            .add_destination(dest, "init", &strong_password(), &no_secrets())
            .expect("AddDestination");
        let src = self.dir.join("src");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::write(src.join("file.txt"), "content").expect("write file");
        let backup =
            Backup::new("Documents", Source::folder(&src), dest.id.clone()).expect("valid backup");
        BackupId::parse(self.daemon.client.add_backup(&backup).expect("AddBackup"))
            .expect("backup id")
    }

    fn run(&self, backup: &BackupId) -> Option<ErrorKind> {
        let client = &self.daemon.client;
        let run_id = client.start_backup(backup.as_str()).expect("StartBackup");
        let state = wait_for_state(client, Duration::from_secs(60), "run ended", |s| {
            let b = backup_summary(s, backup);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|r| r.id().as_str() == run_id)
        });
        backup_summary(&state, backup).error_kind
    }

    fn changed_offer(&self, dest: &Destination) -> HostKeyDto {
        let tested = self.test_connection(dest);
        assert_eq!(tested.error_kind, Some(ConnectionTestCode::HostKeyChanged));
        *tested.host_key.expect("replacement offered")
    }
}

fn seed_user_known_hosts(p: &KnownHostsPaths) -> Option<Vec<u8>> {
    fs::create_dir_all(p.user.parent().expect("~/.ssh")).expect("mkdir ~/.ssh");
    fs::write(
        &p.user,
        "elsewhere.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDs3azM0A+L/eWx8w8fjCWEg9C28yO26W7PfAf94XvHq\n",
    )
    .expect("write ~/.ssh/known_hosts");
    read(&p.user)
}

/// AC-M5-01-4 (FR-01, P24): unknown host key shows type + SHA256 fingerprint, only confirmation
/// writes it into Kestic's `known_hosts`, and `~/.ssh/known_hosts` never changes.
#[test]
fn ac_m5_01_4_unknown_host_key_is_trusted_only_into_kestics_file() {
    run_isolated_test(
        "ac_m5_01_4_unknown_host_key_is_trusted_only_into_kestics_file",
        "KESTIC_M5_01_4_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_sftp_rig(root, &variant, "M5SftpD");
                let p = paths();
                fs::create_dir_all(p.user.parent().expect("~/.ssh")).expect("mkdir ~/.ssh");
                fs::write(&p.user, "other.example.org ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOtherHostKeyOnlyForTheTest\n")
                    .expect("write ~/.ssh/known_hosts");
                let user_before = read(&p.user);
                let _ = fs::remove_file(&p.kestic);
                let dest = rig.destination("NAS", "repo");
                let client = &rig.daemon.client;

                let tested = client
                    .test_destination_connection(&dest, "init", "", &no_secrets())
                    .expect("TestDestinationConnection");
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::UnknownHostKey));
                let key = tested.host_key.expect("(a) host key to confirm");
                assert_eq!(key.key_type, "ssh-ed25519");
                let fp_out = Command::new("ssh-keygen")
                    .args(["-l", "-E", "sha256", "-f"])
                    .arg(rig.dir.join("sshd").join("host_key.pub"))
                    .output()
                    .expect("ssh-keygen -l");
                let expected_fp = String::from_utf8_lossy(&fp_out.stdout)
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                assert!(expected_fp.starts_with("SHA256:"));
                assert_eq!(key.fingerprint_sha256, expected_fp);

                let err = client
                    .add_destination(&dest, "init", &strong_password(), &no_secrets())
                    .expect_err("AddDestination without trust");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.HostKeyUnknown");
                assert_eq!(read(&p.kestic), None);
                assert_eq!(rig.configured_destinations(), 0);
                assert!(rig.wrapper.of('S', "init").is_empty());

                client
                    .trust_host_key(&key.host_key_id)
                    .expect("TrustHostKey");
                let written = fs::read_to_string(&p.kestic).expect("(b) Kestic's known_hosts");
                assert_eq!(
                    written.lines().collect::<Vec<_>>(),
                    vec![rig.server.known_hosts_line().as_str()]
                );
                let again = client
                    .test_destination_connection(&dest, "init", "", &no_secrets())
                    .expect("TestDestinationConnection after trust");
                assert!(again.ok);
                let tpl = copy_template_repo(&variant.bin, &rig.dir.join("repo"));
                client
                    .add_destination(&dest, "connect", &tpl.password, &no_secrets())
                    .expect("AddDestination after trust");
                assert_eq!(read(&p.user), user_before);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-7 (FR-01, P24): changed host key in Kestic's file or `~/.ssh/known_hosts` stops
/// connection test, backup run, and maintenance run without starting restic.
#[test]
fn ac_m5_01_7_changed_host_key_stops_test_and_run_without_restic() {
    run_isolated_test(
        "ac_m5_01_7_changed_host_key_stops_test_and_run_without_restic",
        "KESTIC_M5_01_7_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_sftp_rig(root, &variant, "M5SftpF");
                let p = paths();
                let dest = rig.destination("NAS", "repo");
                rig.connect_template(&dest, "repo");
                let src = rig.dir.join("src");
                fs::create_dir_all(&src).expect("mkdir src");
                let backup = Backup::new("Documents", Source::folder(&src), dest.id.clone())
                    .expect("valid backup");
                let backup_id =
                    BackupId::parse(rig.daemon.client.add_backup(&backup).expect("AddBackup"))
                        .expect("backup id");
                fs::create_dir_all(p.user.parent().expect("~/.ssh")).expect("mkdir ~/.ssh");
                let other = format!("{}\n", rig.server.other_key_line());
                let probe = rig.destination("Other", "other");
                let client = &rig.daemon.client;

                for (changed_file, other_file) in [(&p.kestic, &p.user), (&p.user, &p.kestic)] {
                    fs::write(changed_file, &other).expect("write the other key");
                    let _ = fs::remove_file(other_file);
                    let before = (read(&p.kestic), read(&p.user));
                    let restic_before = rig.wrapper.started_repo_count();

                    let tested = client
                        .test_destination_connection(&probe, "init", "", &no_secrets())
                        .expect("TestDestinationConnection");
                    assert_eq!(tested.error_kind, Some(ConnectionTestCode::HostKeyChanged));
                    assert_eq!(tested.detail, changed_file.to_string_lossy());
                    let UiText::Message(message) =
                        connection_test_text(tested.ok, tested.error_kind, &tested.detail)
                    else {
                        panic!("(a) a raw text instead of the message");
                    };
                    assert!(
                        message
                            .english()
                            .starts_with("The server identifies itself differently than before.")
                    );
                    if changed_file == &p.kestic {
                        let offer = tested.host_key.as_ref().expect("(b) replacement offered");
                        assert!(offer.old_fingerprint_sha256.is_some());
                        let err = client
                            .trust_host_key(&offer.host_key_id)
                            .expect_err("(b) TrustHostKey must refuse replacement");
                        assert_eq!(
                            KesticDbusError::from(err).code(),
                            ServiceErrorCode::NotFound
                        );
                    } else {
                        assert_eq!(tested.host_key, None);
                    }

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
                    assert_eq!(summary.error_kind, Some(ErrorKind::HostKeyChanged));
                    assert!(
                        summary
                            .error_detail
                            .as_deref()
                            .is_some_and(|d| d.contains(&*changed_file.to_string_lossy()))
                    );

                    let maintenance = client
                        .run_destination_maintenance(dest.id.as_str())
                        .expect("RunDestinationMaintenance");
                    wait_for_state(client, Duration::from_secs(30), "maintenance ended", |s| {
                        dest_summary(s, &dest.id)
                            .last_maintenance_run
                            .as_ref()
                            .is_some_and(|r| r.id().as_str() == maintenance)
                            && !dest_summary(s, &dest.id).maintenance_running
                    });
                    let detail = client.get_run_detail(&maintenance).expect("GetRunDetail");
                    assert_eq!(detail.error_kind, Some(ErrorKind::HostKeyChanged));
                    let state = client.get_state().expect("GetState");
                    assert!(dest_summary(&state, &dest.id).availability.reachable);
                    assert_eq!((read(&p.kestic), read(&p.user)), before);
                    assert_eq!(rig.wrapper.started_repo_count(), restic_before);
                }
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-8 (FR-01, FR-56): removing the first of two SFTP destinations on the same host
/// keeps the host line in Kestic's `known_hosts`; removing the second removes it.
#[test]
fn ac_m5_01_8_host_line_goes_with_the_last_destination_on_the_server() {
    run_isolated_test(
        "ac_m5_01_8_host_line_goes_with_the_last_destination_on_the_server",
        "KESTIC_M5_01_8_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let rig = start_sftp_rig(root, &variant, "M5SftpG");
                let p = paths();
                let first = rig.destination("NAS", "first");
                let second = rig.destination("NAS 2", "second");
                rig.connect_template(&first, "first");
                let tpl2 = copy_template_repo(&variant.bin, &rig.dir.join("second"));
                rig.daemon
                    .client
                    .add_destination(&second, "connect", &tpl2.password, &no_secrets())
                    .expect("AddDestination second");
                fs::create_dir_all(p.user.parent().expect("~/.ssh")).expect("mkdir ~/.ssh");
                fs::write(&p.user, format!("{}\n", rig.server.known_hosts_line()))
                    .expect("write ~/.ssh/known_hosts");
                let user_before = read(&p.user);
                let line = rig.server.known_hosts_line();
                let kestic_lines = || {
                    fs::read_to_string(&p.kestic)
                        .unwrap_or_default()
                        .lines()
                        .map(ToOwned::to_owned)
                        .collect::<Vec<_>>()
                };
                assert_eq!(kestic_lines(), vec![line.clone()]);

                rig.daemon
                    .client
                    .remove_destination(first.id.as_str())
                    .expect("RemoveDestination first");
                assert_eq!(kestic_lines(), vec![line]);
                assert_eq!(read(&p.user), user_before);

                rig.daemon
                    .client
                    .remove_destination(second.id.as_str())
                    .expect("RemoveDestination second");
                assert!(kestic_lines().is_empty());
                assert_eq!(read(&p.user), user_before);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-01-8 (a): removing the only saved destination while an `AddDestination` on the same
/// server is still running keeps the `known_hosts` line for the new destination.
#[test]
fn ac_m5_01_8_line_stays_for_a_destination_added_meanwhile() {
    run_isolated_test(
        "ac_m5_01_8_line_stays_for_a_destination_added_meanwhile",
        "KESTIC_M5_01_8_ADD_INNER",
        |root| {
            let rig = start_sftp_rig(root, &latest_variant(), "M5SftpR");
            let p = paths();
            let first = rig.destination("NAS", "first");
            let second = rig.destination("NAS 2", "second");
            rig.connect_template(&first, "first");
            let line = rig.server.known_hosts_line();
            let kestic_lines = || {
                fs::read_to_string(&p.kestic)
                    .unwrap_or_default()
                    .lines()
                    .map(ToOwned::to_owned)
                    .collect::<Vec<_>>()
            };
            assert_eq!(kestic_lines(), vec![line.clone()]);
            let inits_before = rig.wrapper.of('S', "init").len();
            rig.wrapper.hold("init");
            let client = rig.daemon.client.clone();
            let adding = std::thread::spawn(move || {
                client.add_destination(&second, "init", &strong_password(), &no_secrets())
            });
            rig.wrapper
                .wait_for('S', "init", inits_before + 1, Duration::from_secs(30));

            rig.daemon
                .client
                .remove_destination(first.id.as_str())
                .expect("RemoveDestination first");
            rig.wrapper.release("init");
            adding
                .join()
                .expect("AddDestination thread")
                .expect("AddDestination second");
            assert_eq!(kestic_lines(), vec![line]);
            rig.daemon.stop();
        },
    );
}

/// AC-M5-01-7 (a)–(d): server showing only a new key type counts as changed and offers replacement.
#[test]
fn m5_01_server_with_only_a_new_key_type_counts_as_changed() {
    run_isolated_test(
        "m5_01_server_with_only_a_new_key_type_counts_as_changed",
        "KESTIC_M5_01_NEWTYPE_INNER",
        |root| {
            let variant = latest_variant();
            let rig = start_sftp_rig(root, &variant, "M5SftpH");
            let p = paths();
            let dest = rig.destination("NAS", "repo");
            rig.connect_template(&dest, "repo");
            let src = rig.dir.join("src");
            fs::create_dir_all(&src).expect("mkdir src");
            let backup = Backup::new("Documents", Source::folder(&src), dest.id.clone())
                .expect("valid backup");
            let backup_id =
                BackupId::parse(rig.daemon.client.add_backup(&backup).expect("AddBackup"))
                    .expect("backup id");

            let ecdsa = rig.dir.join("old_ecdsa_key");
            let generated = Command::new("ssh-keygen")
                .args(["-q", "-t", "ecdsa", "-N", "", "-f"])
                .arg(&ecdsa)
                .status()
                .expect("ssh-keygen ecdsa");
            assert!(generated.success());
            let old_line = format!("{} {}", rig.server.known_hosts_name(), public_key(&ecdsa));
            fs::create_dir_all(p.kestic.parent().expect("kestic data")).expect("mkdir");
            fs::write(&p.kestic, format!("{old_line}\n")).expect("write old ecdsa line");
            let before = read(&p.kestic);
            let restic_before = rig.wrapper.started_repo_count();

            let tested = rig
                .daemon
                .client
                .test_destination_connection(&dest, "init", "", &no_secrets())
                .expect("TestDestinationConnection");
            assert_eq!(tested.error_kind, Some(ConnectionTestCode::HostKeyChanged));
            assert_eq!(tested.detail, p.kestic.to_string_lossy());
            let offer = tested.host_key.as_ref().expect("(b) replacement offered");
            assert_eq!(offer.key_type, "ssh-ed25519");
            assert_eq!(offer.old_key_type.as_deref(), Some("ecdsa-sha2-nistp256"));
            let err = rig
                .daemon
                .client
                .trust_host_key(&offer.host_key_id)
                .expect_err("(b) TrustHostKey must refuse replacement");
            assert_eq!(
                KesticDbusError::from(err).code(),
                ServiceErrorCode::NotFound
            );
            assert_eq!(read(&p.kestic), before);
            assert_eq!(rig.wrapper.started_repo_count(), restic_before);

            let run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            let state = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "run ended",
                |s| {
                    let b = backup_summary(s, &backup_id);
                    b.active_run.is_none()
                        && b.last_run
                            .as_ref()
                            .is_some_and(|r| r.id().as_str() == run_id)
                },
            );
            let summary = backup_summary(&state, &backup_id);
            assert_eq!(summary.error_kind, Some(ErrorKind::HostKeyChanged));
            assert!(
                summary
                    .error_detail
                    .as_deref()
                    .is_some_and(|d| d.contains(&*p.kestic.to_string_lossy()))
            );
            assert_eq!(read(&p.kestic), before);
            assert_eq!(rig.wrapper.started_repo_count(), restic_before);
            rig.daemon.stop();
        },
    );
}

/// M5-S01: `ssh -G` resolves `HostName` and `HostKeyAlias`; `ProxyJump` gets `jump_host_unsupported`.
#[test]
fn m5_01_hosts_resolve_through_the_ssh_configuration() {
    run_isolated_test(
        "m5_01_hosts_resolve_through_the_ssh_configuration",
        "KESTIC_M5_01_SSHCONFIG_INNER",
        |root| {
            let variant = latest_variant();
            let rig = start_sftp_rig(root, &variant, "M5SftpI");
            let p = paths();
            let config = rig.dir.join("ssh_config_aliases");
            fs::write(
                &config,
                format!(
                    "Host nas-alias\n  HostName 127.0.0.1\n  HostKeyAlias mynas\n\
                     Host nas-plain\n  HostName 127.0.0.1\n\
                     Host behind-gateway\n  ProxyJump gateway.invalid\n{}",
                    fs::read_to_string(&rig.server.ssh_config).expect("read test ssh_config")
                ),
            )
            .expect("write ssh_config");
            rig.use_ssh_config(&config);
            let client = &rig.daemon.client;
            let with_host = |name: &str, host: &str| {
                let mut dest = rig.destination(name, "repo");
                if let DestinationKind::Sftp { host: h, .. } = &mut dest.kind {
                    *h = host.to_string();
                }
                dest
            };

            let alias = with_host("NAS", "nas-alias");
            rig.connect_template(&alias, "repo");
            let written = fs::read_to_string(&p.kestic).expect("known_hosts");
            assert_eq!(
                written.lines().collect::<Vec<_>>(),
                vec![format!("mynas {}", rig.server.host_key).as_str()]
            );

            let mut plain = rig.destination("NAS plain", "repo-plain");
            if let DestinationKind::Sftp { host, .. } = &mut plain.kind {
                *host = "nas-plain".to_string();
            }
            let address = rig.destination("NAS address", "repo-address");
            rig.connect_template(&address, "repo-address");
            let tpl_plain = copy_template_repo(&variant.bin, &rig.dir.join("repo-plain"));
            client
                .add_destination(&plain, "connect", &tpl_plain.password, &no_secrets())
                .expect("AddDestination under alias");
            let line = rig.server.known_hosts_line();
            let has_line = || {
                fs::read_to_string(&p.kestic)
                    .unwrap_or_default()
                    .lines()
                    .any(|l| l == line)
            };
            assert!(has_line());
            client
                .remove_destination(plain.id.as_str())
                .expect("RemoveDestination alias");
            assert!(has_line());
            client
                .remove_destination(address.id.as_str())
                .expect("RemoveDestination address");
            assert!(!has_line());

            let mut local = rig.destination("Local", "repo-local");
            if let DestinationKind::Sftp { host, .. } = &mut local.kind {
                *host = "localhost".to_string();
            }
            let tested = client
                .test_destination_connection(&local, "init", "", &no_secrets())
                .expect("TestDestinationConnection localhost");
            assert_eq!(tested.error_kind, Some(ConnectionTestCode::UnknownHostKey));
            let key = tested.host_key.expect("key of localhost");
            client
                .trust_host_key(&key.host_key_id)
                .expect("TrustHostKey localhost");
            let again = client
                .test_destination_connection(&local, "init", "", &no_secrets())
                .expect("TestDestinationConnection localhost after trust");
            assert!(again.ok);

            let jumped = with_host("Behind", "behind-gateway");
            let tested = client
                .test_destination_connection(&jumped, "init", "", &no_secrets())
                .expect("TestDestinationConnection");
            assert_eq!(
                tested.error_kind,
                Some(ConnectionTestCode::JumpHostUnsupported)
            );
            let err = client
                .add_destination(&jumped, "init", &strong_password(), &no_secrets())
                .expect_err("AddDestination behind a jump host");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(rig.configured_destinations(), 1);
            rig.daemon.stop();
        },
    );
}

/// M5-S01 (AC-M5-01-7): scheduled maintenance with a changed host key is a permanent error (no retry).
#[test]
fn m5_01_scheduled_maintenance_with_a_changed_key_is_a_permanent_error() {
    const FRIDAY: OffsetDateTime = datetime!(2026-12-04 10:59:30 UTC);
    const SUNDAY_1200: OffsetDateTime = datetime!(2026-12-06 11:00:05 UTC);
    run_isolated_test(
        "m5_01_scheduled_maintenance_with_a_changed_key_is_a_permanent_error",
        "KESTIC_M5_01_SCHEDMAINT_INNER",
        |root| {
            let fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let sub = variant.sub("M5SftpK");
                let server = SftpServerGuard::start(&root.join(&sub).join("sshd"));
                let ssh_config = server.ssh_config.clone();
                let rig = DaemonRig::start(root, &variant, "M5SftpK", FRIDAY, |opts| {
                    opts.ssh_config = Some(ssh_config);
                });
                let client = &rig.daemon.client;
                let p = paths();
                let repo_dir = root.join(&sub).join("repo");
                let tpl = copy_template_repo(&variant.bin, &repo_dir);
                let dest = sftp_destination("NAS", &server, &repo_dir);
                trust_sftp_host_key(client, &dest, "connect");
                client
                    .add_destination(&dest, "connect", &tpl.password, &no_secrets())
                    .expect("AddDestination");
                fs::write(&p.kestic, format!("{}\n", server.other_key_line()))
                    .expect("write the other key");
                fakes.notif.clear();
                let restic_before = rig.wrapper.started_repo_count();

                rig.clock.set(SUNDAY_1200);
                let ended = wait_for_state(client, Duration::from_secs(40), "maintenance", |s| {
                    let d = dest_summary(s, &dest.id);
                    !d.maintenance_running && d.last_maintenance_run.is_some()
                });
                let run = dest_summary(&ended, &dest.id)
                    .last_maintenance_run
                    .clone()
                    .expect("maintenance run");
                let detail = client
                    .get_run_detail(run.id().as_str())
                    .expect("GetRunDetail");
                assert_eq!(detail.error_kind, Some(ErrorKind::HostKeyChanged));
                assert_eq!(rig.wrapper.started_repo_count(), restic_before);
                wait_for_value(
                    Duration::from_secs(10),
                    "the alert «Maintenance failed»",
                    || fakes.notif.snapshot(),
                    |all| all.iter().any(|n| n.summary.contains("Maintenance failed")),
                );

                rig.clock.set(SUNDAY_1200 + time::Duration::hours(2));
                rig.clock.wait_ticks(2);
                let later = client.get_state().expect("GetState");
                let maintenance_runs = later
                    .recent_runs
                    .iter()
                    .filter(|r| {
                        r.destination_id() == &dest.id && matches!(r.kind(), RunKind::Maintenance)
                    })
                    .count();
                assert_eq!(maintenance_runs, 1);
                assert_eq!(rig.wrapper.started_repo_count(), restic_before);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-62-1 (FR-01, P24): changed host key in Kestic's `known_hosts` is offered for replacement.
#[test]
fn ac_m6_62_1_changed_key_is_offered_for_replacement() {
    run_isolated_test(
        "ac_m6_62_1_changed_key_is_offered_for_replacement",
        "KESTIC_M6_62_1_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let mut rig = SftpDaemonRig::start(root, &variant, "M6HostKeyA");
                let p = paths();
                let user_before = seed_user_known_hosts(&p);
                let dest = rig.repo_destination();
                let backup = rig.add_backup(&dest);
                let old_key = rig.server.host_key.clone();
                rig.server.change_host_key();
                let kestic_before = read(&p.kestic);
                let restic_before = rig.wrapper.started_repo_count();

                assert_eq!(rig.run(&backup), Some(ErrorKind::HostKeyChanged));
                assert_eq!(rig.wrapper.started_repo_count(), restic_before);

                let tested = rig.test_connection(&dest);
                assert_eq!(tested.error_kind, Some(ConnectionTestCode::HostKeyChanged));
                assert_eq!(tested.detail, p.kestic.to_string_lossy());
                let offer = tested.host_key.expect("(b) replacement offered");
                assert_eq!(offer.host, "127.0.0.1");
                assert_eq!(offer.port, rig.server.port);
                assert_eq!(offer.key_type, "ssh-ed25519");
                assert_eq!(offer.fingerprint_sha256, fingerprint(&rig.server.host_key));
                assert_eq!(offer.old_key_type.as_deref(), Some("ssh-ed25519"));
                assert_eq!(offer.old_fingerprint_sha256, Some(fingerprint(&old_key)));
                assert!(!offer.host_key_id.is_empty());

                assert_eq!(read(&p.kestic), kestic_before);
                assert_eq!(read(&p.user), user_before);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-62-2 (FR-01, P24): after `ReplaceHostKey`, Kestic's `known_hosts` has the confirmed key,
/// the next run works, and `~/.ssh/known_hosts` stays unchanged.
#[test]
fn ac_m6_62_2_confirmed_key_lets_the_next_run_work() {
    run_isolated_test(
        "ac_m6_62_2_confirmed_key_lets_the_next_run_work",
        "KESTIC_M6_62_2_INNER",
        |root| {
            let variant = latest_variant();
            let mut rig = SftpDaemonRig::start(root, &variant, "M6HostKeyB");
            let p = paths();
            let user_before = seed_user_known_hosts(&p);
            let dest = rig.repo_destination();
            let backup = rig.add_backup(&dest);
            rig.server.change_host_key();
            assert_eq!(rig.run(&backup), Some(ErrorKind::HostKeyChanged));
            let offer = rig.changed_offer(&dest);

            rig.daemon
                .client
                .replace_host_key(&offer.host_key_id)
                .expect("ReplaceHostKey");

            let kestic = fs::read_to_string(&p.kestic).expect("Kestic's known_hosts");
            assert_eq!(
                kestic,
                format!(
                    "{} {}\n",
                    rig.server.known_hosts_name(),
                    rig.server.host_key
                )
            );
            assert_eq!(rig.run(&backup), None);
            assert_eq!(read(&p.user), user_before);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-62-4 (e) (FR-01, P24): `ReplaceHostKey` refuses unknown, new, used, and expired ids.
#[test]
fn ac_m6_62_4_replace_host_key_refuses_stale_offers() {
    run_isolated_test(
        "ac_m6_62_4_replace_host_key_refuses_stale_offers",
        "KESTIC_M6_62_4_INNER",
        |root| {
            let variant = latest_variant();
            let mut rig = SftpDaemonRig::start_with_clock(
                root,
                &variant,
                "M6HostKeyC",
                Some(Arc::new(FakeClock::new(T0))),
            );
            let clock = rig.clock.clone().expect("fake clock");
            let p = paths();
            let dest = rig.repo_destination();
            let client = &rig.daemon.client;
            let not_found = |err: zbus::Error, case: &str| {
                assert_eq!(
                    KesticDbusError::from(err).code(),
                    ServiceErrorCode::NotFound,
                    "{case}"
                );
            };

            not_found(
                client.replace_host_key("unknown").expect_err("unknown id"),
                "unknown id",
            );
            let unknown = rig.test_connection(&dest);
            let new_key = unknown.host_key.expect("key of the unknown server");
            not_found(
                client
                    .replace_host_key(&new_key.host_key_id)
                    .expect_err("id of a new key"),
                "id of a new key",
            );
            assert_eq!(read(&p.kestic), None);
            client
                .trust_host_key(&new_key.host_key_id)
                .expect("TrustHostKey");

            rig.server.change_host_key();
            let client = &rig.daemon.client;
            let offer = rig.changed_offer(&dest);
            let before = read(&p.kestic);
            not_found(
                client
                    .trust_host_key(&offer.host_key_id)
                    .expect_err("TrustHostKey with a replacement"),
                "TrustHostKey with a replacement",
            );
            assert_eq!(read(&p.kestic), before);

            clock.advance(Duration::from_secs(601));
            not_found(
                client
                    .replace_host_key(&offer.host_key_id)
                    .expect_err("expired id"),
                "expired id",
            );
            assert_eq!(read(&p.kestic), before);

            let offer = rig.changed_offer(&dest);
            client
                .replace_host_key(&offer.host_key_id)
                .expect("ReplaceHostKey");
            let replaced = read(&p.kestic);
            not_found(
                client
                    .replace_host_key(&offer.host_key_id)
                    .expect_err("second confirmation"),
                "second confirmation",
            );
            assert_eq!(read(&p.kestic), replaced);
            rig.daemon.stop();
        },
    );
}

/// Host-key offers are isolated between two separate daemon instances.
#[test]
fn two_daemons_have_isolated_host_key_offers() {
    run_isolated_test(
        "two_daemons_have_isolated_host_key_offers",
        "KESTIC_HOST_KEY_ISOLATION_INNER",
        |root| {
            let variant = latest_variant();
            let mut rig_a = SftpDaemonRig::start(root, &variant, "HostKeyIsoA");
            let sub_b = variant.sub("HostKeyIsoB");
            let bus_b = variant.bus_name("HostKeyIsoB");
            let daemon_b = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    ssh_config: Some(rig_a.server.ssh_config.clone()),
                    ..TestDaemonOpts::on_request(&sub_b, &bus_b, &rig_a.wrapper.path)
                },
            );
            let dest = rig_a.repo_destination();
            let not_found = |err: zbus::Error, case: &str| {
                assert_eq!(
                    KesticDbusError::from(err).code(),
                    ServiceErrorCode::NotFound,
                    "{case}"
                );
            };

            let unknown = rig_a.test_connection(&dest);
            let new_key = unknown.host_key.expect("new host key offer");
            not_found(
                daemon_b
                    .client
                    .trust_host_key(&new_key.host_key_id)
                    .expect_err("daemon_b must reject daemon_a's new offer"),
                "daemon_b new offer",
            );
            rig_a
                .daemon
                .client
                .trust_host_key(&new_key.host_key_id)
                .expect("daemon_a accepts its own new offer");

            rig_a.server.change_host_key();
            let offer = rig_a.changed_offer(&dest);
            not_found(
                daemon_b
                    .client
                    .replace_host_key(&offer.host_key_id)
                    .expect_err("daemon_b must reject daemon_a's replacement offer"),
                "daemon_b replacement offer",
            );
            rig_a
                .daemon
                .client
                .replace_host_key(&offer.host_key_id)
                .expect("daemon_a accepts its own replacement offer");

            daemon_b.stop();
            rig_a.daemon.stop();
        },
    );
}

/// AC-M6-20-2 (a) over D-Bus: `HostKeyAlias` pattern gives `unusable_ssh_name`, and hanging
/// `Match exec` gives `ssh_config_timeout`.
#[test]
fn ac_m6_20_2_dbus_unusable_name_and_ssh_config_timeout() {
    run_isolated_test(
        "ac_m6_20_2_dbus_unusable_name_and_ssh_config_timeout",
        "KESTIC_M6_20_2_INNER",
        |root| {
            let ssh_config = root.join("ssh_config_daemon");
            fs::write(&ssh_config, "Host *\n  HostKeyAlias nas*.lan\n").expect("write config");
            let rig = common::daemon_rig::start_on_request_rig(
                root,
                &latest_variant(),
                "M6S20B",
                |opts| {
                    opts.ssh_config = Some(ssh_config.clone());
                },
            );
            let client = &rig.daemon.client;
            let dest = Destination::new(
                "Server",
                DestinationKind::Sftp {
                    host: "backup.invalid".to_string(),
                    port: 22,
                    user: "anna".to_string(),
                    path: "/srv/backup".to_string(),
                },
            )
            .expect("SFTP dest");

            let name = client
                .test_destination_connection(&dest, "init", &strong_password(), &no_secrets())
                .expect("TestDestinationConnection");
            assert_eq!(name.error_kind, Some(ConnectionTestCode::UnusableSshName));
            assert_eq!(name.detail, "nas*.lan");

            let marker = format!("kestic-m6-20-{}", std::process::id());
            fs::write(
                &ssh_config,
                format!("Match exec \"sleep 60; : {marker}\"\n  HostKeyAlias slow\n"),
            )
            .expect("write config");
            let timeout = client
                .test_destination_connection(&dest, "init", &strong_password(), &no_secrets())
                .expect("TestDestinationConnection");
            assert_eq!(
                timeout.error_kind,
                Some(ConnectionTestCode::SshConfigTimeout)
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-20-2 (a) over D-Bus: `XDG_DATA_HOME` containing a quote gives `unquotable_path`.
#[test]
fn ac_m6_20_2_dbus_unquotable_path() {
    run_isolated_test(
        "ac_m6_20_2_dbus_unquotable_path",
        "KESTIC_M6_20_2_PATH_INNER",
        |root| {
            let quoted_data = root.join("o'brien");
            if std::env::var_os("KESTIC_M6_20_2_PATH_QUOTED").is_none() {
                fs::create_dir_all(&quoted_data).expect("mkdir quoted data dir");
                let exe = std::env::current_exe().expect("current_exe");
                let exact = kestic_test_support::process::resolve_exact_test_name(
                    &exe,
                    "ac_m6_20_2_dbus_unquotable_path",
                );
                let out = Command::new(&exe)
                    .arg(&exact)
                    .arg("--exact")
                    .env("KESTIC_M6_20_2_PATH_QUOTED", "1")
                    .env("XDG_DATA_HOME", &quoted_data)
                    .output()
                    .expect("spawn inner test with quoted XDG_DATA_HOME");
                let stdout = String::from_utf8_lossy(&out.stdout);
                assert!(
                    out.status.success() && stdout.contains("1 passed"),
                    "inner unquotable_path test failed:\n{stdout}\n{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                return;
            }

            let rig =
                common::daemon_rig::start_on_request_rig(root, &latest_variant(), "M6S20D", |_| {});
            let dest = Destination::new(
                "Server",
                DestinationKind::Sftp {
                    host: "backup.invalid".to_string(),
                    port: 22,
                    user: "anna".to_string(),
                    path: "/srv/backup".to_string(),
                },
            )
            .expect("SFTP dest");
            let res = rig
                .daemon
                .client
                .test_destination_connection(&dest, "init", &strong_password(), &no_secrets())
                .expect("TestDestinationConnection");
            let expected = quoted_data.join("kestic").join("known_hosts");
            assert_eq!(res.error_kind, Some(ConnectionTestCode::UnquotablePath));
            assert_eq!(res.detail, expected.to_string_lossy());
            rig.daemon.stop();
        },
    );
}

/// AC-M6-20-3: `sshd` without `Subsystem sftp` reports `sftp_unavailable` with ssh's line.
#[test]
fn ac_m6_20_3_sftp_without_subsystem() {
    run_isolated_test(
        "ac_m6_20_3_sftp_without_subsystem",
        "KESTIC_M6_20_3_INNER",
        |root| {
            let server = SftpServerGuard::start_without_sftp(&root.join("sshd"));
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig =
                    common::daemon_rig::start_on_request_rig(root, &variant, "M6S20C", |opts| {
                        opts.ssh_config = Some(server.ssh_config.clone());
                    });
                let client = &rig.daemon.client;
                let dest = sftp_destination("Server", &server, &root.join("repo"));
                trust_sftp_host_key_if_unknown(client, &dest, "init");
                for mode in ["init", "connect"] {
                    let tested = client
                        .test_destination_connection(&dest, mode, &strong_password(), &no_secrets())
                        .expect("TestDestinationConnection");
                    assert_eq!(
                        tested.error_kind,
                        Some(ConnectionTestCode::SftpUnavailable),
                        "(a) {} {mode}: {tested:?}",
                        variant.label
                    );
                    assert_ne!(
                        tested.error_kind,
                        Some(ConnectionTestCode::DestinationUnreachable)
                    );
                    assert!(
                        tested.detail.starts_with("subprocess ssh:")
                            && tested.detail.contains("subsystem request failed")
                    );
                    assert!(!tested.detail.contains("unable to start the sftp session"));
                }
                rig.daemon.stop();
            }
        },
    );
}
