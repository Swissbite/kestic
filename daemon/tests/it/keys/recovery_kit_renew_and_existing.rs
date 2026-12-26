// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Recovery kit renewal (`M6-S03`) and creating a kit for an existing destination (`M6-S10`).

use crate::common;

use common::VersionDependent;
use common::daemon_rig::{DaemonRig, TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fakes::{
    StdFakes, TrayMenuEntry, click_dbusmenu_item, fetch_dbusmenu_items, wait_for_sni_service,
    wait_for_sni_service_at,
};
use common::fixtures::add_local_destination;
use common::isolation::{
    isolated_secret_store, latest_variant, restic_variants_all, restic_variants_latest,
    run_isolated_test,
};
use common::restic_spy::{key_flow_code, logging_restic};
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, assert_dbus_error_name, dbus_error_kind,
    dest_summary, wait_for_state,
};
use kestic_core::config::save_config;
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::{KitBlock, KitHint, new_kit_passphrase};
use kestic_core::model::{Destination, DestinationId, DestinationKind, KeyId, KeyOwner};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    DaemonStateDto, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient, KitActivation,
};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::LazyLock;
use std::time::Duration;
use time::macros::datetime;

const NOW: time::OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

static OLD_KIT: LazyLock<String> = LazyLock::new(strong_password);
static NEW_KIT: LazyLock<String> = LazyLock::new(strong_password);

fn restic_with_pw(bin: &Path, repo: &Path, work: &Path, password: &str, args: &[&str]) -> Output {
    let file = work.join("direct.pw");
    fs::write(&file, password).expect("password file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("mode");
    let out = Command::new(bin)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&file)
        .args(args)
        .env("RESTIC_CACHE_DIR", work.join("cache"))
        .output()
        .expect("run restic");
    fs::remove_file(&file).expect("remove password file");
    out
}

fn sorted_key_ids(bin: &Path, repo: &Path, work: &Path, password: &str) -> Vec<String> {
    let out = restic_with_pw(bin, repo, work, password, &["key", "list", "--json"]);
    let list = KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list");
    let mut ids: Vec<String> = list
        .entries()
        .iter()
        .map(|e| e.id.as_str().to_owned())
        .collect();
    ids.sort();
    ids
}

struct Rig {
    daemon: TestDaemon,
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
        let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(sub, bus, &wrapper));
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
        restic_with_pw(&self.bin, &self.repo, &self.work, password, args)
    }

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
        sorted_key_ids(&self.bin, &self.repo, &self.work, &self.password)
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

    fn stored_id(&self) -> String {
        self.keys().current().id.as_str().to_owned()
    }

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

    fn recorded_kit(&self) -> String {
        self.saved()
            .recovery_kit_key()
            .map_or_default(str::to_owned)
    }

    fn activate(&self, passphrase: &str) -> KitActivation {
        self.daemon
            .client
            .activate_kit(self.id(), passphrase, &self.recorded_kit())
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

type DestinationEdit<'a> = dyn Fn(&mut Destination) + 'a;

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
    let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(sub, bus, &wrapper));
    Rig {
        daemon,
        bin: bin.to_path_buf(),
        repo,
        work,
        dest,
        password,
    }
}

fn wait_for_kit_entry(conn: &zbus::Connection, sni: &str, label: &str) -> TrayMenuEntry {
    let mut last = Vec::new();
    let mut found = None;
    wait_until_within(Duration::from_secs(10), "the tray kit entry", || {
        last = fetch_dbusmenu_items(conn, sni);
        found = last
            .iter()
            .find(|i| i.label.starts_with("Create Recovery Kit…") && i.label == label)
            .cloned();
        found.is_some()
    });
    found.unwrap_or_else(|| {
        let labels: Vec<String> = last
            .iter()
            .map(|e| format!("{} (enabled: {})", e.label, e.enabled))
            .collect();
        panic!("no entry «{label}»: {labels:?}")
    })
}

fn hint_of(state: &DaemonStateDto, dest: &Destination) -> KitHint {
    dest_summary(state, &dest.id).kit_hint(state.secret_store_status.locked)
}

fn repo_of(dest: &Destination) -> &Path {
    match &dest.kind {
        DestinationKind::Local { path } => path,
        _ => panic!("local destination expected"),
    }
}

/// AC-M6-03-1: kit K1 exists and the renewal is confirmed: (a) K2 is added, (b) K1 is removed,
/// (c) K1 no longer opens (exit 12) and K2 opens (exit 0), (d) config names K2.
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

/// AC-M6-03-2: `key add` fails during renewal: (a) K1 stays listed, opens, stays recorded,
/// and no `key remove` runs.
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

/// When K1 could not be removed afterwards, the renewal is refused before `key add`.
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

/// `key remove` of K1 fails after K2 was added, proven and recorded: `old_kit_kept`, K2 is
/// the kit, K1 stays due for removal, and `RemoveKey` K1 removes it and clears the record.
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
/// with `InvalidInput` before restic runs.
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

/// AC-M6-03-7: stale `replaces_key_id` calls are refused with `kit_exists` without restic calls,
/// key changes, or config changes, while the recorded ID still renews.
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

/// M6-S03: crash recovery after recording K2 and pending K1 removal before `key remove` K1.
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

/// AC-M6-10-1 (a): a destination connected without a kit gets `KitHint::Missing` and enables
/// «Create Recovery Kit…» in the tray; without such a destination the entry is disabled.
#[test]
fn ac_m6_10_1_tray_offers_kit() {
    run_isolated_test(
        "ac_m6_10_1_tray_offers_kit",
        "KESTIC_AC_M6_10_1_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "S10T", NOW, |o| o.enable_scheduler = false);
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));

            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(!entry.enabled, "(a) disabled without a destination");

            let dest = rig.add_destination("NAS", |_| {});
            let config = load_config(&rig.daemon.config_path).expect("config");
            let saved = config
                .destinations
                .iter()
                .find(|d| d.id == dest.id)
                .expect("saved destination");
            assert_eq!(saved.recovery_kit_key(), None, "(a) no kit in the config");
            rig.daemon.stop();

            let rig = DaemonRig::start(root, &variant, "S10T", NOW, |o| o.enable_scheduler = false);
            let sni = wait_for_sni_service_at(&fakes.sni_conn, 1, Duration::from_secs(5));
            let state = rig.daemon.client.get_state().expect("state");
            assert_eq!(
                hint_of(&state, &dest),
                KitHint::Missing,
                "(a) the hint after the start"
            );
            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(
                entry.enabled,
                "(a) the tray entry «{}» is enabled",
                entry.label
            );

            let signals = KesticSignalCollector::start(
                &rig.daemon.bus_name,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            click_dbusmenu_item(&fakes.sni_conn, &sni, entry.id);
            let sigs = signals.wait_until(Duration::from_secs(3), |s| {
                s.iter()
                    .any(|x| matches!(x, CapturedKesticSignal::ShowWindowRequested))
            });
            assert!(
                sigs.iter()
                    .any(|x| matches!(x, CapturedKesticSignal::ShowWindowRequested)),
                "(a) the entry opens the window: {sigs:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-10-2: «Create Kit» on a destination connected without a kit adds a key, records its ID,
/// and clears the hint and tray entry; an unconfirmed attempt before changes nothing.
#[test]
fn ac_m6_10_2_kit_for_existing_destination() {
    run_isolated_test(
        "ac_m6_10_2_kit_for_existing_destination",
        "KESTIC_AC_M6_10_2_INNER",
        |root| {
            let fakes = StdFakes::start();
            for (index, variant) in restic_variants_all(VersionDependent::KeyList)
                .into_iter()
                .enumerate()
            {
                let rig = DaemonRig::start(root, &variant, "S10K", NOW, |o| {
                    o.enable_scheduler = false;
                });
                let sni = wait_for_sni_service_at(&fakes.sni_conn, index, Duration::from_secs(5));
                let work = root.join(&rig.sub);
                let repo_dir = work.join("repo-NAS");
                let (dest, password) = add_local_destination(
                    &rig.daemon.client,
                    &variant.bin,
                    &repo_dir,
                    "NAS",
                    |_| {},
                );
                let before = sorted_key_ids(&variant.bin, repo_of(&dest), &work, &password);
                let passphrase = new_kit_passphrase().expect("passphrase");

                let refused = rig
                    .daemon
                    .client
                    .activate_recovery_kit(dest.id.as_str(), &passphrase, false, "")
                    .expect_err("not confirmed");
                assert_dbus_error_name(&refused, "net.daester.Kestic.Error.InvalidInput");
                let state = rig.daemon.client.get_state().expect("state");
                assert_eq!(
                    hint_of(&state, &dest),
                    KitHint::Missing,
                    "{}: the hint stays after an unconfirmed attempt",
                    variant.label
                );

                let activation = rig
                    .daemon
                    .client
                    .activate_kit(dest.id.as_str(), &passphrase, "");
                assert!(
                    matches!(activation, KitActivation::Active),
                    "{}: the kit is created: {activation:?}",
                    variant.label
                );
                let after = sorted_key_ids(&variant.bin, repo_of(&dest), &work, &password);
                assert_eq!(
                    after.len(),
                    before.len() + 1,
                    "{}: (a) one more key",
                    variant.label
                );
                let added: Vec<&String> = after.iter().filter(|id| !before.contains(id)).collect();
                let config = load_config(&rig.daemon.config_path).expect("config");
                let saved = config
                    .destinations
                    .iter()
                    .find(|d| d.id == dest.id)
                    .expect("saved destination");
                assert_eq!(
                    saved.recovery_kit_key(),
                    added.first().map(|id| id.as_str()),
                    "{}: (b) the new key ID is in the config",
                    variant.label
                );
                let state = rig.daemon.client.get_state().expect("state");
                assert_eq!(
                    hint_of(&state, &dest),
                    KitHint::HasKit,
                    "{}: (c) the hint is gone",
                    variant.label
                );
                let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
                assert!(
                    !entry.enabled,
                    "{}: (c) the tray entry is disabled again",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-10-3: while the destination without a kit is unreachable, or its stored password is
/// rejected (restic exit 12), (a) the tray entry is disabled and (b) names the reason.
#[test]
fn ac_m6_10_3_tray_kit_disabled_with_reason() {
    run_isolated_test(
        "ac_m6_10_3_tray_kit_disabled_with_reason",
        "KESTIC_AC_M6_10_3_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "S10B", NOW, |o| o.enable_scheduler = false);
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let client = &rig.daemon.client;
            let fixture = rig.add_backup("Home", |_| {});
            let dest = &fixture.dest;

            let moved = fixture.repo_dir.with_extension("away");
            fs::rename(&fixture.repo_dir, &moved).expect("move the repository away");
            client.check_availability(true).expect("check");
            let state = wait_for_state(client, Duration::from_secs(10), "unreachable", |s| {
                !dest_summary(s, &dest.id).availability.reachable
            });
            assert_eq!(
                hint_of(&state, dest),
                KitHint::Blocked(KitBlock::Unreachable),
                "(b) the overview reason: unreachable"
            );
            let entry = wait_for_kit_entry(
                &fakes.sni_conn,
                &sni,
                "Create Recovery Kit… (First make the destination reachable)",
            );
            assert!(!entry.enabled, "(a) disabled while unreachable");

            fs::rename(&moved, &fixture.repo_dir).expect("move the repository back");
            client.check_availability(true).expect("check");
            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(entry.enabled, "enabled once reachable again");

            isolated_secret_store()
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("overwrite the stored password");
            client.start_backup(&fixture.backup_id_str).expect("start");
            let state = wait_for_state(client, Duration::from_secs(60), "exit 12", |s| {
                dest_summary(s, &dest.id).password_rejected
            });
            assert_eq!(
                hint_of(&state, dest),
                KitHint::Blocked(KitBlock::PasswordRejected),
                "(b) the overview reason: stored password rejected"
            );
            let entry = wait_for_kit_entry(
                &fakes.sni_conn,
                &sni,
                "Create Recovery Kit… (First update the saved password)",
            );
            assert!(
                !entry.enabled,
                "(a) disabled while the password is rejected"
            );

            let other = rig.add_destination("USB", |_| {});
            let state = wait_for_state(client, Duration::from_secs(5), "second dest", |s| {
                s.destinations.iter().any(|d| d.destination.id == other.id)
            });
            assert_eq!(hint_of(&state, &other), KitHint::Missing, "the second one");
            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(
                entry.enabled,
                "a destination whose kit can be created enables the entry"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-10-4 (c), daemon side: the recovery key ID reaches the config only after the
/// confirmation and the proof; an unconfirmed call and a failing proof leave it out.
#[test]
fn ac_m6_10_4_c_config_only_after_confirmation() {
    run_isolated_test(
        "ac_m6_10_4_c_config_only_after_confirmation",
        "KESTIC_AC_M6_10_4_C_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "S10C", NOW, |o| o.enable_scheduler = false);
            let repo_dir = root.join(&rig.sub).join("repo-NAS");
            let (dest, _) =
                add_local_destination(&rig.daemon.client, &variant.bin, &repo_dir, "NAS", |_| {});
            let passphrase = new_kit_passphrase().expect("passphrase");
            let recorded = || {
                load_config(&rig.daemon.config_path)
                    .expect("config")
                    .destinations
                    .into_iter()
                    .find(|d| d.id == dest.id)
                    .expect("saved destination")
                    .recovery_kit_key()
                    .map(str::to_owned)
            };

            let err = rig
                .daemon
                .client
                .activate_recovery_kit(dest.id.as_str(), &passphrase, false, "")
                .expect_err("(c) refused without the confirmation");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(recorded(), None, "(c) no key ID without the confirmation");
            assert_eq!(
                rig.wrapper.of('S', "key").len(),
                0,
                "(c) no restic key call without the confirmation"
            );

            rig.wrapper
                .fail("snapshots", 1, "Fatal: injected proof failure");
            let activation = rig
                .daemon
                .client
                .activate_kit(dest.id.as_str(), &passphrase, "");
            assert!(
                !matches!(activation, KitActivation::Active),
                "(c) the kit is not active when the proof fails: {activation:?}"
            );
            assert_eq!(recorded(), None, "(c) no key ID after a failed proof");
            rig.daemon.stop();
        },
    );
}
