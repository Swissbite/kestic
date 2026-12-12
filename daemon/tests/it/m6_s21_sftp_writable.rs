// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S21 (`AC-M6-21-1`, `AC-M6-21-2`): non-writable SFTP destination paths during `init` and in
//! the connection test for a new repository against an isolated `sshd`. Runs with restic 0.18.0
//! and the latest restic.

use crate::common;
use common::VersionDependent;

use common::m3::{
    M3Daemon, M3DaemonOpts, ResticVariant, ResticWrapper, restic_variants_all, spawn_m3_daemon,
};
use common::run_isolated_test;
use kestic_core::model::{Destination, DestinationKind};
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError};
use kestic_i18n::codes::{ConnectionTestCode, ServiceErrorCode};
use kestic_test_support::password::strong_password;
use kestic_test_support::sftp_server::SftpServerGuard;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use zbus::DBusError;

struct SftpWriteRig {
    daemon: M3Daemon,
    server: SftpServerGuard,
    dir: PathBuf,
}

fn start_rig(root: &Path, variant: &ResticVariant, base: &str) -> SftpWriteRig {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let dir = root.join(&sub);
    let server = SftpServerGuard::start(&dir.join("sshd"));
    let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            ssh_config: Some(server.ssh_config.clone()),
            ..M3DaemonOpts::on_request(&sub, &bus, &wrapper.path)
        },
    );
    SftpWriteRig {
        daemon,
        server,
        dir,
    }
}

fn sftp_dest(rig: &SftpWriteRig, name: &str, path: &Path) -> Destination {
    Destination::new(
        name,
        DestinationKind::Sftp {
            host: "127.0.0.1".to_string(),
            port: rig.server.port,
            user: rig.server.user.clone(),
            path: path.to_string_lossy().into_owned(),
        },
    )
    .expect("SFTP destination")
}

fn trust_server(rig: &SftpWriteRig, dest: &Destination) {
    let tested = rig
        .daemon
        .client
        .test_destination_connection(dest, "init", "", &BackendSecrets::default())
        .expect("TestDestinationConnection");
    assert_eq!(
        tested.error_kind,
        Some(ConnectionTestCode::UnknownHostKey),
        "unknown host key expected: {tested:?}"
    );
    let key = tested.host_key.expect("host key");
    rig.daemon
        .client
        .trust_host_key(&key.host_key_id)
        .expect("TrustHostKey");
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

/// AC-M6-21-1 (#213): given an SFTP destination with a non-writable path, when `init` fails with
/// "permission denied", (a) the daemon reports `NotWritable` instead of `InvalidInput` and leaves
/// no destination or repository behind. Runs with restic 0.18.0 and latest.
#[test]
fn ac_m6_21_1_sftp_init_not_writable_reports_not_writable() {
    run_isolated_test(
        "ac_m6_21_1_sftp_init_not_writable_reports_not_writable",
        "KESTIC_M6_21_1_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig = start_rig(root, &variant, "M6S21Init");
                let writable = rig.dir.join("writable-anchor");
                fs::create_dir_all(&writable).expect("mkdir writable");
                trust_server(&rig, &sftp_dest(&rig, "Anchor", &writable));

                let ro_existing = rig.dir.join("ro-existing");
                fs::create_dir_all(&ro_existing).expect("mkdir ro-existing");
                let ro_parent = rig.dir.join("ro-parent");
                fs::create_dir_all(&ro_parent).expect("mkdir ro-parent");
                let ro_forbidden = rig.dir.join("forbidden");
                fs::create_dir_all(&ro_forbidden).expect("mkdir forbidden");
                let ro_timed_out = rig.dir.join("timed out");
                fs::create_dir_all(&ro_timed_out).expect("mkdir timed out");
                let _restore = RestoreModeGuard(vec![
                    ro_existing.clone(),
                    ro_parent.clone(),
                    ro_forbidden.clone(),
                    ro_timed_out.clone(),
                ]);
                set_mode(&ro_existing, 0o555);
                set_mode(&ro_parent, 0o555);
                set_mode(&ro_forbidden, 0o555);
                set_mode(&ro_timed_out, 0o555);
                let missing_under_ro = ro_parent.join("sub").join("repo");
                let missing_under_forbidden = ro_forbidden.join("repo");
                let missing_under_timed_out = ro_timed_out.join("repo");

                for (label, path) in [
                    ("existing-readonly", ro_existing.as_path()),
                    ("missing-under-readonly-parent", missing_under_ro.as_path()),
                    ("keyword-forbidden", missing_under_forbidden.as_path()),
                    ("keyword-timed-out", missing_under_timed_out.as_path()),
                ] {
                    let dest = sftp_dest(&rig, label, path);
                    let err = rig
                        .daemon
                        .client
                        .add_destination(
                            &dest,
                            "init",
                            &strong_password(),
                            &BackendSecrets::default(),
                        )
                        .expect_err("AddDestination must fail for non-writable path");
                    let dbus_err = KesticDbusError::from(err);
                    assert_eq!(
                        dbus_err.code(),
                        ServiceErrorCode::NotWritable,
                        "{} ({label}): (a) expected NotWritable, got {:?} ({:?})",
                        variant.label,
                        dbus_err.name(),
                        dbus_err.description()
                    );
                    assert!(
                        !path.join("config").exists(),
                        "{label}: repository must not exist"
                    );
                }

                let config = kestic_test_support::config::load_config(&rig.daemon.config_path);
                assert_eq!(
                    config.map_or(0, |c| c.destinations.len()),
                    0,
                    "no destination must be saved"
                );

                set_mode(&ro_existing, 0o755);
                set_mode(&ro_parent, 0o755);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-21-2 (#213, FR-15): connection test for a new SFTP repository (a) probes writability
/// before creation without leaving files behind, (b) reports `not_writable` when the path is not
/// writable, and (c) stays green when writable. Runs with restic 0.18.0 and latest.
#[test]
fn ac_m6_21_2_sftp_connection_test_checks_writability_without_leaving_files() {
    run_isolated_test(
        "ac_m6_21_2_sftp_connection_test_checks_writability_without_leaving_files",
        "KESTIC_M6_21_2_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::ErrorText) {
                let rig = start_rig(root, &variant, "M6S21Probe");
                let writable_dir = rig.dir.join("writable");
                fs::create_dir_all(&writable_dir).expect("mkdir writable");
                trust_server(&rig, &sftp_dest(&rig, "Anchor", &writable_dir));

                // (a) + (c) Writable existing folder: green and leaves no files behind.
                let dest_writable = sftp_dest(&rig, "Writable", &writable_dir);
                let res_ok = rig
                    .daemon
                    .client
                    .test_destination_connection(
                        &dest_writable,
                        "init",
                        "",
                        &BackendSecrets::default(),
                    )
                    .expect("TestDestinationConnection writable");
                assert!(res_ok.ok, "{}: (c) expected ok: {res_ok:?}", variant.label);
                assert_eq!(res_ok.error_kind, None, "(c) no error kind");
                let entries: Vec<_> = fs::read_dir(&writable_dir)
                    .expect("read_dir writable")
                    .collect();
                assert!(
                    entries.is_empty(),
                    "{}: (a) connection test left files behind",
                    variant.label
                );

                // (a) + (c) Non-existent nested folder under writable parent: green and leaves
                // neither probe files nor created subfolders behind.
                let nested = writable_dir.join("new-sub").join("repo");
                let dest_nested = sftp_dest(&rig, "Nested", &nested);
                let res_nested = rig
                    .daemon
                    .client
                    .test_destination_connection(
                        &dest_nested,
                        "init",
                        "",
                        &BackendSecrets::default(),
                    )
                    .expect("TestDestinationConnection nested writable");
                assert!(
                    res_nested.ok,
                    "{}: (c) expected ok for nested writable: {res_nested:?}",
                    variant.label
                );
                assert!(
                    !writable_dir.join("new-sub").exists(),
                    "(a) nested folder was created during probe"
                );
                assert_eq!(
                    fs::read_dir(&writable_dir).expect("read_dir").count(),
                    0,
                    "(a) probe file left behind in parent"
                );

                // (a) + (c) Symlink pointing to an existing writable folder stays green and leaves
                // no files behind.
                let link_target = rig.dir.join("link-target");
                fs::create_dir_all(&link_target).expect("mkdir link-target");
                let link_to_rw = writable_dir.join("link-to-rw");
                symlink(&link_target, &link_to_rw).expect("symlink rw");
                let res_symlink_ok = rig
                    .daemon
                    .client
                    .test_destination_connection(
                        &sftp_dest(&rig, "SymlinkWritable", &link_to_rw.join("repo")),
                        "init",
                        "",
                        &BackendSecrets::default(),
                    )
                    .expect("TestDestinationConnection symlink writable");
                assert!(
                    res_symlink_ok.ok,
                    "{}: (c) symlink to writable folder failed: {res_symlink_ok:?}",
                    variant.label
                );
                assert_eq!(
                    fs::read_dir(&link_target)
                        .expect("read_dir link_target")
                        .count(),
                    0,
                    "(a) probe file left behind in symlink target"
                );
                fs::remove_file(&link_to_rw).expect("cleanup symlink");

                // (b) Non-writable existing folder, non-existent under read-only parent, file as
                // path, chmod 0000 non-traversable folder (including auth-keyword path), and
                // dangling/loop/ro-target symlinks all report `not_writable`.
                let ro_dir = rig.dir.join("ro-dir");
                fs::create_dir_all(&ro_dir).expect("mkdir ro-dir");
                let ro_parent = rig.dir.join("ro-parent");
                fs::create_dir_all(&ro_parent).expect("mkdir ro-parent");
                let under_ro = ro_parent.join("sub").join("repo");

                let file_path = writable_dir.join("not-a-dir");
                fs::write(&file_path, b"file").expect("write file");

                let blocked_dir = rig.dir.join("blocked-dir");
                fs::create_dir_all(&blocked_dir).expect("mkdir blocked-dir");
                let blocked_forbidden = rig.dir.join("forbidden-000");
                fs::create_dir_all(&blocked_forbidden).expect("mkdir forbidden-000");

                let dangling_link = writable_dir.join("dangling");
                symlink("/nonexistent_kestic_sftp_target", &dangling_link)
                    .expect("dangling symlink");
                let loop_link = writable_dir.join("loop");
                symlink("loop", &loop_link).expect("loop symlink");
                let loop_sub = loop_link.join("repo");
                let link_to_ro_missing = writable_dir.join("link-to-ro-missing");
                symlink(ro_dir.join("missing_sub"), &link_to_ro_missing)
                    .expect("ro-missing symlink");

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
                    let dest = sftp_dest(&rig, label, path);
                    let res = rig
                        .daemon
                        .client
                        .test_destination_connection(&dest, "init", "", &BackendSecrets::default())
                        .expect("TestDestinationConnection non-writable");
                    assert!(
                        !res.ok,
                        "{} ({label}): (b) must fail: {res:?}",
                        variant.label
                    );
                    assert_eq!(
                        res.error_kind,
                        Some(ConnectionTestCode::NotWritable),
                        "{} ({label}): (b) expected not_writable, got {res:?}",
                        variant.label
                    );
                }

                set_mode(&ro_dir, 0o755);
                set_mode(&ro_parent, 0o755);
                set_mode(&blocked_dir, 0o755);
                rig.daemon.stop();
            }
        },
    );
}
