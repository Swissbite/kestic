// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M7-#386 (`FR-41a`): `KeyFlow::change_daily_password` and
//! `KeyFlow::remove_old_daily_key_after_change` — crash-safety at every step, Secret Service
//! failure modes, duplicate handling, step timeouts, `Destination` pending-removal persistence,
//! and real restic 0.18.0 + latest verification.

use crate::common;

use common::key_flow_fake::{FakeRig, STORED, id, secret};
use kestic_core::clock::FakeClock;
use kestic_core::destination::connect::normalize_new_destination_fields;
use kestic_core::destination::input::DestinationInput;
use kestic_core::destination::update::apply_destination_edit;
use kestic_core::keys::files::KeyRuntimeDir;
use kestic_core::keys::flow::{
    KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits, KeyStep, RemovalRefusal,
};
use kestic_core::keys::list::{KeyId, KeyList, KeyOwner};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{
    Destination, DestinationId, DestinationKind, PendingKeyRemoval, ResticProvider,
};
use kestic_core::provider::resolve_and_check;
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::restic_versions::VersionDependent;
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use time::macros::datetime;

static KIT_PW: LazyLock<String> = LazyLock::new(strong_password);
static OTHER_PW: LazyLock<String> = LazyLock::new(strong_password);

struct OddStore {
    mode: &'static str,
    value: Mutex<Option<Vec<u8>>>,
}

impl SecretStore for OddStore {
    fn set_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
        v: &SecretValue,
    ) -> Result<(), SecretError> {
        match self.mode {
            "ignores_set" => Ok(()),
            "set_fails_after_write" => {
                *self.value.lock().expect("lock") = Some(v.as_bytes().to_vec());
                Err(SecretError::LockedOrPromptRequired("locked".into()))
            }
            "locked_set" => Err(SecretError::LockedOrPromptRequired("locked".into())),
            _ => {
                let mut bytes = v.as_bytes().to_vec();
                if self.mode == "adds_newline" {
                    bytes.push(b'\n');
                }
                *self.value.lock().expect("lock") = Some(bytes);
                Ok(())
            }
        }
    }

    fn get_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        match self.mode {
            "returns_none" => Ok(None),
            "locked_get"
                if self.value.lock().expect("lock").as_deref() != Some(STORED.as_bytes()) =>
            {
                Err(SecretError::LockedOrPromptRequired("locked".into()))
            }
            _ => Ok(self
                .value
                .lock()
                .expect("lock")
                .clone()
                .map(SecretValue::from_bytes)),
        }
    }

    fn delete_secret(&self, _: &DestinationId, _: &SecretKind) -> Result<(), SecretError> {
        Ok(())
    }
}

fn rig_with_kit_and_other() -> FakeRig {
    FakeRig::new(&[
        (&id(2), &KIT_PW, "kestic", "box", "2026-11-01 10:00:00"),
        (&id(3), &OTHER_PW, "alice", "laptop", "2026-11-02 10:00:00"),
    ])
}

/// AC-M7-386-1 (a)-(f), core engine: add -> prove -> secure_stored ->
/// remove_old_daily_key_after_change executes strictly in crash-safe order, updates SecretStore
/// before `key remove`, removes only the old everyday key, keeps recovery kit & other computer's
/// key intact, and leaves no password files or secret leaks behind.
#[test]
fn ac_m7_386_1_core_change_daily_password_order_and_keys() {
    let rig = rig_with_kit_and_other();
    let new_pw_text = strong_password();
    let new_pw = secret(&new_pw_text);
    let flow = rig.flow();
    let old_entry = flow.stored_keys().expect("keys").current().clone();
    assert_eq!(old_entry.id.as_str(), id(1), "(a) initial stored key");

    let changed = flow
        .change_daily_password(&new_pw)
        .expect("(a)-(c) change_daily_password");
    assert_ne!(changed.entry.id, old_entry.id, "(a) new_id != old_id");
    let stored = rig
        .store
        .get_secret(&rig.destination.id, &SecretKind::Repo)
        .expect("get")
        .expect("stored");
    assert_eq!(
        stored.as_bytes(),
        new_pw_text.as_bytes(),
        "(c) SecretStore updated before key remove"
    );
    assert_eq!(
        rig.count("key remove"),
        0,
        "(c) no key remove ran before remove_old_daily_key_after_change"
    );

    let kit_id = id(2);
    flow.remove_old_daily_key_after_change(&changed, &old_entry, &[kit_id.as_str()])
        .expect("(d) remove old daily key");
    flow.finish().expect("finish");

    let calls = rig.calls();
    let add_at = calls.iter().position(|c| c.cmd == "key add").expect("add");
    let prove_at = calls
        .iter()
        .position(|c| c.cmd == "snapshots")
        .expect("prove");
    let remove_at = calls
        .iter()
        .position(|c| c.cmd == "key remove")
        .expect("remove");
    assert!(add_at < prove_at, "(a)-(b) key add precedes snapshots");
    assert!(
        prove_at < remove_at,
        "(b)-(d) snapshots precedes key remove"
    );

    let add_call = &calls[add_at];
    assert!(
        add_call.argv.iter().any(|a| a == "--new-password-file"),
        "(a) key add uses --new-password-file: {:?}",
        add_call.argv
    );
    let prove_snap = &calls[prove_at];
    for expected in [
        "--json",
        "--no-lock",
        "--latest",
        "1",
        "--key-hint",
        changed.entry.id.as_str(),
        "--password-file",
    ] {
        assert!(
            prove_snap.argv.iter().any(|a| a == expected),
            "(b) prove snapshots missing required flag or key-hint"
        );
    }
    assert!(
        !prove_snap.env.contains_key("RESTIC_PASSWORD_COMMAND"),
        "(b) prove snapshots must not pass RESTIC_PASSWORD_COMMAND: {:?}",
        prove_snap.env
    );
    let prove_list = calls[add_at + 1..remove_at]
        .iter()
        .find(|c| {
            c.cmd == "key list"
                && c.argv.iter().any(|a| a == "--password-file")
                && c.argv.iter().any(|a| a == changed.entry.id.as_str())
        })
        .expect("(b) prove key list with --password-file and --key-hint <new_id>");
    for expected in [
        "--json",
        "--no-lock",
        "--key-hint",
        changed.entry.id.as_str(),
    ] {
        assert!(
            prove_list.argv.iter().any(|a| a == expected),
            "(b) prove key list missing required flag or key-hint"
        );
    }
    assert!(
        !prove_list.env.contains_key("RESTIC_PASSWORD_COMMAND"),
        "(b) prove key list must not pass RESTIC_PASSWORD_COMMAND: {:?}",
        prove_list.env
    );
    let remove_call = &calls[remove_at];
    for expected in [
        old_entry.id.as_str(),
        "--key-hint",
        changed.entry.id.as_str(),
    ] {
        assert!(
            remove_call.argv.iter().any(|a| a == expected),
            "(d) key remove missing target id or key-hint"
        );
    }

    let ids = rig.key_ids();
    assert!(!ids.contains(&id(1)), "(d) old daily key removed");
    assert!(
        ids.iter().any(|k| k == changed.entry.id.as_str()),
        "(d) new daily key kept"
    );
    assert!(ids.contains(&id(2)), "(e) recovery kit key kept");
    assert!(ids.contains(&id(3)), "(f) other computer key kept");
    assert!(rig.password_files().is_empty(), "(a) password file deleted");
    assert!(!rig.record_exists(), "flow record removed on finish");
    assert_no_secret(&format!("{calls:?}"), &new_pw_text, "calls");
    assert_no_secret(&format!("{calls:?}"), &STORED, "calls");
}

/// AC-M7-386-4 (a)-(b): simulated errors at `key add` (not stored, stored on exit 1, duplicate
/// `copies: 2`) and `prove`.
#[test]
fn ac_m7_386_4_core_add_and_prove_failures() {
    // (a) `key add` fails without storing anything (both attempts) -> no `key remove`, SecretStore untouched.
    let rig = rig_with_kit_and_other();
    rig.inject(
        "key add",
        json!({"exit": 1, "times": 2, "stderr": "backend error"}),
    );
    let err = rig
        .flow()
        .change_daily_password(&secret(&strong_password()))
        .err()
        .expect("(a) add failure");
    assert!(
        matches!(err, KeyFlowError::NotAdded),
        "(a) expected NotAdded"
    );
    assert_eq!(rig.count("key remove"), 0, "(a) no key remove");
    assert_eq!(rig.key_ids(), vec![id(1), id(2), id(3)], "(a) keys intact");
    assert_eq!(
        rig.store
            .get_secret(&rig.destination.id, &SecretKind::Repo)
            .expect("get")
            .expect("some")
            .as_bytes(),
        STORED.as_bytes(),
        "(a) SecretStore untouched"
    );

    // (a2) `key add` exits 1 after storing the key -> reconcile adopts it without a second add.
    let rig = rig_with_kit_and_other();
    rig.inject(
        "key add",
        json!({"exit": 1, "store": true, "stderr": "connection reset"}),
    );
    let flow = rig.flow();
    let old = flow.stored_keys().expect("keys").current().clone();
    let changed = flow
        .change_daily_password(&secret(&strong_password()))
        .expect("(a2) reconcile adopts key stored before exit 1");
    assert_eq!(rig.count("key add"), 1, "(a2) no duplicate key add");
    flow.remove_old_daily_key_after_change(&changed, &old, &[id(2).as_str()])
        .expect("(a2) remove old");
    assert!(!rig.key_ids().contains(&id(1)), "(a2) old key removed");

    // (a3) `key add` stores two copies (`copies: 2`) -> duplicate removed after `secure_stored`.
    let rig = rig_with_kit_and_other();
    rig.inject("key add", json!({"exit": 1, "store": true, "copies": 2}));
    let flow = rig.flow();
    let old = flow.stored_keys().expect("keys").current().clone();
    let changed = flow
        .change_daily_password(&secret(&strong_password()))
        .expect("(a3) duplicate cleaned up");
    flow.remove_old_daily_key_after_change(&changed, &old, &[id(2).as_str()])
        .expect("(a3) remove old");
    assert_eq!(
        rig.key_ids().len(),
        3,
        "(a3) exactly new daily + kit + other remain"
    );
    assert!(rig.key_ids().iter().any(|k| k == changed.entry.id.as_str()));

    // (a4) `key add` stores two copies (`copies: 2`) and removing the duplicate fails ->
    // `flow.added_keys()` keeps the leftover duplicate so callers can avoid deleting the record.
    let rig = rig_with_kit_and_other();
    rig.inject("key add", json!({"exit": 1, "store": true, "copies": 2}));
    rig.inject("key remove", json!({"exit": 1, "stderr": "append-only"}));
    let flow = rig.flow();
    let changed = flow
        .change_daily_password(&secret(&strong_password()))
        .expect("(a4) succeeds when duplicate cleanup fails");
    assert!(
        flow.added_keys().iter().any(|k| k.id != changed.entry.id),
        "(a4) leftover duplicate stays tracked in flow.added_keys()"
    );

    // (b) `prove` (`snapshots`) fails -> SecretStore untouched, old key untouched.
    let rig = rig_with_kit_and_other();
    rig.inject("snapshots", json!({"exit": 12}));
    let err = rig
        .flow()
        .change_daily_password(&secret(&strong_password()))
        .err()
        .expect("(b) proof failure");
    assert!(
        matches!(err, KeyFlowError::ProofFailed),
        "(b) expected ProofFailed"
    );
    assert_eq!(rig.count("key remove"), 0, "(b) no key remove");
    assert_eq!(
        rig.store
            .get_secret(&rig.destination.id, &SecretKind::Repo)
            .expect("get")
            .expect("some")
            .as_bytes(),
        STORED.as_bytes(),
        "(b) SecretStore untouched"
    );
}

/// AC-M7-386-4 (c)-(d): `OddStore` SecretStore failure modes and pre-removal safety refusals.
#[test]
fn ac_m7_386_4_core_secret_store_and_removal_refusals() {
    // (c) SecretStore failure modes (`OddStore`): never removes old key, never leaves new pw.
    for mode in [
        "ignores_set",
        "returns_none",
        "locked_set",
        "locked_get",
        "adds_newline",
        "set_fails_after_write",
    ] {
        let rig = rig_with_kit_and_other();
        let new_pw_text = strong_password();
        let store = OddStore {
            mode,
            value: Mutex::new(Some(STORED.as_bytes().to_vec())),
        };
        let err = rig
            .flow_with_store(&store)
            .change_daily_password(&secret(&new_pw_text))
            .err()
            .expect("(c) store failure must fail");
        assert!(
            matches!(
                err,
                KeyFlowError::SecretNotSecured(_) | KeyFlowError::SecretStoreLocked(_)
            ),
            "(c) mode {mode}: expected SecretNotSecured or SecretStoreLocked"
        );
        assert_eq!(rig.count("key remove"), 0, "(c) mode {mode}: no key remove");
        assert!(rig.key_ids().contains(&id(1)), "(c) mode {mode}: old kept");
        assert!(rig.key_ids().contains(&id(2)), "(c) mode {mode}: kit kept");
        assert_ne!(
            store.value.lock().expect("lock").as_deref(),
            Some(new_pw_text.as_bytes()),
            "(c) mode {mode}: new password not left in store"
        );
    }

    // (d) Pre-removal safety refusals: recovery key in `present`, active key, wrong role, missing
    // present kit key.
    let rig = rig_with_kit_and_other();
    let flow = rig.flow();
    let old = flow.stored_keys().expect("keys").current().clone();
    let changed = flow
        .change_daily_password(&secret(&strong_password()))
        .expect("changed");

    let kit_entry = flow
        .stored_keys()
        .expect("keys")
        .get(&id(2))
        .expect("kit")
        .clone();
    let err = flow
        .remove_old_daily_key_after_change(&changed, &kit_entry, &[id(2).as_str()])
        .expect_err("(d) must refuse removing key in present");
    assert!(
        matches!(err, KeyFlowError::RemovalRefused(RemovalRefusal::NotListed)),
        "(d) expected RemovalRefused(NotListed) for recovery key"
    );
    assert_eq!(rig.count("key remove"), 0, "(d) no key remove called");

    let err = flow
        .remove_old_daily_key_after_change(&changed, &changed.entry, &[id(2).as_str()])
        .expect_err("(d) must refuse removing staying key");
    assert!(
        matches!(
            err,
            KeyFlowError::RemovalRefused(RemovalRefusal::NoStayingKey)
        ),
        "(d) expected RemovalRefused(NoStayingKey) for staying key"
    );

    let mut wrong_role = old.clone();
    wrong_role.owner = KeyOwner::new(wrong_role.owner.user(), "other-host").expect("owner");
    let err = flow
        .remove_old_daily_key_after_change(&changed, &wrong_role, &[id(2).as_str()])
        .expect_err("(d) must refuse role mismatch");
    assert!(
        matches!(
            err,
            KeyFlowError::RemovalRefused(RemovalRefusal::RoleMismatch)
        ),
        "(d) expected RemovalRefused(RoleMismatch)"
    );

    let missing_kit = id(99);
    let err = flow
        .remove_old_daily_key_after_change(&changed, &old, &[missing_kit.as_str()])
        .expect_err("(d) must refuse when present key missing");
    assert!(
        matches!(
            err,
            KeyFlowError::RemovalRefused(RemovalRefusal::StayingKeyMissing)
        ),
        "(d) expected RemovalRefused(StayingKeyMissing)"
    );

    let mut missing_target = old.clone();
    missing_target.id = KeyId::parse(id(88)).expect("key id");
    let err = flow
        .remove_old_daily_key_after_change(&changed, &missing_target, &[id(2).as_str()])
        .expect_err("(d) must refuse unlisted target id");
    assert!(
        matches!(err, KeyFlowError::RemovalRefused(RemovalRefusal::NotListed)),
        "(d) expected RemovalRefused(NotListed) for unlisted target id"
    );

    rig.inject("snapshots", json!({"exit": 12}));
    let err = flow
        .remove_old_daily_key_after_change(&changed, &old, &[id(2).as_str()])
        .expect_err("(d) must refuse key remove when pre-remove snapshots proof fails");
    assert!(
        matches!(err, KeyFlowError::ProofFailed),
        "(d) expected ProofFailed on pre-remove snapshots exit 12"
    );

    // If `key list` reports `old` as `current`, removal is refused with `RemovalRefusal::CurrentKey`.
    let fake_list = serde_json::to_string(&json!([
        {"current": true, "id": old.id.as_str(), "userName": old.owner.user(), "hostName": old.owner.host(), "created": old.created},
        {"current": false, "id": changed.entry.id.as_str(), "userName": changed.entry.owner.user(), "hostName": changed.entry.owner.host(), "created": changed.entry.created},
        {"current": false, "id": id(2), "userName": "kestic", "hostName": "box", "created": "2026-11-01 10:00:00"}
    ]))
    .expect("json");
    rig.inject("key list", json!({"stdout": fake_list, "skip": 1}));
    let err = flow
        .remove_old_daily_key_after_change(&changed, &old, &[id(2).as_str()])
        .expect_err("(d) must refuse removing key reported as current");
    assert!(
        matches!(
            err,
            KeyFlowError::RemovalRefused(RemovalRefusal::CurrentKey)
        ),
        "(d) expected RemovalRefused(CurrentKey)"
    );
    assert_eq!(rig.count("key remove"), 0, "(d) still zero key removes");

    // AC-M7-386-2 (d): unset and symlinked `$XDG_RUNTIME_DIR` fail closed without `/tmp` fallback.
    assert!(
        KeyRuntimeDir::open(None).is_err(),
        "AC-M7-386-2 (d): missing XDG_RUNTIME_DIR fails closed"
    );
    let sym_tmp = TempDir::new().expect("tempdir");
    let real_rt = sym_tmp.path().join("real-rt");
    fs::create_dir(&real_rt).expect("mkdir");
    fs::set_permissions(&real_rt, fs::Permissions::from_mode(0o700)).expect("chmod");
    let link_rt = sym_tmp.path().join("link-rt");
    symlink(&real_rt, &link_rt).expect("symlink");
    assert!(
        KeyRuntimeDir::open(Some(link_rt.as_os_str())).is_err(),
        "AC-M7-386-2 (d): symlinked XDG_RUNTIME_DIR fails closed"
    );
}

/// Story contract State Table Row 9: hanging `key add`, `prove`, and `key remove` hit
/// `KeyFlowLimits`, terminate cleanly, and keep old/new keys consistent.
#[test]
fn ac_m7_386_row9_step_timeouts() {
    // Only shorten the limit under test (`change` vs `check`) and keep the other at default
    // (matching `m6_s02_key_flow.rs`) so non-hanging fake-restic steps cannot time out under CI
    // CPU load while injected 10 s hangs still hit the limit cleanly.
    let change_limits = KeyFlowLimits {
        change: Duration::from_secs(2),
        kill_grace: Duration::from_millis(500),
        ..KeyFlowLimits::default()
    };
    let check_limits = KeyFlowLimits {
        check: Duration::from_secs(2),
        kill_grace: Duration::from_millis(500),
        ..KeyFlowLimits::default()
    };

    let rig = rig_with_kit_and_other();
    rig.inject("key add", json!({"hang": 10, "times": 2}));
    let err = KeyFlow::new(rig.deps(change_limits), &rig.destination)
        .expect("flow")
        .change_daily_password(&secret(&strong_password()))
        .err()
        .expect("timeout during key add");
    assert!(
        matches!(err, KeyFlowError::NotAdded),
        "expected NotAdded on key add timeout, got: {}",
        common::flow_error_kind(&err)
    );
    assert_eq!(
        rig.count("key add"),
        2,
        "key add retried once after timeout"
    );
    assert_eq!(rig.count("key remove"), 0, "no remove after add timeout");
    assert_eq!(
        rig.store
            .get_secret(&rig.destination.id, &SecretKind::Repo)
            .expect("get")
            .expect("some")
            .as_bytes(),
        STORED.as_bytes(),
        "old secret untouched after add timeout"
    );

    let rig = rig_with_kit_and_other();
    rig.inject("snapshots", json!({"hang": 10}));
    let err = KeyFlow::new(rig.deps(check_limits), &rig.destination)
        .expect("flow")
        .change_daily_password(&secret(&strong_password()))
        .err()
        .expect("timeout during prove");
    assert!(
        matches!(
            err,
            KeyFlowError::Unverifiable {
                step: KeyStep::ProveKey,
                ..
            }
        ),
        "expected Unverifiable(ProveKey) on prove timeout, got: {}",
        common::flow_error_kind(&err)
    );
    assert_eq!(rig.count("key remove"), 0, "no remove after prove timeout");
    assert_eq!(
        rig.store
            .get_secret(&rig.destination.id, &SecretKind::Repo)
            .expect("get")
            .expect("some")
            .as_bytes(),
        STORED.as_bytes(),
        "old secret untouched after prove timeout"
    );

    let rig = rig_with_kit_and_other();
    let new_pw = strong_password();
    let flow = KeyFlow::new(rig.deps(change_limits), &rig.destination).expect("flow");
    let old = flow.stored_keys().expect("keys").current().clone();
    let changed = flow
        .change_daily_password(&secret(&new_pw))
        .expect("changed");
    rig.inject("key remove", json!({"hang": 10}));
    let err = flow
        .remove_old_daily_key_after_change(&changed, &old, &[id(2).as_str()])
        .expect_err("timeout during remove");
    assert!(
        matches!(err, KeyFlowError::NotRemoved),
        "expected NotRemoved on key remove timeout, got: {}",
        common::flow_error_kind(&err)
    );
    assert_eq!(rig.count("key remove"), 1, "key remove was invoked");
    assert_eq!(
        rig.store
            .get_secret(&rig.destination.id, &SecretKind::Repo)
            .expect("get")
            .expect("some")
            .as_bytes(),
        new_pw.as_bytes(),
        "new secret stays stored after remove timeout"
    );
    assert!(rig.key_ids().contains(&id(1)), "old key still listed");
}

/// AC-M7-386-5 (b): `Destination.daily_key_pending_removal` survives `apply_destination_edit`
/// (same repo), is cleared on `new_repository = true` (`init`), and client-forged values are
/// cleared by `normalize_new_destination_fields`.
#[test]
fn ac_m7_386_5_destination_edit_and_connect_handle_daily_key_pending_removal() {
    let mut current = Destination::new(
        "Repo",
        DestinationKind::Local {
            path: "/tmp/repo-a".into(),
        },
    )
    .expect("dest");
    let pending = PendingKeyRemoval {
        key_id: KeyId::parse(id(1)).expect("key id"),
        owner: KeyOwner::parse("kestic@box").expect("owner"),
        created: "2026-12-01 10:00:00".to_owned(),
    };
    current.daily_key_pending_removal = Some(pending.clone());

    let mut same_repo = current.clone();
    same_repo.name = "Renamed".to_owned();
    same_repo.daily_key_pending_removal = None;
    apply_destination_edit(&current, &mut same_repo, false);
    assert_eq!(
        same_repo.daily_key_pending_removal,
        Some(pending.clone()),
        "(b) same-repo edit preserves daily_key_pending_removal"
    );

    let mut reinit = current.clone();
    apply_destination_edit(&current, &mut reinit, true);
    assert_eq!(
        reinit.daily_key_pending_removal, None,
        "(b) init clears daily_key_pending_removal"
    );

    let mut forged = current.clone();
    forged.daily_key_pending_removal = Some(pending.clone());
    normalize_new_destination_fields(&mut forged);
    assert_eq!(
        forged.daily_key_pending_removal, None,
        "(b) forged daily_key_pending_removal cleared on new destination"
    );

    // Wire compatibility + DestinationInput separation (#503): full Destination round-trips
    // `daily_key_pending_removal`, while `DestinationInput` strips it on new destinations and
    // preserves/clears it via `apply_to_existing`.
    let wire_json = serde_json::to_string(&current).expect("serialize Destination");
    let roundtrip: Destination = serde_json::from_str(&wire_json).expect("deserialize Destination");
    assert_eq!(
        roundtrip.daily_key_pending_removal,
        Some(pending.clone()),
        "(b) Destination wire round-trip preserves daily_key_pending_removal"
    );
    let input: DestinationInput =
        serde_json::from_str(&wire_json).expect("deserialize DestinationInput");
    let fresh = input
        .clone()
        .into_new_destination()
        .expect("into_new_destination");
    assert_eq!(
        fresh.daily_key_pending_removal, None,
        "(b) DestinationInput ignores forged daily_key_pending_removal"
    );
    let edited_same = input
        .apply_to_existing(&current, false)
        .expect("apply_to_existing same repo");
    assert_eq!(
        edited_same.daily_key_pending_removal,
        Some(pending),
        "(b) DestinationInput::apply_to_existing(false) preserves daily_key_pending_removal"
    );
    let edited_new = input
        .apply_to_existing(&current, true)
        .expect("apply_to_existing new repo");
    assert_eq!(
        edited_new.daily_key_pending_removal, None,
        "(b) DestinationInput::apply_to_existing(true) clears daily_key_pending_removal"
    );
}

fn restic_with_pw(bin: &Path, repo: &Path, pw: &str, args: &[&str]) -> std::process::Output {
    Command::new(bin)
        .arg("-r")
        .arg(repo)
        .args(args)
        .env("RESTIC_PASSWORD", pw)
        .env("RESTIC_CACHE_DIR", repo.with_file_name("cache"))
        .output()
        .expect("run restic")
}

struct FileBackedStore {
    path: PathBuf,
}

impl SecretStore for FileBackedStore {
    fn set_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
        v: &SecretValue,
    ) -> Result<(), SecretError> {
        fs::write(&self.path, v.as_bytes()).map_err(|e| SecretError::Io(e.to_string()))
    }
    fn get_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        let bytes = fs::read(&self.path).map_err(|e| SecretError::Io(e.to_string()))?;
        Ok(Some(SecretValue::from_bytes(bytes)))
    }
    fn delete_secret(&self, _: &DestinationId, _: &SecretKind) -> Result<(), SecretError> {
        Ok(())
    }
}

/// AC-M7-386-1 against real restic **0.18.0 and latest**: changes everyday password while keeping
/// both the recovery kit key and an unrelated computer's key valid.
#[test]
fn ac_m7_386_1_real_restic_both_versions_keeps_kit_and_other_key() {
    let binaries = common::restic_binaries_all(VersionDependent::KeyList);
    for (label, bin) in &binaries {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let tpl = copy_template_repo(bin, &repo_dir);
        let old_pw = tpl.password;
        let kit_pw = strong_password();
        let other_pw = strong_password();
        let new_pw = strong_password();

        let kit_file = dir.path().join("kit.pw");
        fs::write(&kit_file, &kit_pw).expect("write kit pw");
        assert!(
            restic_with_pw(
                bin,
                &repo_dir,
                &old_pw,
                &[
                    "key",
                    "add",
                    "--new-password-file",
                    kit_file.to_str().unwrap()
                ],
            )
            .status
            .success(),
            "{label}: add kit key"
        );
        fs::remove_file(&kit_file).expect("rm kit pw");

        let other_file = dir.path().join("other.pw");
        fs::write(&other_file, &other_pw).expect("write other pw");
        assert!(
            restic_with_pw(
                bin,
                &repo_dir,
                &old_pw,
                &[
                    "key",
                    "add",
                    "--host",
                    "other-laptop",
                    "--new-password-file",
                    other_file.to_str().unwrap(),
                ],
            )
            .status
            .success(),
            "{label}: add other key"
        );
        fs::remove_file(&other_file).expect("rm other pw");

        let kit_list_out = restic_with_pw(bin, &repo_dir, &kit_pw, &["key", "list", "--json"]);
        let kit_id = KeyList::parse(&String::from_utf8_lossy(&kit_list_out.stdout))
            .expect("kit key list")
            .current()
            .id
            .clone();

        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: repo_dir.clone(),
            },
        )
        .expect("dest");
        let pw_backing = dir.path().join("stored.secret");
        fs::write(&pw_backing, &old_pw).expect("seed backing");
        let helper = dir.path().join("kestic-secret-helper.sh");
        fs::write(
            &helper,
            format!(
                "#!/bin/sh\ncat '{}'\n",
                pw_backing.to_string_lossy().replace('\'', "'\\''")
            ),
        )
        .expect("write helper");
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).expect("chmod");

        let file_store = FileBackedStore { path: pw_backing };
        let runtime_root = dir.path().join("runtime");
        fs::create_dir_all(&runtime_root).expect("runtime");
        fs::set_permissions(&runtime_root, fs::Permissions::from_mode(0o700)).expect("0700");
        let runtime_dir = KeyRuntimeDir::open(Some(runtime_root.as_os_str())).expect("runtime dir");
        let resolved = resolve_and_check(&ResticProvider::Custom { path: bin.clone() })
            .expect("resolve restic");
        let clock = FakeClock::new(datetime!(2026-12-09 07:00 UTC));
        let flow = KeyFlow::new(
            KeyFlowDeps {
                resolved: &resolved,
                kestic_binary: &helper,
                secret_store: &file_store,
                clock: &clock,
                cache_dir: None,
                runtime_dir,
                limits: KeyFlowLimits::default(),
                ssh_config: None,
            },
            &dest,
        )
        .expect("flow");

        let old_entry = flow.stored_keys().expect("keys").current().clone();
        let changed = flow
            .change_daily_password(&SecretText::from_string(new_pw.clone()))
            .expect("change_daily_password");
        assert_ne!(changed.entry.id, old_entry.id, "{label}: (a) new != old");
        flow.remove_old_daily_key_after_change(&changed, &old_entry, &[kit_id.as_str()])
            .expect("(d) remove old key");
        flow.finish().expect("finish");

        assert_eq!(
            restic_with_pw(bin, &repo_dir, &old_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(12),
            "{label}: (d) old password fails with Exit 12"
        );
        assert_eq!(
            restic_with_pw(bin, &repo_dir, &new_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(0),
            "{label}: (d) new password opens repo"
        );
        assert_eq!(
            restic_with_pw(bin, &repo_dir, &kit_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(0),
            "{label}: (e) recovery kit stays valid"
        );
        assert_eq!(
            restic_with_pw(bin, &repo_dir, &other_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(0),
            "{label}: (f) other computer key stays valid"
        );
    }
}
