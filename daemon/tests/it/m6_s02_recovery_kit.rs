// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S02a over D-Bus with real restic: `ActivateRecoveryKit` adds and
//! records a recovery key, refuses an unconfirmed kit and unusable passphrases before restic,
//! renews a kit; the daemon cleans up after an earlier daemon and protects its memory.

use crate::common;
use common::VersionDependent;

use common::m3::{
    M3DaemonOpts, add_local_destination, assert_dbus_error_name, dbus_error_kind,
    restic_variants_all, restic_variants_latest, spawn_m3_daemon,
};
use common::revision::UpdateNow;
use common::{run_isolated_test, run_isolated_test_planted};
use kestic_core::keys::files::KeyRuntimeDir;
use kestic_core::keys::list::KeyList;
use kestic_core::restic::quote_shell;
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_i18n::codes::DestinationUpdateOutcome;
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

/// The kit passphrase of these tests, new for every test process.
static KIT: LazyLock<String> = LazyLock::new(strong_password);
/// A second kit passphrase, new for every test process.
static OTHER_KIT: LazyLock<String> = LazyLock::new(strong_password);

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
/// second kit replaces the first one (the renewal of M6-S03), so there are still two keys.
#[test]
fn ac_m6_02_activate_recovery_kit_over_dbus() {
    run_isolated_test(
        "ac_m6_02_activate_recovery_kit_over_dbus",
        "KESTIC_M6_02_ACTIVATE_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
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
                        .unwrap_or_else(|_| panic!("{label}: key list does not parse"))
                };

                let err = client
                    .activate_recovery_kit(dest.id.as_str(), &KIT, false, "")
                    .expect_err("unconfirmed");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
                for unusable in [
                    String::new(),
                    " leading".to_owned(),
                    "trailing ".to_owned(),
                    "line\nbreak".to_owned(),
                    "tab\tinside".to_owned(),
                    "c1\u{85}control".to_owned(),
                    "\u{feff}leading byte order mark".to_owned(),
                    "x".repeat(1025),
                ] {
                    let err = client
                        .activate_recovery_kit(dest.id.as_str(), &unusable, true, "")
                        .expect_err("unusable passphrase");
                    assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
                }
                assert_eq!(keys(&password).entries().len(), 1, "{label}: no key added");

                client
                    .activate_recovery_kit(dest.id.as_str(), &KIT, true, "")
                    .unwrap_or_else(|e| {
                        panic!("{label}: ActivateRecoveryKit: {}", dbus_error_kind(&e))
                    });
                let config = load_config(&daemon.config_path).expect("config");
                let saved = config.destination(&dest.id).expect("destination");
                let kit = saved.active_recovery_kit().expect("kit ID recorded");
                let kit_id = kit.key_id.clone();
                let listed = keys(&password);
                let entry = listed.get(kit_id.as_str()).expect("kit key listed");
                assert_eq!(listed.entries().len(), 2, "{label}: two keys");
                assert_eq!(
                    kit.created.as_deref(),
                    Some(entry.created.as_str()),
                    "{label}: creation time recorded"
                );
                assert_eq!(
                    kit.owner.as_ref(),
                    Some(&entry.owner),
                    "{label}: user@host recorded"
                );
                let opened = restic(&variant.bin, &repo, &KIT, &["snapshots", "--json"], &work);
                assert!(opened.status.success(), "{label}: passphrase opens");
                assert_no_secret(
                    &fs::read_to_string(&daemon.config_path).expect("config text"),
                    &KIT,
                    "the configuration",
                );

                client
                    .activate_recovery_kit(dest.id.as_str(), &OTHER_KIT, true, kit_id.as_str())
                    .unwrap_or_else(|e| panic!("{label}: second kit: {}", dbus_error_kind(&e)));
                let listed = keys(&password);
                assert_eq!(listed.entries().len(), 2, "{label}: no third key");
                assert!(
                    listed.get(kit_id.as_str()).is_none(),
                    "{label}: the first kit is replaced"
                );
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
            let variant = restic_variants_latest().remove(0);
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
            let dir = KeyRuntimeDir::open(Some(runtime.as_os_str())).expect("dir");
            let pw = dir.password_dir().to_path_buf();
            let orphaned = pw.join("pw-4294967294-aaaaaaaa");
            let running = pw.join("pw-1-bbbbbbbb");
            fs::write(&orphaned, b"x").expect("orphaned");
            fs::write(&running, b"x").expect("running");
            let torn = runtime.join("kestic/key-flows/key-flow-abcdefgh.json");
            fs::write(&torn, b"{\"kind\":").expect("torn record");

            let variant = restic_variants_latest().remove(0);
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

/// A restic stand-in that waits in `key add` while the returned hold file exists; it creates the
/// returned marker file when it gets there. Returns (stand-in, hold file, marker file).
fn held_restic(work: &Path, bin: &Path) -> (PathBuf, PathBuf, PathBuf) {
    held_restic_at(work, bin, "add")
}

/// Like [`held_restic`], waiting in the restic call with the argument `word`.
fn held_restic_at(work: &Path, bin: &Path, word: &str) -> (PathBuf, PathBuf, PathBuf) {
    let hold = work.join("hold");
    let in_add = work.join("in-add");
    let wrapper = work.join("held-restic");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\nfor a in \"$@\"; do\n  if [ \"$a\" = {word} ]; then\n    : > {in_add}\n    while [ -f {hold} ]; do sleep 0.05; done\n  fi\ndone\nexec {bin} \"$@\"\n",
            in_add = quote_shell(&in_add.to_string_lossy()),
            hold = quote_shell(&hold.to_string_lossy()),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    fs::write(&hold, b"").expect("hold");
    (wrapper, hold, in_add)
}

/// AC-M6-02-10: while `ActivateRecoveryKit` holds a destination (here: restic waits in
/// `key add`), `RemoveDestination` (a), `UpdateDestination` (b) and `UpdateDestinationPassword`
/// (d) are refused as busy and leave the destination as it is; after the flow (c) the
/// destination can be changed again.
#[test]
fn ac_m6_02_10_destination_held_by_key_flow_is_refused() {
    run_isolated_test(
        "ac_m6_02_10_destination_held_by_key_flow_is_refused",
        "KESTIC_M6_02_HELD_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M6K4");
            let bus = variant.bus_name("M6K4");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work dir");
            let (wrapper, hold, in_add) = held_restic(&work, &variant.bin);
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &wrapper));
            let client = &daemon.client;
            let repo = work.join("repo");
            let (dest, _password) =
                add_local_destination(client, &variant.bin, &repo, "Repo", |_| {});

            let flow_client = client.clone();
            let flow_id = dest.id.as_str().to_owned();
            let flow = std::thread::spawn(move || {
                flow_client.activate_recovery_kit(&flow_id, &KIT, true, "")
            });
            wait_until_within(Duration::from_secs(60), "restic reached key add", || {
                in_add.exists()
            });

            let removed = client
                .remove_destination(dest.id.as_str())
                .expect_err("(a) remove refused");
            assert_dbus_error_name(&removed, "net.daester.Kestic.Error.AlreadyRunning");
            let mut renamed = dest.clone();
            renamed.name = "Renamed".to_owned();
            let updated = client
                .update_destination_now(&renamed, "connect", "", &BackendSecrets::default(), false)
                .expect_err("(b) update refused");
            assert_dbus_error_name(&updated, "net.daester.Kestic.Error.AlreadyRunning");
            let password = client
                .update_destination_password(dest.id.as_str(), &strong_password())
                .expect_err("(d) password update refused");
            assert_dbus_error_name(&password, "net.daester.Kestic.Error.AlreadyRunning");
            let held = load_config(&daemon.config_path).expect("config");
            assert_eq!(
                held.destination(&dest.id).map(|d| d.name.as_str()),
                Some("Repo"),
                "(a, b) the destination stays as it is"
            );

            fs::remove_file(&hold).expect("release key add");
            flow.join()
                .expect("flow thread")
                .expect("ActivateRecoveryKit");
            let after = client
                .update_destination_now(&renamed, "connect", "", &BackendSecrets::default(), false)
                .expect("(c) update after the flow");
            assert_eq!(
                after.outcome,
                DestinationUpdateOutcome::Saved,
                "(c) update after the flow saved"
            );
            daemon.stop();
        },
    );
}

/// AC-M6-02-10: a kit whose key was added but cannot be recorded (the configuration cannot be
/// written) leaves no key behind: (a) the call fails with `KeyFlowFailed`, (b) the passphrase of
/// that attempt no longer opens the repository, (c) the destination records no kit, and (d) the
/// next attempt creates the kit with one key more than before the first; (e) the passphrase is
/// in neither the D-Bus error nor the configuration.
#[test]
fn ac_m6_02_10_kit_that_cannot_be_recorded_is_taken_back() {
    run_isolated_test(
        "ac_m6_02_10_kit_that_cannot_be_recorded_is_taken_back",
        "KESTIC_M6_02_TAKE_BACK_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M6K5");
            let bus = variant.bus_name("M6K5");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work dir");
            let (wrapper, hold, in_add) = held_restic(&work, &variant.bin);
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &wrapper));
            let client = &daemon.client;
            let repo = work.join("repo");
            let (dest, password) =
                add_local_destination(client, &variant.bin, &repo, "Repo", |_| {});
            let key_count = || {
                let out = restic(
                    &variant.bin,
                    &repo,
                    &password,
                    &["key", "list", "--json"],
                    &work,
                );
                KeyList::parse(&String::from_utf8_lossy(&out.stdout))
                    .expect("key list")
                    .entries()
                    .len()
            };
            let before = key_count();
            let config_dir = daemon.config_path.parent().expect("config dir").to_owned();
            let mode = fs::metadata(&config_dir).expect("config dir").permissions();

            let flow_client = client.clone();
            let flow_id = dest.id.as_str().to_owned();
            let flow = std::thread::spawn(move || {
                flow_client.activate_recovery_kit(&flow_id, &OTHER_KIT, true, "")
            });
            wait_until_within(Duration::from_secs(60), "restic reached key add", || {
                in_add.exists()
            });
            fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o500))
                .expect("config dir read-only");
            fs::remove_file(&hold).expect("release key add");
            let failed = flow.join().expect("flow thread");
            fs::set_permissions(&config_dir, mode).expect("config dir writable");
            let failed = failed.expect_err("(a) kit not recorded");
            assert_dbus_error_name(&failed, "net.daester.Kestic.Error.KeyFlowFailed");
            let first = restic(
                &variant.bin,
                &repo,
                &OTHER_KIT,
                &["key", "list", "--json"],
                &work,
            );
            assert_eq!(
                first.status.code(),
                Some(12),
                "(b) first passphrase refused"
            );
            let config = load_config(&daemon.config_path).expect("config");
            let saved = config.destination(&dest.id).expect("destination");
            assert_eq!(saved.recovery_kit_key(), None, "(c) no kit recorded");
            assert_no_secret(&failed.to_string(), &OTHER_KIT, "(e) the D-Bus error");
            let config_text = fs::read_to_string(&daemon.config_path).expect("config text");
            assert_no_secret(&config_text, &OTHER_KIT, "(e) the configuration");

            client
                .activate_recovery_kit(dest.id.as_str(), &KIT, true, "")
                .expect("(d) second attempt");
            assert_eq!(key_count(), before + 1, "(d) one key more");
            daemon.stop();
        },
    );
}

/// AC-M6-02-10: a failed kit always leaves a trace of a key it may have added. (a) When its key
/// cannot be taken back (here every `snapshots` fails, so the stored key cannot be proven), the
/// key is recorded as an old recovery key still to remove; (b) a later kit keeps that record;
/// (c) when the result of `key add` cannot be checked, the flow record stays.
#[test]
fn ac_m6_02_10_failed_kit_leaves_a_trace() {
    run_isolated_test(
        "ac_m6_02_10_failed_kit_leaves_a_trace",
        "KESTIC_M6_02_TRACE_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M6K6");
            let bus = variant.bus_name("M6K6");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work dir");
            let fail_snapshots = work.join("fail-snapshots");
            let fail_list = work.join("fail-list");
            let added = work.join("added");
            let wrapper = work.join("failing-restic");
            write_executable(
                &wrapper,
                &format!(
                    "#!/bin/sh\ncase \" $* \" in\n  *\" snapshots \"*) [ -f {snap} ] && exit 1 ;;\n  *\" list \"*\" --password-file \"*|*\" --password-file \"*\" list \"*) [ -f {list} ] && [ -f {added} ] && exit 1 ;;\nesac\ncase \" $* \" in\n  *\" add \"*) {bin} \"$@\"; rc=$?; : > {added}; exit $rc ;;\nesac\nexec {bin} \"$@\"\n",
                    snap = quote_shell(&fail_snapshots.to_string_lossy()),
                    list = quote_shell(&fail_list.to_string_lossy()),
                    added = quote_shell(&added.to_string_lossy()),
                    bin = quote_shell(&variant.bin.to_string_lossy()),
                ),
            );
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &wrapper));
            let client = &daemon.client;
            let repo = work.join("repo");
            let (dest, _password) =
                add_local_destination(client, &variant.bin, &repo, "Repo", |_| {});
            let first_key = || {
                let out = restic(
                    &variant.bin,
                    &repo,
                    &OTHER_KIT,
                    &["key", "list", "--json"],
                    &work,
                );
                KeyList::parse(&String::from_utf8_lossy(&out.stdout))
                    .expect("key list with the first passphrase")
                    .current()
                    .id
                    .clone()
            };

            fs::write(&fail_snapshots, b"").expect("fail snapshots");
            let failed = client
                .activate_recovery_kit(dest.id.as_str(), &OTHER_KIT, true, "")
                .expect_err("proof fails");
            assert_dbus_error_name(&failed, "net.daester.Kestic.Error.KeyFlowFailed");
            fs::remove_file(&fail_snapshots).expect("snapshots work again");
            let k1 = first_key();
            let pending = |label: &str| {
                load_config(&daemon.config_path)
                    .expect("config")
                    .destination(&dest.id)
                    .and_then(|d| d.pending_kit_removal().cloned())
                    .map_or_else(|| panic!("{label}: no pending removal"), |p| p.key_id)
            };
            assert_eq!(pending("(a)"), k1, "(a) key of the failed kit recorded");

            client
                .activate_recovery_kit(dest.id.as_str(), &KIT, true, "")
                .expect("(b) later kit");
            assert_eq!(pending("(b)"), k1, "(b) record kept by the later kit");

            let other =
                add_local_destination(client, &variant.bin, &work.join("repo2"), "Other", |_| {}).0;
            fs::remove_file(&added).expect("reset marker");
            fs::write(&fail_list, b"").expect("fail the check after key add");
            let unknown = client
                .activate_recovery_kit(other.id.as_str(), &OTHER_KIT, true, "")
                .expect_err("(c) check fails");
            assert_dbus_error_name(&unknown, "net.daester.Kestic.Error.KeyFlowFailed");
            let records = Path::new(&std::env::var_os("XDG_RUNTIME_DIR").expect("runtime dir"))
                .join("kestic/key-flows");
            let kept = fs::read_dir(&records)
                .expect("key-flows dir")
                .flatten()
                .any(|e| e.file_name().to_string_lossy().contains(other.id.as_str()));
            assert!(kept, "(c) flow record kept");
            daemon.stop();
        },
    );
}

/// AC-M6-02-10: while `UpdateDestinationPassword` checks the new password (here: restic waits in
/// `cat`), (a) `ActivateRecoveryKit` on that destination is refused as busy, and (b) after the
/// update the kit can be created.
#[test]
fn ac_m6_02_10_no_key_flow_during_password_update() {
    run_isolated_test(
        "ac_m6_02_10_no_key_flow_during_password_update",
        "KESTIC_M6_02_PW_UPDATE_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M6K7");
            let bus = variant.bus_name("M6K7");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work dir");
            let (wrapper, hold, in_cat) = held_restic_at(&work, &variant.bin, "cat");
            fs::remove_file(&hold).expect("no hold while the destination is added");
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &wrapper));
            let client = &daemon.client;
            let repo = work.join("repo");
            let (dest, password) =
                add_local_destination(client, &variant.bin, &repo, "Repo", |_| {});
            if in_cat.exists() {
                fs::remove_file(&in_cat).expect("reset marker");
            }

            fs::write(&hold, b"").expect("hold");
            let update_client = client.clone();
            let update_id = dest.id.as_str().to_owned();
            let update = std::thread::spawn(move || {
                update_client.update_destination_password(&update_id, &password)
            });
            wait_until_within(Duration::from_secs(60), "restic reached cat", || {
                in_cat.exists()
            });
            let refused = client
                .activate_recovery_kit(dest.id.as_str(), &KIT, true, "")
                .expect_err("(a) kit refused");
            assert_dbus_error_name(&refused, "net.daester.Kestic.Error.AlreadyRunning");
            fs::remove_file(&hold).expect("release cat");
            update
                .join()
                .expect("update thread")
                .expect("UpdateDestinationPassword");
            client
                .activate_recovery_kit(dest.id.as_str(), &KIT, true, "")
                .expect("(b) kit after the update");
            daemon.stop();
        },
    );
}

/// Every file below `dir`, recursively; none when `dir` does not exist.
fn files_below(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_below(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// A restic wrapper that logs the argv and the environment of every call to `<work>/calls.log`
/// and fails a step while its marker exists in `<work>`: `fail-add` (`key add`, before restic
/// runs), `fail-proof` (`snapshots` with a password file, so the check of the new key fails but
/// the stored key still opens), `fail-remove` (`key remove`), `fail-list` (`key list` after a
/// `key add`). After a `key add`, the folder named in `lock` becomes read-only.
fn failing_restic(work: &Path, bin: &Path) -> PathBuf {
    let wrapper = work.join("leaking-restic");
    let marker = |name: &str| quote_shell(&work.join(name).to_string_lossy());
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> {log}\n\
             env >> {log}\n\
             case \" $* \" in\n\
             \x20 *\" snapshots \"*\" --password-file \"*|*\" --password-file \"*\" snapshots \"*) [ -f {proof} ] && exit 1 ;;\n\
             \x20 *\" key remove \"*) [ -f {remove} ] && exit 1 ;;\n\
             \x20 *\" key list \"*) [ -f {list} ] && [ -f {added} ] && exit 1 ;;\n\
             \x20 *\" key add \"*) [ -f {add} ] && {{ echo 'injected failure' >&2; exit 1; }}\n\
             \x20   {bin} \"$@\"; rc=$?; : > {added}\n\
             \x20   [ -f {lock} ] && chmod 0500 \"$(cat {lock})\"\n\
             \x20   exit $rc ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            log = marker("calls.log"),
            proof = marker("fail-proof"),
            remove = marker("fail-remove"),
            list = marker("fail-list"),
            add = marker("fail-add"),
            added = marker("added"),
            lock = marker("lock"),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    wrapper
}

/// AC-M6-02-9 (NFR-02): each step of a recovery kit fails in turn, each with its own planted
/// passphrase: (a) `key add`, (b) the proof of the new key, (c) the `key list` after `key add`,
/// (d) `key remove` while the key is taken back, (e) the configuration write, (f) the flow record
/// write. Every call fails with `KeyFlowFailed` and the code of its step; the passphrase is in none of: (1) the D-Bus
/// error reply, (2) the configuration and the state folder, (3) the runtime folder with the flow
/// records and password files, (4) the argv and the environment of every restic call; (5) the
/// daemon log is scanned by the test process. (g) The key of (d) opens with its passphrase, so
/// restic did receive it.
#[test]
fn ac_m6_02_9_failing_steps_leak_no_passphrase() {
    run_isolated_test_planted(
        "ac_m6_02_9_failing_steps_leak_no_passphrase",
        "KESTIC_M6_02_LEAK_INNER",
        6,
        |root, planted| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M6K8");
            let bus = variant.bus_name("M6K8");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work dir");
            let wrapper = failing_restic(&work, &variant.bin);
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &wrapper));
            let client = &daemon.client;
            let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("runtime dir"))
                .join("kestic");
            let config_dir = daemon.config_path.parent().expect("config dir").to_owned();
            let set = |name: &str| fs::write(work.join(name), b"").expect("marker");
            let clear = |name: &str| {
                for n in [name, "added"] {
                    if work.join(n).exists() {
                        fs::remove_file(work.join(n)).expect("clear marker");
                    }
                }
            };
            let lock = |dir: &Path| {
                fs::write(work.join("lock"), dir.to_string_lossy().as_bytes()).expect("lock")
            };
            let mut replies = Vec::new();
            let mut remove_failed = None;
            let flows = runtime.join("key-flows");
            let steps: [(&str, &[&str], Option<&Path>, &str); 6] = [
                ("(a)", &["fail-add"], None, "not_added"),
                ("(b)", &["fail-proof"], None, "unverifiable"),
                ("(c)", &["fail-list"], None, "unverifiable"),
                ("(d)", &["fail-proof", "fail-remove"], None, "unverifiable"),
                ("(e)", &[], Some(&config_dir), "failed"),
                ("(f)", &[], Some(&flows), "runtime_dir_unusable"),
            ];
            for (i, (label, markers, locked, code)) in steps.into_iter().enumerate() {
                let repo = work.join(format!("repo{i}"));
                let (dest, _) = add_local_destination(client, &variant.bin, &repo, label, |_| {});
                for m in markers {
                    set(m);
                }
                if let Some(dir) = locked {
                    lock(dir);
                }
                let failed = client
                    .activate_recovery_kit(dest.id.as_str(), &planted[i], true, "")
                    .expect_err("the kit fails");
                if let Some(dir) = locked {
                    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                        .expect("writable again");
                    fs::remove_file(work.join("lock")).expect("unlock");
                }
                for m in markers {
                    clear(m);
                }
                clear("added");
                assert_dbus_error_name(&failed, "net.daester.Kestic.Error.KeyFlowFailed");
                assert!(
                    failed.to_string().ends_with(&format!(": {code}")),
                    "{label} failed at its step {code}"
                );
                replies.push((label, failed.to_string(), format!("{failed:?}")));
                if label == "(d)" {
                    remove_failed = Some(repo);
                }
            }

            for (label, (step, display, debug)) in replies.iter().enumerate() {
                assert_no_secret(display, &planted[label], &format!("(1) {step} D-Bus error"));
                assert_no_secret(debug, &planted[label], &format!("(1) {step} D-Bus error"));
            }
            let files = [
                ("(2) configuration", files_below(&config_dir)),
                ("(2) state folder", files_below(&daemon.state_dir)),
                ("(3) runtime folder", files_below(&runtime)),
                (
                    "(4) restic argv and environment",
                    vec![work.join("calls.log")],
                ),
            ];
            for (what, paths) in &files {
                for path in paths {
                    let text =
                        String::from_utf8_lossy(&fs::read(path).expect("read file")).into_owned();
                    for secret in planted {
                        assert_no_secret(&text, secret, &format!("{what}: {}", path.display()));
                    }
                }
            }
            let kept = remove_failed.expect("step (d) ran");
            let opened = restic(
                &variant.bin,
                &kept,
                &planted[3],
                &["snapshots", "--json"],
                &work,
            );
            assert!(
                opened.status.success(),
                "(g) restic received the passphrase"
            );
            daemon.stop();
        },
    );
}
