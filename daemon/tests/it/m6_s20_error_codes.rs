// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S20 over D-Bus against an in-process daemon on an isolated session bus: a refused delete
//! of the app-managed restic, ssh configurations that Kestic cannot use, and an SFTP server
//! without `Subsystem sftp` (test `sshd`) each get their own code.

use crate::common;
use common::VersionDependent;

use common::m3::{M3Rig, assert_dbus_error_name, latest_variant, restic_variants_all};
use common::run_isolated_test;
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_daemon::dbus_api::{BackendSecrets, ConnectionTestResultDto, KesticClient};
use kestic_i18n::codes::{ConnectionTestCode, ServiceErrorCode};
use kestic_test_support::password::strong_password;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use time::OffsetDateTime;
use time::macros::datetime;
use zbus::DBusError;

const START: OffsetDateTime = datetime!(2026-12-01 10:00:00 UTC);

/// A daemon without scheduler and system monitors on the latest test restic as custom source.
fn rig(root: &Path, base: &str) -> M3Rig {
    rig_on(root, &latest_variant(), base, None)
}

/// Like `rig` on `variant`; `ssh_config` is the `-F` file of the daemon's ssh calls.
fn rig_on(
    root: &Path,
    variant: &common::m3::ResticVariant,
    base: &str,
    ssh_config: Option<&Path>,
) -> M3Rig {
    M3Rig::start(root, variant, base, START, |opts| {
        opts.enable_scheduler = false;
        opts.enable_monitors = false;
        opts.ssh_config = ssh_config.map(Path::to_path_buf);
    })
}

fn sftp(host: &str, port: u16, user: &str, path: &Path) -> Destination {
    Destination::new(
        "Server",
        DestinationKind::Sftp {
            host: host.to_string(),
            port,
            user: user.to_string(),
            path: path.to_string_lossy().into_owned(),
        },
    )
    .expect("SFTP destination")
}

fn test_connection(
    client: &KesticClient,
    dest: &Destination,
    mode: &str,
) -> ConnectionTestResultDto {
    client
        .test_destination_connection(dest, mode, &strong_password(), &BackendSecrets::default())
        .expect("TestDestinationConnection")
}

/// AC-M6-20-1 (a): the app-managed restic lies in a folder the daemon may not write to
/// (`0555`, and non-searchable `0444`) and is not the restic in use; `RemoveAppManagedRestic`
/// answers with the error name `NotWritable` and the folder as detail instead of `Internal`, and
/// the binary stays.
#[test]
fn ac_m6_20_1_refused_delete_has_its_own_error() {
    run_isolated_test(
        "ac_m6_20_1_refused_delete_has_its_own_error",
        "KESTIC_M6_20_1_INNER",
        |root| {
            let dir = kestic_data_dir(
                std::env::var_os("HOME").as_deref(),
                std::env::var_os("XDG_DATA_HOME").as_deref(),
            )
            .expect("data dir");
            fs::create_dir_all(&dir).expect("data dir");
            let app = app_managed_binary(&dir);
            write_executable(
                &app,
                "#!/bin/sh\necho '{\"message_type\":\"version\",\"version\":\"0.19.1\"}'\n",
            );
            let rig = rig(root, "M6S20A");
            for mode in [0o555u32, 0o444u32] {
                fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).expect("chmod dir");

                let refused = rig.daemon.client.remove_app_managed_restic();
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
                let err = refused.expect_err("the folder is not writable");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotWritable");
                let err = kestic_daemon::dbus_api::KesticDbusError::from(err);
                assert_eq!(
                    err.code(),
                    ServiceErrorCode::NotWritable,
                    "(a) mode {mode:#o}: its own code"
                );
                assert_ne!(
                    err.code(),
                    ServiceErrorCode::Internal,
                    "(a) mode {mode:#o}: not Internal"
                );
                assert_eq!(
                    err.description(),
                    Some(dir.to_string_lossy().as_ref()),
                    "(a) mode {mode:#o}: the folder is the detail"
                );
                assert!(app.exists(), "mode {mode:#o}: the binary is still there");
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-20-2 (a) over D-Bus: an ssh configuration whose `HostKeyAlias` is a pattern gives
/// `unusable_ssh_name` with the name, one whose `Match exec` hangs gives `ssh_config_timeout`
/// instead of `not_responding`; neither is `command_failed`.
#[test]
fn ac_m6_20_2_dbus_unusable_name_and_ssh_config_timeout() {
    run_isolated_test(
        "ac_m6_20_2_dbus_unusable_name_and_ssh_config_timeout",
        "KESTIC_M6_20_2_INNER",
        |root| {
            let ssh_config = root.join("ssh_config_daemon");
            fs::write(&ssh_config, "Host *\n  HostKeyAlias nas*.lan\n").expect("write config");
            let rig = rig_on(root, &latest_variant(), "M6S20B", Some(&ssh_config));
            let client = &rig.daemon.client;
            let dest = sftp("backup.invalid", 22, "anna", Path::new("/srv/backup"));

            let name = test_connection(client, &dest, "init");
            assert_eq!(
                name.error_kind,
                Some(ConnectionTestCode::UnusableSshName),
                "(a) unusable name: {name:?}"
            );
            assert_eq!(name.detail, "nas*.lan", "(a) the name is the detail");

            let marker = format!("kestic-m6-20-{}", std::process::id());
            fs::write(
                &ssh_config,
                format!("Match exec \"sleep 60; : {marker}\"\n  HostKeyAlias slow\n"),
            )
            .expect("write config");
            let timeout = test_connection(client, &dest, "init");
            assert_eq!(
                timeout.error_kind,
                Some(ConnectionTestCode::SshConfigTimeout),
                "(a) ssh -G timeout: {timeout:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-20-2 (a) over D-Bus: an `XDG_DATA_HOME` path containing a quote gives
/// `unquotable_path` with that `known_hosts` path as `detail`, not `command_failed`.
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
                let out = std::process::Command::new(&exe)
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

            let rig = rig(root, "M6S20D");
            let dest = sftp("backup.invalid", 22, "anna", Path::new("/srv/backup"));
            let res = test_connection(&rig.daemon.client, &dest, "init");
            let expected = quoted_data.join("kestic").join("known_hosts");
            assert_eq!(
                res.error_kind,
                Some(ConnectionTestCode::UnquotablePath),
                "(a) unquotable path: {res:?}"
            );
            assert_eq!(
                res.detail,
                expected.to_string_lossy(),
                "(a) the known_hosts path is the detail"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-20-3: against a test `sshd` without `Subsystem sftp` whose host key is trusted, the
/// connection test (a) reports `sftp_unavailable`, and (b) not `destination_unreachable` with
/// restic's raw text; for restic 0.18.0 and the latest version, in both modes.
#[test]
fn ac_m6_20_3_sftp_without_subsystem() {
    run_isolated_test(
        "ac_m6_20_3_sftp_without_subsystem",
        "KESTIC_M6_20_3_INNER",
        |root| {
            let server = SftpServerGuard::start_without_sftp(&root.join("sshd"));
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig = rig_on(root, &variant, "M6S20C", Some(&server.ssh_config));
                let client = &rig.daemon.client;
                let dest = sftp("127.0.0.1", server.port, &server.user, &root.join("repo"));
                let first = test_connection(client, &dest, "init");
                if let Some(key) = first.host_key {
                    client
                        .trust_host_key(&key.host_key_id)
                        .expect("TrustHostKey");
                }
                for mode in ["init", "connect"] {
                    let tested = test_connection(client, &dest, mode);
                    assert_eq!(
                        tested.error_kind,
                        Some(ConnectionTestCode::SftpUnavailable),
                        "(a) {} {mode}: {tested:?}",
                        variant.label
                    );
                    assert_ne!(
                        tested.error_kind,
                        Some(ConnectionTestCode::DestinationUnreachable),
                        "(b) {} {mode}",
                        variant.label
                    );
                    assert!(
                        tested.detail.starts_with("subprocess ssh:")
                            && tested.detail.contains("subsystem request failed"),
                        "(a) {} {mode}: detail is ssh's line: {:?}",
                        variant.label,
                        tested.detail
                    );
                    assert!(
                        !tested.detail.contains("unable to start the sftp session"),
                        "(b) {} {mode}: the detail is ssh's line, not restic's text: {:?}",
                        variant.label,
                        tested.detail
                    );
                }
                rig.daemon.stop();
            }
        },
    );
}
