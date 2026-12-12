// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S03 over D-Bus with real restic: `ActivateRecoveryKit` on a destination with a kit renews
//! it (new key added, proven and recorded, then the old key removed), keeps the old kit when the
//! new key cannot be added, and keeps the old key recorded for `RemoveKey` when only its removal
//! fails.

use crate::common;
use common::VersionDependent;

use common::key_flow::logging_restic;
use common::m3::{
    M3Daemon, M3DaemonOpts, add_local_destination, assert_dbus_error_name, dbus_error_kind,
    restic_variants_all, restic_variants_latest, spawn_m3_daemon,
};
use common::run_isolated_test;
use kestic_core::config::save_config;
use kestic_core::keys::list::KeyList;
use kestic_core::model::{Destination, DestinationId, KeyId, KeyOwner};
use kestic_core::restic::quote_shell;
use kestic_daemon::dbus_api::{KESTIC_OBJECT_PATH, KesticClient, KitActivation};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::LazyLock;

/// The passphrase of the first kit (K1), new for every test process.
static OLD_KIT: LazyLock<String> = LazyLock::new(strong_password);
/// The passphrase of the renewed kit (K2), new for every test process.
static NEW_KIT: LazyLock<String> = LazyLock::new(strong_password);

/// One destination with its repository, the logging restic wrapper and the daemon.
struct Rig {
    daemon: M3Daemon,
    bin: PathBuf,
    repo: PathBuf,
    work: PathBuf,
    dest: Destination,
    password: String,
}

impl Rig {
    fn start(root: &Path, sub: &str, bus: &str, bin: &Path) -> Self {
        let work = root.join(sub);
        fs::create_dir_all(&work).expect("work dir");
        let wrapper = logging_restic(&work, bin);
        let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(sub, bus, &wrapper));
        let repo = work.join("repo");
        let (dest, password) = add_local_destination(&daemon.client, bin, &repo, "Repo", |_| {});
        Self {
            daemon,
            bin: bin.to_path_buf(),
            repo,
            work,
            dest,
            password,
        }
    }

    fn id(&self) -> &str {
        self.dest.id.as_str()
    }

    fn restic(&self, password: &str, args: &[&str]) -> Output {
        let file = self.work.join("direct.pw");
        fs::write(&file, password).expect("password file");
        let out = Command::new(&self.bin)
            .arg("-r")
            .arg(&self.repo)
            .arg("--password-file")
            .arg(&file)
            .args(args)
            .env("RESTIC_CACHE_DIR", self.work.join("cache"))
            .output()
            .expect("run restic");
        fs::remove_file(&file).expect("remove password file");
        out
    }

    /// The exit code of `snapshots` with `password`.
    fn opens(&self, password: &str) -> Option<i32> {
        self.restic(password, &["snapshots", "--json"])
            .status
            .code()
    }

    fn keys(&self) -> KeyList {
        let out = self.restic(&self.password, &["key", "list", "--json"]);
        KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list parses")
    }

    fn key_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .keys()
            .entries()
            .iter()
            .map(|e| e.id.as_str().to_owned())
            .collect();
        ids.sort();
        ids
    }

    fn saved(&self) -> Destination {
        load_config(&self.daemon.config_path)
            .expect("config")
            .destination(&self.dest.id)
            .cloned()
            .expect("destination")
    }

    fn kit_id(&self) -> String {
        self.saved()
            .recovery_kit_key()
            .map(str::to_owned)
            .expect("kit recorded")
    }

    /// The stored key, the one the stored password opens.
    fn stored_id(&self) -> String {
        self.keys().current().id.as_str().to_owned()
    }

    /// The restic calls the daemon made so far, one line of arguments each.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn fail(&self, marker: &str) {
        fs::write(self.work.join(marker), b"").expect("marker");
    }

    fn heal(&self, marker: &str) {
        fs::remove_file(self.work.join(marker)).expect("remove marker");
    }

    /// The recorded kit, empty when there is none: what a client that shows it sends as the kit
    /// it replaces.
    fn recorded_kit(&self) -> String {
        self.saved()
            .recovery_kit_key()
            .map_or_default(str::to_owned)
    }

    /// Activates a kit from a client that shows the recorded kit.
    fn activate(&self, passphrase: &str) -> KitActivation {
        self.daemon
            .client
            .activate_kit(self.id(), passphrase, &self.recorded_kit())
    }
}

/// The `KeyFlowCode` of a `KeyFlowFailed` reply.
fn key_flow_code(err: &zbus::Error) -> String {
    assert_dbus_error_name(err, "net.daester.Kestic.Error.KeyFlowFailed");
    match err {
        zbus::Error::MethodError(_, Some(message), _) => message.clone(),
        other => panic!("no message: {}", dbus_error_kind(other)),
    }
}

fn kit_code(outcome: &KitActivation) -> String {
    let err = match outcome {
        KitActivation::Active => return "active".to_owned(),
        KitActivation::ActiveOldKitKept(err)
        | KitActivation::NotActive(err)
        | KitActivation::PossiblyNotActive(err) => err,
    };
    match err {
        kestic_daemon::dbus_api::KesticDbusError::KeyFlowFailed(code) => code.clone(),
        other => format!("{other:?}"),
    }
}

/// AC-M6-03-1: kit K1 exists and the renewal is confirmed: (a) K2 is added by `key add`, (b) then
/// K1 is removed by `key remove`, (c) the K1 passphrase no longer opens the repository (exit 12)
/// and the K2 passphrase does (exit 0), (d) the configuration names K2 as the kit.
#[test]
fn ac_m6_03_1_renew_replaces_the_recovery_key() {
    run_isolated_test(
        "ac_m6_03_1_renew_replaces_the_recovery_key",
        "KESTIC_M6_03_RENEW_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let rig = Rig::start(
                    root,
                    &variant.sub("M6R1"),
                    &variant.bus_name("M6R1"),
                    &variant.bin,
                );
                assert!(
                    matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                    "{label}: K1"
                );
                let k1 = rig.kit_id();
                let before = rig.calls().len();

                assert!(
                    matches!(rig.activate(&NEW_KIT), KitActivation::Active),
                    "{label}: renewed"
                );
                let calls = rig.calls().split_off(before);
                let add = calls.iter().position(|c| c.contains("key add"));
                let remove = calls
                    .iter()
                    .position(|c| c.contains("key remove") && c.contains(&k1));
                assert!(add.is_some(), "{label}: (a) K2 added by key add");
                assert!(remove.is_some(), "{label}: (b) K1 removed by key remove");
                assert!(add < remove, "{label}: (b) key remove after key add");
                assert_eq!(rig.opens(&OLD_KIT), Some(12), "{label}: (c) K1 refused");
                assert_eq!(rig.opens(&NEW_KIT), Some(0), "{label}: (c) K2 opens");
                let k2 = rig.kit_id();
                assert_ne!(k2, k1, "{label}: (d) the kit changed");
                let mut expected = vec![rig.stored_id(), k2];
                expected.sort();
                assert_eq!(
                    rig.key_ids(),
                    expected,
                    "{label}: (d) the stored key and K2"
                );
                assert_eq!(
                    rig.saved().pending_kit_removal(),
                    None,
                    "{label}: (d) nothing due for removal"
                );
                assert_eq!(
                    rig.opens(&rig.password),
                    Some(0),
                    "{label}: the stored password opens"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-03-2: `key add` fails during the renewal: (a) K1 stays listed, still opens the
/// repository, stays recorded as the kit, and no `key remove` runs.
#[test]
fn ac_m6_03_2_failed_add_keeps_the_old_kit() {
    run_isolated_test(
        "ac_m6_03_2_failed_add_keeps_the_old_kit",
        "KESTIC_M6_03_ADD_FAILS_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let label = variant.label;
                let rig = Rig::start(
                    root,
                    &variant.sub("M6R2"),
                    &variant.bus_name("M6R2"),
                    &variant.bin,
                );
                assert!(
                    matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                    "{label}: K1"
                );
                let k1 = rig.kit_id();
                let keys_before = rig.key_ids();
                let marker = "fail-add";
                let before = rig.calls().len();
                rig.fail(marker);
                let outcome = rig.activate(&NEW_KIT);
                rig.heal(marker);
                assert!(
                    !matches!(
                        outcome,
                        KitActivation::Active | KitActivation::ActiveOldKitKept(_)
                    ),
                    "{label} {marker}: the renewal failed"
                );
                assert!(
                    rig.key_ids().contains(&k1),
                    "{label} {marker}: (a) K1 stays listed"
                );
                assert_eq!(
                    rig.opens(&OLD_KIT),
                    Some(0),
                    "{label} {marker}: (a) K1 opens"
                );
                assert_eq!(rig.kit_id(), k1, "{label} {marker}: (a) K1 stays the kit");
                assert!(
                    !rig.calls()[before..]
                        .iter()
                        .any(|c| c.contains("key remove") && c.contains(&k1)),
                    "{label} {marker}: (a) no key remove of K1"
                );
                assert_eq!(
                    rig.key_ids(),
                    keys_before,
                    "{label} {marker}: a stored K2 is taken back"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// When K1 could not be removed afterwards (it is the key of the stored password, or its role
/// does not match the record), the renewal is refused before any `key add` and nothing changes.
#[test]
fn renewal_refused_before_add_when_k1_cannot_be_removed() {
    run_isolated_test(
        "renewal_refused_before_add_when_k1_cannot_be_removed",
        "KESTIC_M6_03_PRECHECK_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let (sub, bus) = (variant.sub("M6R3"), variant.bus_name("M6R3"));
            let mut rig = Rig::start(root, &sub, &bus, &variant.bin);
            assert!(
                matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                "K1"
            );
            let k1 = rig.kit_id();
            let stored = rig.stored_id();
            let edits: [(&str, Box<DestinationEdit<'_>>); 2] = [
                (
                    "the kit is the stored key",
                    Box::new(|d: &mut Destination| {
                        if let Some(active) =
                            d.recovery_kit.as_mut().and_then(|k| k.active.as_mut())
                        {
                            active.key_id = KeyId::parse(stored.clone()).expect("key id");
                        }
                    }),
                ),
                (
                    "another user@host",
                    Box::new(|d: &mut Destination| {
                        if let Some(active) =
                            d.recovery_kit.as_mut().and_then(|k| k.active.as_mut())
                        {
                            active.owner =
                                Some(KeyOwner::parse("someone@elsewhere").expect("owner"));
                        }
                    }),
                ),
            ];
            for (what, edit) in edits {
                rig = restart_with(rig, root, &sub, &bus, &variant.bin, |d| {
                    if let Some(active) = d.recovery_kit.as_mut().and_then(|k| k.active.as_mut()) {
                        active.key_id = KeyId::parse(k1.clone()).expect("key id");
                    }
                    edit(d);
                });
                let recorded = rig.saved();
                let keys_before = rig.key_ids();
                let before = rig.calls().len();
                let err = rig
                    .daemon
                    .client
                    .activate_recovery_kit(rig.id(), &NEW_KIT, true, &rig.recorded_kit())
                    .expect_err("refused");
                assert_eq!(key_flow_code(&err), "removal_refused", "{what}: code");
                assert!(
                    !rig.calls()[before..].iter().any(|c| c.contains("key add")),
                    "{what}: no key add"
                );
                assert_eq!(rig.key_ids(), keys_before, "{what}: keys unchanged");
                assert_eq!(rig.saved(), recorded, "{what}: configuration unchanged");
            }
            rig.daemon.stop();
        },
    );
}

type DestinationEdit<'a> = dyn Fn(&mut Destination) + 'a;

/// Stops the daemon of `rig`, changes its destination in the configuration and starts it again.
fn restart_with(
    rig: Rig,
    root: &Path,
    sub: &str,
    bus: &str,
    bin: &Path,
    edit: impl FnOnce(&mut Destination),
) -> Rig {
    let id = rig.dest.id.clone();
    restart_after(rig, root, sub, bus, bin, |config_path| {
        let mut config = load_config(config_path).expect("config");
        let target = config
            .destinations
            .iter_mut()
            .find(|d| d.id == id)
            .expect("destination");
        edit(target);
        save_config(config_path, &config).expect("save config");
    })
}

/// Stops the daemon of `rig`, runs `prepare` with the configuration path and starts it again.
fn restart_after(
    rig: Rig,
    root: &Path,
    sub: &str,
    bus: &str,
    bin: &Path,
    prepare: impl FnOnce(&Path),
) -> Rig {
    let Rig {
        daemon,
        dest,
        password,
        work,
        repo,
        ..
    } = rig;
    let config_path = daemon.config_path.clone();
    daemon.stop();
    prepare(&config_path);
    let wrapper = work.join("logging-restic");
    let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(sub, bus, &wrapper));
    Rig {
        daemon,
        bin: bin.to_path_buf(),
        repo,
        work,
        dest,
        password,
    }
}

/// `key remove` of K1 fails after K2 was added, proven and recorded: the reply is
/// `old_kit_kept`, K2 is the kit and K1 stays recorded as due for removal; both open. A further
/// renewal is refused with `old_kit_pending`; `RemoveKey` K1 then removes it and clears the
/// record.
#[test]
fn old_kit_kept_when_removal_fails() {
    run_isolated_test(
        "old_kit_kept_when_removal_fails",
        "KESTIC_M6_03_KEPT_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let rig = Rig::start(
                root,
                &variant.sub("M6R4"),
                &variant.bus_name("M6R4"),
                &variant.bin,
            );
            assert!(
                matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                "K1"
            );
            let k1 = rig.kit_id();
            rig.fail("fail-remove");
            let outcome = rig.activate(&NEW_KIT);
            assert_eq!(kit_code(&outcome), "old_kit_kept", "reply");
            assert!(
                matches!(outcome, KitActivation::ActiveOldKitKept(_)),
                "the new kit is active"
            );
            let k2 = rig.kit_id();
            assert_ne!(k2, k1, "K2 is the kit");
            assert_eq!(
                rig.saved()
                    .pending_kit_removal()
                    .map(|p| p.key_id.as_str().to_owned()),
                Some(k1.clone()),
                "K1 is due for removal"
            );
            assert_eq!(rig.opens(&OLD_KIT), Some(0), "K1 still opens");
            assert_eq!(rig.opens(&NEW_KIT), Some(0), "K2 opens");

            let before = rig.calls().len();
            let third = strong_password();
            let err = rig
                .daemon
                .client
                .activate_recovery_kit(rig.id(), &third, true, &k2)
                .expect_err("renewal while K1 is due");
            assert_eq!(key_flow_code(&err), "old_kit_pending", "refused");
            assert!(
                !rig.calls()[before..].iter().any(|c| c.contains("key add")),
                "no key add while K1 is due"
            );

            let err = rig
                .daemon
                .client
                .remove_key(rig.id(), &k1)
                .expect_err("RemoveKey fails while key remove fails");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.KeyFlowFailed");
            assert_eq!(
                rig.saved()
                    .pending_kit_removal()
                    .map(|p| p.key_id.as_str().to_owned()),
                Some(k1.clone()),
                "K1 stays due after a failed RemoveKey"
            );
            rig.heal("fail-remove");
            rig.daemon
                .client
                .remove_key(rig.id(), &k1)
                .unwrap_or_else(|e| panic!("RemoveKey: {}", dbus_error_kind(&e)));
            assert_eq!(rig.opens(&OLD_KIT), Some(12), "K1 removed");
            assert_eq!(rig.opens(&NEW_KIT), Some(0), "K2 still opens");
            assert_eq!(
                rig.saved().pending_kit_removal(),
                None,
                "nothing due for removal"
            );
            assert_eq!(rig.kit_id(), k2, "K2 stays the kit");
            rig.daemon.stop();
        },
    );
}

/// `RemoveKey` accepts only the full ID recorded as due for removal; every other form is refused
/// with `InvalidInput` before restic runs. A due key is removed also when the recorded kit is no
/// longer listed, and a due key that is already gone only clears the record.
#[test]
fn remove_key_only_for_the_pending_kit() {
    run_isolated_test(
        "remove_key_only_for_the_pending_kit",
        "KESTIC_M6_03_REMOVE_KEY_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let rig = Rig::start(
                root,
                &variant.sub("M6R5"),
                &variant.bus_name("M6R5"),
                &variant.bin,
            );
            let client = &rig.daemon.client;
            let stored = rig.stored_id();
            let err = client
                .remove_key(rig.id(), &stored)
                .expect_err("nothing due");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            assert!(
                matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                "K1"
            );
            let k1 = rig.kit_id();
            rig.fail("fail-remove");
            assert_eq!(kit_code(&rig.activate(&NEW_KIT)), "old_kit_kept", "K1 kept");
            rig.heal("fail-remove");
            let k2 = rig.kit_id();

            let before = rig.calls().len();
            for wrong in [
                k1[..12].to_owned(),
                k1.to_uppercase(),
                format!(" {k1}"),
                format!("{k1}\n"),
                format!("-{}", &k1[1..]),
                String::new(),
                stored.clone(),
                k2.clone(),
            ] {
                let err = client.remove_key(rig.id(), &wrong).expect_err("refused");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            }
            let err = client
                .remove_key(DestinationId::generate().expect("id").as_str(), &k1)
                .expect_err("unknown destination");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotFound");
            assert_eq!(rig.calls().len(), before, "no restic call for a refused ID");

            let out = rig.restic(&rig.password, &["key", "remove", &k2]);
            assert!(out.status.success(), "K2 removed outside of Kestic");
            client
                .remove_key(rig.id(), &k1)
                .unwrap_or_else(|e| panic!("RemoveKey without K2: {}", dbus_error_kind(&e)));
            assert_eq!(rig.key_ids(), vec![stored], "only the stored key stays");
            assert_eq!(
                rig.saved().pending_kit_removal(),
                None,
                "nothing due for removal"
            );
            rig.daemon.stop();
        },
    );
}

/// A failed renewal whose new key K2' could not be taken back records K2' as due for removal
/// while K1 stays the kit. `RemoveKey` K2' removes only K2' and keeps the stored key and K1.
#[test]
fn remove_key_removes_a_left_over_key_and_keeps_the_kit() {
    run_isolated_test(
        "remove_key_removes_a_left_over_key_and_keeps_the_kit",
        "KESTIC_M6_03_LEFT_OVER_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let rig = Rig::start(
                root,
                &variant.sub("M6R6"),
                &variant.bus_name("M6R6"),
                &variant.bin,
            );
            assert!(
                matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                "K1"
            );
            let k1 = rig.kit_id();
            let stored = rig.stored_id();
            rig.fail("fail-proof");
            rig.fail("fail-remove");
            let outcome = rig.activate(&NEW_KIT);
            rig.heal("fail-proof");
            rig.heal("fail-remove");
            assert!(
                !matches!(
                    outcome,
                    KitActivation::Active | KitActivation::ActiveOldKitKept(_)
                ),
                "the renewal failed"
            );
            assert_eq!(rig.kit_id(), k1, "K1 stays the kit");
            let left = rig
                .saved()
                .pending_kit_removal()
                .map(|p| p.key_id.as_str().to_owned())
                .expect("K2' due for removal");
            assert_ne!(left, k1, "the due key is the new one");

            rig.daemon
                .client
                .remove_key(rig.id(), &left)
                .unwrap_or_else(|e| panic!("RemoveKey: {}", dbus_error_kind(&e)));
            let mut expected = vec![stored, k1.clone()];
            expected.sort();
            assert_eq!(rig.key_ids(), expected, "only K2' is gone");
            assert_eq!(rig.opens(&OLD_KIT), Some(0), "K1 still opens");
            assert_eq!(rig.kit_id(), k1, "K1 stays the kit");
            rig.daemon.stop();
        },
    );
}

/// AC-M6-03-7: kit K1 is recorded and a second client still shows no kit (or an older kit):
/// (a) its call with `replaces_key_id` `""` is refused with `kit_exists`, (b) no restic call
/// runs, the keys stay as they were and the configuration is unchanged, (c) K1 still opens and
/// stays the kit, and (d) an ID that is not the recorded kit is refused the same way, also when
/// no kit is recorded. The recorded ID then still renews: the refusals leave nothing held.
#[test]
fn ac_m6_03_7_stale_kit_call_is_refused() {
    run_isolated_test(
        "ac_m6_03_7_stale_kit_call_is_refused",
        "KESTIC_M6_03_STALE_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let label = variant.label;
                let rig = Rig::start(
                    root,
                    &variant.sub("M6R7"),
                    &variant.bus_name("M6R7"),
                    &variant.bin,
                );
                let other = KesticClient::connect(&rig.daemon.bus_name, KESTIC_OBJECT_PATH)
                    .expect("second client");
                let stored = rig.stored_id();
                let err = other
                    .activate_recovery_kit(rig.id(), &NEW_KIT, true, &stored)
                    .expect_err("an ID while no kit is recorded");
                assert_eq!(
                    key_flow_code(&err),
                    "kit_exists",
                    "{label}: (d) an ID without a recorded kit"
                );
                assert_eq!(rig.key_ids(), vec![stored], "{label}: (d) no key added");

                assert!(
                    matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                    "{label}: K1 from the first client"
                );
                let k1 = rig.kit_id();
                let keys_before = rig.key_ids();
                let config_before = fs::read(&rig.daemon.config_path).expect("config");
                let calls_before = rig.calls().len();
                let stale = [
                    ("(a)", String::new()),
                    ("(d)", rig.stored_id()),
                    ("(d)", k1[..12].to_owned()),
                    ("(d)", k1.to_uppercase()),
                ];
                for (part, replaces) in stale {
                    let err = other
                        .activate_recovery_kit(rig.id(), &NEW_KIT, true, &replaces)
                        .expect_err("stale call refused");
                    assert_eq!(
                        key_flow_code(&err),
                        "kit_exists",
                        "{label}: {part} refused for {replaces:?}"
                    );
                    assert_eq!(
                        rig.calls().len(),
                        calls_before,
                        "{label}: (b) no restic call for {replaces:?}"
                    );
                    assert_eq!(
                        rig.key_ids(),
                        keys_before,
                        "{label}: (b) keys unchanged for {replaces:?}"
                    );
                    assert_eq!(
                        fs::read(&rig.daemon.config_path).expect("config"),
                        config_before,
                        "{label}: (b) configuration unchanged for {replaces:?}"
                    );
                }
                assert_eq!(rig.opens(&OLD_KIT), Some(0), "{label}: (c) K1 opens");
                assert_eq!(rig.kit_id(), k1, "{label}: (c) K1 stays the kit");
                assert_eq!(rig.opens(&NEW_KIT), Some(12), "{label}: (b) no K2");

                assert!(
                    matches!(
                        KitActivation::from_reply(
                            other
                                .activate_recovery_kit(rig.id(), &NEW_KIT, true, &k1)
                                .map_err(Into::into)
                        ),
                        KitActivation::Active
                    ),
                    "{label}: the recorded ID renews"
                );
                assert_eq!(rig.opens(&NEW_KIT), Some(0), "{label}: K2 opens");
                assert_eq!(rig.opens(&OLD_KIT), Some(12), "{label}: K1 removed");
                rig.daemon.stop();
            }
        },
    );
}

/// M6-S03: the daemon dies after it recorded K2 as the kit and K1 as due for removal, before
/// `key remove` K1. The crash is simulated: right before `key remove` the restic wrapper saves the
/// configuration and the flow records, the removal fails, and the saved files are put back before
/// the daemon starts again. After the restart the flow record is dropped, a renewal from a window that
/// still shows K1 or no kit is refused with `kit_exists`, one that shows K2 with
/// `old_kit_pending`, and `RemoveKey` K1 removes K1 while K2 still opens.
#[test]
fn renewal_crash_before_key_remove_then_remove_key() {
    run_isolated_test(
        "renewal_crash_before_key_remove_then_remove_key",
        "KESTIC_M6_03_CRASH_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let (sub, bus) = (variant.sub("M6R8"), variant.bus_name("M6R8"));
            let rig = Rig::start(root, &sub, &bus, &variant.bin);
            assert!(
                matches!(rig.activate(&OLD_KIT), KitActivation::Active),
                "K1"
            );
            let k1 = rig.kit_id();
            let flows = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("runtime dir"))
                .join("kestic/key-flows");
            let saved = rig.work.join("at-crash");
            fs::create_dir_all(saved.join("key-flows")).expect("crash dir");
            // Saves what a daemon killed right before `key remove` leaves on disk.
            fs::write(
                rig.work.join("on-remove"),
                format!(
                    "cp {config} {saved}/config.toml && cp -a {flows}/. {saved}/key-flows/ && exit 1\n",
                    config = quote_shell(&rig.daemon.config_path.to_string_lossy()),
                    saved = quote_shell(&saved.to_string_lossy()),
                    flows = quote_shell(&flows.to_string_lossy()),
                ),
            )
            .expect("crash hook");
            assert_eq!(kit_code(&rig.activate(&NEW_KIT)), "old_kit_kept", "renewal");
            fs::remove_file(rig.work.join("on-remove")).expect("remove crash hook");
            let k2 = rig.kit_id();
            let rig = restart_after(rig, root, &sub, &bus, &variant.bin, |config_path| {
                fs::copy(saved.join("config.toml"), config_path).expect("config at the crash");
                fs::remove_dir_all(&flows).expect("clear flow records");
                fs::create_dir_all(&flows).expect("flow records dir");
                for entry in fs::read_dir(saved.join("key-flows")).expect("saved records") {
                    let entry = entry.expect("saved record");
                    fs::copy(entry.path(), flows.join(entry.file_name())).expect("flow record");
                }
            });
            let at_crash = rig.saved();
            assert_eq!(
                at_crash.recovery_kit_key(),
                Some(k2.as_str()),
                "K2 recorded"
            );
            assert_eq!(
                at_crash.pending_kit_removal().map(|p| p.key_id.as_str()),
                Some(k1.as_str()),
                "K1 due for removal"
            );
            assert!(rig.key_ids().contains(&k1), "K1 still listed");
            assert_eq!(
                fs::read_dir(&flows).expect("flow records").count(),
                0,
                "the record of the interrupted flow is dropped at start"
            );

            let client = &rig.daemon.client;
            for stale in [String::new(), k1.clone()] {
                let err = client
                    .activate_recovery_kit(rig.id(), &NEW_KIT, true, &stale)
                    .expect_err("stale renewal");
                assert_eq!(key_flow_code(&err), "kit_exists", "stale {stale:?}");
            }
            let err = client
                .activate_recovery_kit(rig.id(), &strong_password(), true, &k2)
                .expect_err("renewal while K1 is due");
            assert_eq!(key_flow_code(&err), "old_kit_pending", "K2 shown");

            client
                .remove_key(rig.id(), &k1)
                .unwrap_or_else(|e| panic!("RemoveKey: {}", dbus_error_kind(&e)));
            assert_eq!(rig.opens(&OLD_KIT), Some(12), "K1 removed");
            assert_eq!(rig.opens(&NEW_KIT), Some(0), "K2 still opens");
            assert_eq!(rig.kit_id(), k2, "K2 stays the kit");
            assert_eq!(
                rig.saved().pending_kit_removal(),
                None,
                "nothing due for removal"
            );
            rig.daemon.stop();
        },
    );
}
