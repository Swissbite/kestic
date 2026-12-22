// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S62 (`AC-M6-62-1`, `AC-M6-62-2`, `AC-M6-62-4`): an SFTP server whose host key changed
//! (the test `sshd` restarts with a new key) is offered for re-confirmation; after
//! `ReplaceHostKey` the next run works, and `~/.ssh/known_hosts` stays as it was. All
//! `known_hosts` files lie in the test's temp `HOME` and `XDG_DATA_HOME`.

use crate::common;

use common::m3::{
    ResticVariant, backup_summary, latest_variant, restic_variants_latest, wait_for_state,
};
use common::run_isolated_test;
use common::sftp::{SftpDaemonRig as Rig, sftp_destination, trust_sftp_host_key};
use kestic_core::clock::FakeClock;
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::{Backup, BackupId, Destination, Source};
use kestic_daemon::dbus_api::{BackendSecrets, ConnectionTestResultDto, HostKeyDto};
use kestic_i18n::codes::{ConnectionTestCode, ErrorKind, ServiceErrorCode};
use kestic_test_support::password::strong_password;
use kestic_test_support::sftp_server::fingerprint_of_key_line as fingerprint;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

fn start_rig(root: &Path, variant: &ResticVariant, base: &str, fake_clock: bool) -> Rig {
    let clock = fake_clock.then(|| Arc::new(FakeClock::new(time::OffsetDateTime::now_utc())));
    Rig::start_with_clock(root, variant, base, clock)
}

fn paths() -> KnownHostsPaths {
    KnownHostsPaths::from_env().expect("known_hosts paths of the test")
}

fn read(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

impl Rig {
    fn repo_destination(&self) -> Destination {
        sftp_destination("NAS", &self.server, &self.dir.join("repo"))
    }

    fn test_connection(&self, dest: &Destination) -> ConnectionTestResultDto {
        self.daemon
            .client
            .test_destination_connection(dest, "init", "", &BackendSecrets::default())
            .expect("TestDestinationConnection")
    }

    /// Trusts the server, adds `dest` with a new repository and a backup of a small folder.
    fn add_backup(&self, dest: &Destination) -> BackupId {
        trust_sftp_host_key(&self.daemon.client, dest, "init");
        self.daemon
            .client
            .add_destination(dest, "init", &strong_password(), &BackendSecrets::default())
            .expect("AddDestination");
        let src = self.dir.join("src");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::write(src.join("file.txt"), "content").expect("write file");
        let backup =
            Backup::new("Documents", Source::folder(&src), dest.id.clone()).expect("valid backup");
        BackupId::parse(self.daemon.client.add_backup(&backup).expect("AddBackup"))
            .expect("backup id")
    }

    /// Starts a run of `backup` and waits for its end; returns its error.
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

    /// The offer of the connection test after the server's key changed.
    fn changed_offer(&self, dest: &Destination) -> HostKeyDto {
        let tested = self.test_connection(dest);
        assert_eq!(
            tested.error_kind,
            Some(ConnectionTestCode::HostKeyChanged),
            "{tested:?}"
        );
        *tested.host_key.expect("replacement offered")
    }
}

/// A `~/.ssh/known_hosts` of the user with a line for another server.
fn seed_user_known_hosts(p: &KnownHostsPaths) -> Option<Vec<u8>> {
    fs::create_dir_all(p.user.parent().expect("~/.ssh")).expect("mkdir ~/.ssh");
    fs::write(
        &p.user,
        "elsewhere.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDs3azM0A+L/eWx8w8fjCWEg9C28yO26W7PfAf94XvHq\n",
    )
    .expect("write ~/.ssh/known_hosts");
    read(&p.user)
}

/// AC-M6-62-1 (FR-01, P24): the server of an SFTP destination shows a new host key and only
/// Kestic's `known_hosts` has the old one: (a) a run ends with `host_key_changed` without
/// starting restic, (b) the connection test reports `host_key_changed` with the server, the new
/// key's type and fingerprint and the stored key's type and fingerprint, and (c) both files stay
/// unchanged until the user confirms. Runs with the latest restic.
#[test]
fn ac_m6_62_1_changed_key_is_offered_for_replacement() {
    run_isolated_test(
        "ac_m6_62_1_changed_key_is_offered_for_replacement",
        "KESTIC_M6_62_1_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let mut rig = start_rig(root, &variant, "M6HostKeyA", false);
                let p = paths();
                let user_before = seed_user_known_hosts(&p);
                let dest = rig.repo_destination();
                let backup = rig.add_backup(&dest);
                let old_key = rig.server.host_key.clone();
                rig.server.change_host_key();
                let kestic_before = read(&p.kestic);
                let restic_before = rig.wrapper.started_repo_count();

                // (a)
                assert_eq!(
                    rig.run(&backup),
                    Some(ErrorKind::HostKeyChanged),
                    "(a) {}",
                    variant.label
                );
                assert_eq!(
                    rig.wrapper.started_repo_count(),
                    restic_before,
                    "(a) restic started"
                );

                // (b)
                let tested = rig.test_connection(&dest);
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::HostKeyChanged),
                    "(b) {tested:?}"
                );
                assert_eq!(tested.detail, p.kestic.to_string_lossy(), "(b) the file");
                let offer = tested.host_key.expect("(b) replacement offered");
                assert_eq!(offer.host, "127.0.0.1", "(b) server");
                assert_eq!(offer.port, rig.server.port, "(b) port");
                assert_eq!(offer.key_type, "ssh-ed25519", "(b) new key type");
                assert_eq!(
                    offer.fingerprint_sha256,
                    fingerprint(&rig.server.host_key),
                    "(b) new fingerprint"
                );
                assert_eq!(
                    offer.old_key_type.as_deref(),
                    Some("ssh-ed25519"),
                    "(b) stored key type"
                );
                assert_eq!(
                    offer.old_fingerprint_sha256,
                    Some(fingerprint(&old_key)),
                    "(b) stored fingerprint"
                );
                assert!(!offer.host_key_id.is_empty(), "(b) an id to confirm");

                // (c)
                assert_eq!(read(&p.kestic), kestic_before, "(c) Kestic's file changed");
                assert_eq!(read(&p.user), user_before, "(c) ~/.ssh/known_hosts changed");
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-62-2 (FR-01, P24): after `ReplaceHostKey` (a) Kestic's `known_hosts` has exactly the
/// confirmed key for the server and no old line, (b) the next run of the backup ends without
/// error, and (c) `~/.ssh/known_hosts` is byte for byte what it was before the test.
#[test]
fn ac_m6_62_2_confirmed_key_lets_the_next_run_work() {
    run_isolated_test(
        "ac_m6_62_2_confirmed_key_lets_the_next_run_work",
        "KESTIC_M6_62_2_INNER",
        |root| {
            let variant = latest_variant();
            let mut rig = start_rig(root, &variant, "M6HostKeyB", false);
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

            // (a)
            let kestic = fs::read_to_string(&p.kestic).expect("Kestic's known_hosts");
            assert_eq!(
                kestic,
                format!(
                    "{} {}\n",
                    rig.server.known_hosts_name(),
                    rig.server.host_key
                ),
                "(a) only the confirmed key"
            );
            // (b)
            assert_eq!(rig.run(&backup), None, "(b) the next run works");
            // (c)
            assert_eq!(read(&p.user), user_before, "(c) ~/.ssh/known_hosts changed");
            rig.daemon.stop();
        },
    );
}

/// AC-M6-62-4 (e) (FR-01, P24): `ReplaceHostKey` refuses with `NotFound` and writes nothing for
/// an unknown id, the id of an unknown server's key, an id it already used, and an id older than
/// ten minutes; `TrustHostKey` refuses the id of a replacement.
#[test]
fn ac_m6_62_4_replace_host_key_refuses_stale_offers() {
    run_isolated_test(
        "ac_m6_62_4_replace_host_key_refuses_stale_offers",
        "KESTIC_M6_62_4_INNER",
        |root| {
            let variant = latest_variant();
            let mut rig = start_rig(root, &variant, "M6HostKeyC", true);
            let clock = rig.clock.clone().expect("fake clock");
            let p = paths();
            let dest = rig.repo_destination();
            let client = &rig.daemon.client;
            let not_found = |err: zbus::Error, case: &str| {
                assert_eq!(
                    kestic_daemon::dbus_api::KesticDbusError::from(err).code(),
                    ServiceErrorCode::NotFound,
                    "{case}"
                );
            };

            // An unknown id, and the id of an unknown server's key.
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
            assert_eq!(read(&p.kestic), None, "nothing written for a new key");
            client
                .trust_host_key(&new_key.host_key_id)
                .expect("TrustHostKey");

            rig.server.change_host_key();
            let client = &rig.daemon.client;
            let offer = rig.changed_offer(&dest);
            let before = read(&p.kestic);
            // TrustHostKey does not take a replacement.
            not_found(
                client
                    .trust_host_key(&offer.host_key_id)
                    .expect_err("TrustHostKey with a replacement"),
                "TrustHostKey with a replacement",
            );
            assert_eq!(read(&p.kestic), before, "TrustHostKey wrote");

            // Older than ten minutes.
            clock.advance(Duration::from_secs(601));
            not_found(
                client
                    .replace_host_key(&offer.host_key_id)
                    .expect_err("expired id"),
                "expired id",
            );
            assert_eq!(read(&p.kestic), before, "an expired offer wrote");

            // Used once.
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
            assert_eq!(read(&p.kestic), replaced, "the second confirmation wrote");
            rig.daemon.stop();
        },
    );
}

/// Real end-to-end host-key offer isolation between two separate daemon instances:
/// offers generated by `daemon_a` (both `New` and `Replacement`) are rejected with `NotFound`
/// by `daemon_b`, while `daemon_a` can still accept both.
#[test]
fn two_daemons_have_isolated_host_key_offers() {
    use common::m3::{M3DaemonOpts, spawn_m3_daemon};

    run_isolated_test(
        "two_daemons_have_isolated_host_key_offers",
        "KESTIC_HOST_KEY_ISOLATION_INNER",
        |root| {
            let variant = latest_variant();
            let rig_a = start_rig(root, &variant, "HostKeyIsoA", false);
            let sub_b = variant.sub("HostKeyIsoB");
            let bus_b = variant.bus_name("HostKeyIsoB");
            let daemon_b = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    ssh_config: Some(rig_a.server.ssh_config.clone()),
                    ..M3DaemonOpts::on_request(&sub_b, &bus_b, &rig_a.wrapper.path)
                },
            );
            let dest = rig_a.repo_destination();
            let not_found = |err: zbus::Error, case: &str| {
                assert_eq!(
                    kestic_daemon::dbus_api::KesticDbusError::from(err).code(),
                    ServiceErrorCode::NotFound,
                    "{case}"
                );
            };

            // 1. New host-key offer: daemon_b rejects it, daemon_a accepts it.
            let unknown = rig_a.test_connection(&dest);
            let new_key = unknown.host_key.expect("new host key offer from daemon_a");
            not_found(
                daemon_b
                    .client
                    .trust_host_key(&new_key.host_key_id)
                    .expect_err("daemon_b must reject daemon_a's new offer"),
                "daemon_b must reject daemon_a's new offer",
            );
            rig_a
                .daemon
                .client
                .trust_host_key(&new_key.host_key_id)
                .expect("daemon_a must still accept its own new offer");

            // 2. Replacement host-key offer: daemon_b rejects it, daemon_a accepts it.
            let mut rig_a = rig_a;
            rig_a.server.change_host_key();
            let offer = rig_a.changed_offer(&dest);
            not_found(
                daemon_b
                    .client
                    .replace_host_key(&offer.host_key_id)
                    .expect_err("daemon_b must reject daemon_a's replacement offer"),
                "daemon_b must reject daemon_a's replacement offer",
            );
            rig_a
                .daemon
                .client
                .replace_host_key(&offer.host_key_id)
                .expect("daemon_a must still accept its own replacement offer");

            daemon_b.stop();
            rig_a.daemon.stop();
        },
    );
}
