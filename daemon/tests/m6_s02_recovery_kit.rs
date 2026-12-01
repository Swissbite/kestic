// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S02a over D-Bus with real restic (0.18.0 and latest): `ActivateRecoveryKit` adds and
//! records a recovery key, refuses an unconfirmed kit and unusable passphrases before restic,
//! refuses a second kit; the daemon cleans up after an earlier daemon and protects its memory.

mod common;

use common::m3::{
    M3DaemonOpts, add_local_destination, assert_dbus_error_name, restic_variants, spawn_m3_daemon,
};
use common::run_isolated_test;
use kestic_core::key_list::KeyList;
use kestic_test_support::config::load_config;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

const KIT: &str = "kit passphrase for tests";

fn restic(
    bin: &Path,
    repo: &Path,
    password: &str,
    args: &[&str],
    dir: &Path,
) -> std::process::Output {
    let file = dir.join("direct.pw");
    fs::write(&file, password).expect("password file");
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

/// AC-M6-02-5, AC-M6-02-12 and the create path of the kit over D-Bus: an unconfirmed kit and an
/// unusable passphrase are refused with `InvalidInput` before any key change; a confirmed kit
/// adds a key that opens the repository and records its ID, creation time and `user@host`; a
/// second kit is refused with `KeyFlowFailed` (`kit_exists`).
#[test]
fn ac_m6_02_activate_recovery_kit_over_dbus() {
    run_isolated_test(
        "ac_m6_02_activate_recovery_kit_over_dbus",
        "KESTIC_M6_02_ACTIVATE_INNER",
        |root| {
            for variant in restic_variants() {
                let label = variant.label;
                let sub = variant.sub("M6K1");
                let bus = variant.bus_name("M6K1");
                let daemon =
                    spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
                let client = &daemon.client;
                let repo = root.join(&sub).join("repo");
                let (dest, password) =
                    add_local_destination(client, &variant.bin, &repo, "Repo", |_| {});
                let work = root.join(&sub);
                let keys = |pw: &str| {
                    let out = restic(&variant.bin, &repo, pw, &["key", "list", "--json"], &work);
                    KeyList::parse(&String::from_utf8_lossy(&out.stdout))
                        .unwrap_or_else(|e| panic!("{label}: key list: {e}"))
                };

                let err = client
                    .activate_recovery_kit(dest.id.as_str(), KIT, false)
                    .expect_err("unconfirmed");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
                for unusable in [
                    String::new(),
                    " leading".to_owned(),
                    "trailing ".to_owned(),
                    "line\nbreak".to_owned(),
                    "tab\tinside".to_owned(),
                    "c1\u{85}control".to_owned(),
                    "x".repeat(1025),
                ] {
                    let err = client
                        .activate_recovery_kit(dest.id.as_str(), &unusable, true)
                        .expect_err("unusable passphrase");
                    assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
                }
                assert_eq!(keys(&password).entries().len(), 1, "{label}: no key added");

                client
                    .activate_recovery_kit(dest.id.as_str(), KIT, true)
                    .unwrap_or_else(|e| panic!("{label}: ActivateRecoveryKit: {e}"));
                let config = load_config(&daemon.config_path).expect("config");
                let saved = config.destination(&dest.id).expect("destination");
                let kit_id = saved.recovery_kit_key_id.clone().expect("kit ID recorded");
                let listed = keys(&password);
                let entry = listed.get(&kit_id).expect("kit key listed");
                assert_eq!(listed.entries().len(), 2, "{label}: two keys");
                assert_eq!(
                    saved.recovery_kit_created.as_deref(),
                    Some(entry.created.as_str()),
                    "{label}: creation time recorded"
                );
                assert_eq!(
                    saved.recovery_kit_user_host.as_deref(),
                    Some(entry.user_host().as_str()),
                    "{label}: user@host recorded"
                );
                let opened = restic(&variant.bin, &repo, KIT, &["snapshots", "--json"], &work);
                assert!(opened.status.success(), "{label}: passphrase opens");
                assert!(
                    fs::read_to_string(&daemon.config_path)
                        .expect("config text")
                        .find(KIT)
                        .is_none(),
                    "{label}: passphrase not in the config"
                );

                let err = client
                    .activate_recovery_kit(dest.id.as_str(), "another kit passphrase", true)
                    .expect_err("second kit");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.KeyFlowFailed");
                assert_eq!(keys(&password).entries().len(), 2, "{label}: no third key");
                daemon.stop();
            }
        },
    );
}

/// The daemon protects its memory: not dumpable (its `/proc` files belong to root, not to the
/// user) and a core-dump limit of 0. The daemon runs in this test process.
#[test]
fn daemon_start_is_not_dumpable() {
    run_isolated_test(
        "daemon_start_is_not_dumpable",
        "KESTIC_M6_02_DUMPABLE_INNER",
        |root| {
            let variant = restic_variants().remove(0);
            let sub = variant.sub("M6K2");
            let bus = variant.bus_name("M6K2");
            let own = root.join("own-file");
            fs::write(&own, b"x").expect("own file");
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
            let limits = fs::read_to_string("/proc/self/limits").expect("limits");
            let core = limits
                .lines()
                .find(|l| l.starts_with("Max core file size"))
                .expect("core limit line");
            let values: Vec<&str> = core.split_whitespace().skip(4).take(2).collect();
            assert_eq!(values, ["0", "0"], "core-dump limit 0: {core}");
            let user = fs::metadata(&own).expect("own").uid();
            let environ = fs::metadata("/proc/self/environ").expect("environ").uid();
            assert_ne!(
                environ, user,
                "not dumpable: /proc files no longer belong to the user"
            );
            daemon.stop();
        },
    );
}

/// AC-M6-02-9, AC-M6-02-10: at start the daemon reads the flow records an earlier daemon left
/// (a torn one included) and keeps them, then removes the password files of processes that no
/// longer run; files of running processes stay.
#[test]
fn ac_m6_02_10_daemon_start_reads_records_and_cleans_password_files() {
    run_isolated_test(
        "ac_m6_02_10_daemon_start_reads_records_and_cleans_password_files",
        "KESTIC_M6_02_START_INNER",
        |root| {
            let runtime = std::path::PathBuf::from(
                std::env::var_os("XDG_RUNTIME_DIR").expect("isolated XDG_RUNTIME_DIR"),
            );
            let dir = kestic_core::key_files::KeyRuntimeDir::open(Some(runtime.as_os_str()))
                .expect("dir");
            let pw = dir.password_dir().to_path_buf();
            let orphaned = pw.join("pw-4294967294-aaaaaaaa");
            let running = pw.join("pw-1-bbbbbbbb");
            fs::write(&orphaned, b"x").expect("orphaned");
            fs::write(&running, b"x").expect("running");
            let torn = runtime.join("kestic/key-flows/key-flow-abcdefgh.json");
            fs::write(&torn, b"{\"kind\":").expect("torn record");

            let variant = restic_variants().remove(0);
            let sub = variant.sub("M6K3");
            let bus = variant.bus_name("M6K3");
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
            assert!(!orphaned.exists(), "orphaned password file removed");
            assert!(running.exists(), "file of a running process stays");
            assert!(torn.exists(), "torn record kept");
            daemon.stop();
        },
    );
}
