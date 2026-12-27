// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Non-restic tests for password changes (M7-#386), recovery-kit renewal (M6-S03), and entered
//! password validation (M6-S38).

use crate::common;

use common::key_flow_fake::{FakeRig, OddStore, STORED, id, secret};
use kestic_core::destination::connect::normalize_new_destination_fields;
use kestic_core::destination::input::DestinationInput;
use kestic_core::destination::update::apply_destination_edit;
use kestic_core::keys::files::KeyRuntimeDir;
use kestic_core::keys::flow::{
    ExpectedRole, KeyFlow, KeyFlowError, KeyFlowLimits, KeyStep, RecoveryKeyRenewed, RemovalRefusal,
};
use kestic_core::keys::list::{KeyId, KeyOwner};
use kestic_core::keys::password::{MAX_PASSWORD_BYTES, PasswordProblem, check_password};
use kestic_core::model::{Destination, DestinationKind, PendingKeyRemoval};
use kestic_core::secrets::{SecretKind, SecretStore};
use kestic_test_support::password::{assert_no_secret, strong_password};
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::LazyLock;
use std::time::Duration;
use tempfile::TempDir;

static KIT_PW: LazyLock<String> = LazyLock::new(strong_password);
static OTHER_PW: LazyLock<String> = LazyLock::new(strong_password);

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

/// AC-M7-386-4 (c): `OddStore` SecretStore failure modes never remove the old key or leave the new password.
#[test]
fn ac_m7_386_4_c_secret_store_failure_modes() {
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
        let store = OddStore::with_stored(mode);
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
}

/// AC-M7-386-4 (d) & AC-M7-386-2 (d): pre-removal safety refusals and fail-closed runtime dir.
#[test]
fn ac_m7_386_4_d_removal_refusals() {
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

// ---------------------------------------------------------------------------
// M6-S03: Renewing the recovery kit
// ---------------------------------------------------------------------------

static OLD_KIT: LazyLock<String> = LazyLock::new(strong_password);
static NEW_KIT: LazyLock<String> = LazyLock::new(strong_password);
static OLD_OWNER: LazyLock<KeyOwner> =
    LazyLock::new(|| KeyOwner::new("kestic", "box").expect("valid owner"));

/// A rig with the Alltags key `id(1)` and the recorded recovery key `id(2)` (K1). The new key
/// (K2) the fake adds first is `id(10)`.
fn rig_with_old_kit() -> FakeRig {
    FakeRig::new(&[(&id(2), &OLD_KIT, "kestic", "box", "2026-11-01 10:00:00")])
}

fn old_kit_role() -> ExpectedRole<'static> {
    ExpectedRole::RecoveryKey {
        owner: &OLD_OWNER,
        created: "2026-11-01 10:00:00",
    }
}

fn renew(flow: &KeyFlow<'_>) -> Result<RecoveryKeyRenewed, KeyFlowError> {
    flow.renew_recovery_key(&secret(&NEW_KIT), true)
}

fn remove_old(
    flow: &KeyFlow<'_>,
    renewed: &RecoveryKeyRenewed,
    target: &str,
    role: &ExpectedRole<'_>,
) -> Result<(), KeyFlowError> {
    flow.remove_old_recovery_key(renewed, &secret(&NEW_KIT), target, role)
}

fn position(rig: &FakeRig, what: impl Fn(&common::key_flow_fake::Call) -> bool) -> Vec<usize> {
    rig.calls()
        .iter()
        .enumerate()
        .filter(|(_, c)| what(c))
        .map(|(i, _)| i)
        .collect()
}

/// AC-M6-03-6 (a): every `key add` comes before every `key remove`; a failing `key add` leads to
/// no `key remove` and K1 stays.
#[test]
fn ac_m6_03_6_a_add_before_remove() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let renewed = renew(&flow).expect("renewed");
    assert_eq!(
        renewed.entry.id,
        KeyId::parse(id(10)).expect("key id"),
        "K2 is the new key"
    );
    remove_old(&flow, &renewed, &id(2), &old_kit_role()).expect("K1 removed");
    let adds = position(&rig, |c| c.cmd == "key add");
    let removes = position(&rig, |c| c.cmd == "key remove");
    assert!(!adds.is_empty(), "(a) a key add");
    assert_eq!(removes.len(), 1, "(a) one key remove");
    assert!(
        adds.last() < removes.first(),
        "(a) every key add before every key remove"
    );
    assert_eq!(rig.key_ids(), vec![id(1), id(10)], "(a) K1 gone, K2 stays");

    let rig = rig_with_old_kit();
    rig.inject("key add", json!({"exit": 1, "times": 2}));
    let flow = rig.flow();
    assert!(renew(&flow).is_err(), "(a) the renewal fails with key add");
    assert_eq!(
        rig.count("key remove"),
        0,
        "(a) no key remove after a failed add"
    );
    assert_eq!(rig.key_ids(), vec![id(1), id(2)], "(a) K1 stays");
}

/// AC-M6-03-6 (b): a real `snapshots` with K2 comes before the removal; when it fails, nothing
/// is removed and K1 stays.
#[test]
fn ac_m6_03_6_b_new_key_proven_first() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let renewed = renew(&flow).expect("renewed");
    remove_old(&flow, &renewed, &id(2), &old_kit_role()).expect("K1 removed");
    let calls = rig.calls();
    let proofs: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.cmd == "snapshots"
                && c.argv
                    .windows(2)
                    .any(|w| w[0] == "--key-hint" && w[1] == id(10))
        })
        .map(|(i, _)| i)
        .collect();
    let removes: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.cmd == "key remove")
        .map(|(i, _)| i)
        .collect();
    assert!(!proofs.is_empty(), "(b) a snapshots proof with K2");
    assert_eq!(removes.len(), 1, "(b) one key remove");
    assert!(
        proofs[0] < removes[0],
        "(b) snapshots with K2 before key remove"
    );
    let proof_call = &calls[proofs[0]];
    assert!(
        proof_call.argv.iter().any(|a| a == "--password-file"),
        "(b) proof must authenticate with --password-file for K2, got {:?}",
        proof_call.argv
    );
    assert!(
        !proof_call.env.contains_key("RESTIC_PASSWORD_COMMAND"),
        "(b) proof must not use RESTIC_PASSWORD_COMMAND (old password)"
    );
    assert!(
        !proof_call.env.contains_key("RESTIC_PASSWORD"),
        "(b) proof must not inherit RESTIC_PASSWORD"
    );
    assert!(
        !proof_call.env.contains_key("RESTIC_PASSWORD_FILE"),
        "(b) proof must not inherit RESTIC_PASSWORD_FILE"
    );

    let rig = rig_with_old_kit();
    rig.inject("snapshots", json!({"hint": id(10), "exit": 12}));
    let flow = rig.flow();
    assert_eq!(
        renew(&flow).err(),
        Some(KeyFlowError::ProofFailed),
        "(b) the proof of K2 fails"
    );
    assert_eq!(rig.count("key remove"), 0, "(b) no key remove");
    assert!(rig.key_ids().contains(&id(2)), "(b) K1 stays");
}

/// AC-M6-03-6 (c): without the confirmation «sicher aufbewahrt» nothing is added or removed.
#[test]
fn ac_m6_03_6_c_confirmation_required() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    assert_eq!(
        flow.renew_recovery_key(&secret(&NEW_KIT), false).err(),
        Some(KeyFlowError::NotConfirmed),
        "(c) not confirmed"
    );
    assert_eq!(rig.count("key add"), 0, "(c) no key add");
    assert_eq!(rig.count("key remove"), 0, "(c) no key remove");
}

/// AC-M6-03-6 (d): right before `key remove` a fresh `key list` names K1 with its role; a
/// missing K1, another role or the current key is refused without `key remove`.
#[test]
fn ac_m6_03_6_d_fresh_list_checks_id_and_role() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let renewed = renew(&flow).expect("renewed");
    remove_old(&flow, &renewed, &id(2), &old_kit_role()).expect("K1 removed");
    let calls = rig.calls();
    let remove = position(&rig, |c| c.cmd == "key remove")[0];
    assert_eq!(
        calls[remove - 1].cmd,
        "key list",
        "(d) a key list right before key remove"
    );
    assert!(
        calls[remove].argv.contains(&id(2)),
        "(d) key remove names the full ID of K1"
    );

    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let renewed = renew(&flow).expect("renewed");
    assert_eq!(
        remove_old(&flow, &renewed, &id(7), &old_kit_role()).err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::NotListed)),
        "(d) K1 missing from the list"
    );
    let other_owner = KeyOwner::new("kestic", "elsewhere").expect("valid owner");
    let other_role = ExpectedRole::RecoveryKey {
        owner: &other_owner,
        created: "2026-11-01 10:00:00",
    };
    assert_eq!(
        remove_old(&flow, &renewed, &id(2), &other_role).err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::RoleMismatch)),
        "(d) K1 has another role"
    );
    // The key of the stored password stays in every renewal, so naming it is refused first.
    assert_eq!(
        remove_old(&flow, &renewed, &id(1), &old_kit_role()).err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::NoStayingKey)),
        "(d) the current key is never removed"
    );
    assert_eq!(rig.count("key remove"), 0, "(d) no key remove");
    assert_eq!(
        rig.key_ids(),
        vec![id(1), id(2), id(10)],
        "(d) all keys stay"
    );
}

/// AC-M6-03-6 (e): the stored key and K2 stay and are proven with `snapshots` in the removal
/// call; a failing proof of either refuses the removal.
#[test]
fn ac_m6_03_6_e_staying_keys_proven_in_the_removal() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let renewed = renew(&flow).expect("renewed");
    let before = rig.calls().len();
    remove_old(&flow, &renewed, &id(2), &old_kit_role()).expect("K1 removed");
    let calls = rig.calls();
    let removal = &calls[before..];
    let remove = removal
        .iter()
        .position(|c| c.cmd == "key remove")
        .expect("key remove");
    let proven = |key: &str| {
        removal[..remove]
            .iter()
            .any(|c| c.cmd == "snapshots" && c.argv.contains(&key.to_owned()))
    };
    assert!(
        proven(&id(1)),
        "(e) the stored key is proven in the removal"
    );
    assert!(proven(&id(10)), "(e) K2 is proven in the removal");

    for staying in [id(1), id(10)] {
        let rig = rig_with_old_kit();
        let flow = rig.flow();
        let renewed = renew(&flow).expect("renewed");
        rig.inject("snapshots", json!({"hint": staying, "exit": 12}));
        assert_eq!(
            remove_old(&flow, &renewed, &id(2), &old_kit_role()).err(),
            Some(KeyFlowError::ProofFailed),
            "(e) the proof of {staying} fails"
        );
        assert_eq!(rig.count("key remove"), 0, "(e) no key remove");
        assert!(rig.key_ids().contains(&id(2)), "(e) K1 stays");
    }
}

/// A recorded old recovery key is removed later without a new key: the stored key stays and is
/// proven, the recorded kit must still be listed, and the role is checked.
#[test]
fn pending_old_kit_removed_later() {
    let rig = FakeRig::new(&[
        (&id(2), &OLD_KIT, "kestic", "box", "2026-11-01 10:00:00"),
        (&id(3), &NEW_KIT, "kestic", "box", "2026-11-27 12:00:00"),
    ]);
    let flow = rig.flow();
    assert_eq!(
        flow.remove_pending_key(&id(2), &old_kit_role(), &[&id(9)])
            .err(),
        Some(KeyFlowError::RemovalRefused(
            RemovalRefusal::StayingKeyMissing
        )),
        "the recorded kit must be listed"
    );
    assert_eq!(
        rig.count("key remove"),
        0,
        "no key remove while it is missing"
    );
    flow.remove_pending_key(&id(2), &old_kit_role(), &[&id(3)])
        .expect("removed");
    let calls = rig.calls();
    let remove = position(&rig, |c| c.cmd == "key remove")[0];
    assert!(
        calls[..remove]
            .iter()
            .any(|c| c.cmd == "snapshots" && c.argv.contains(&id(1))),
        "the stored key is proven"
    );
    assert_eq!(rig.key_ids(), vec![id(1), id(3)], "only K1 is gone");
}

// ---------------------------------------------------------------------------
// M6-S38: Entered password validation
// ---------------------------------------------------------------------------

/// AC-M6-38-1: (a) a password with whitespace at its start or end is refused, (b) one with a
/// control character (line break, tab, NUL, the other C0 and the C1 characters) is refused, and
/// (c) umlauts, special characters, emoji and spaces inside are accepted.
#[test]
fn ac_m6_38_1_password_check_table() {
    let edge: &[&str] = &[
        " abc",
        "abc ",
        " abc ",
        "\u{a0}abc",
        "abc\u{3000}",
        "abc\u{2003}",
        "\u{85}abc",
    ];
    for (i, candidate) in edge.iter().enumerate() {
        assert_eq!(
            check_password(candidate),
            Err(PasswordProblem::EdgeWhitespace),
            "AC-M6-38-1 (a): case {i}"
        );
    }

    let control: &[&str] = &[
        "ab\ncd",
        "ab\r\ncd",
        "ab\tcd",
        "ab\0cd",
        "ab\u{1}cd",
        "ab\u{1b}cd",
        "ab\u{1f}cd",
        "ab\u{7f}cd",
        "ab\u{80}cd",
        "ab\u{9b}cd",
        "ab\u{9f}cd",
    ];
    for (i, candidate) in control.iter().enumerate() {
        assert_eq!(
            check_password(candidate),
            Err(PasswordProblem::ControlCharacter),
            "AC-M6-38-1 (b): case {i}"
        );
    }

    let accepted: &[&str] = &[
        "abc",
        "Grüezi Müesli",
        "Straße à Genève",
        "p@$$w0rd!#%&*()[]{}<>?/\\|~^`'\"",
        "🔐 backup 🦀",
        "correct horse battery staple",
        "a  b",
        "",
    ];
    for (i, candidate) in accepted.iter().enumerate() {
        assert_eq!(
            check_password(candidate),
            Ok(()),
            "AC-M6-38-1 (c): case {i}"
        );
    }
}

/// AC-M6-38-1: length limit (`MAX_PASSWORD_BYTES`), control-before-whitespace precedence, BOM,
/// and interior vs. leading NEL handling.
#[test]
fn ac_m6_38_1_password_check_limit_control_and_bom() {
    assert_eq!(
        check_password(&"x".repeat(MAX_PASSWORD_BYTES)),
        Ok(()),
        "exact limit passes"
    );
    assert_eq!(
        check_password(&"x".repeat(MAX_PASSWORD_BYTES + 1)),
        Err(PasswordProblem::TooLong),
        "over limit is TooLong"
    );
    let sample = "a".repeat(4);
    let cases = [
        (
            format!("\n{sample}"),
            Err(PasswordProblem::ControlCharacter),
            "leading newline is ControlCharacter, not EdgeWhitespace",
        ),
        (
            format!("{sample}\t"),
            Err(PasswordProblem::ControlCharacter),
            "trailing tab is ControlCharacter, not EdgeWhitespace",
        ),
        (
            format!("\u{feff}{sample}"),
            Err(PasswordProblem::EdgeWhitespace),
            "leading BOM is EdgeWhitespace",
        ),
        (
            format!("{sample}\u{85}{sample}"),
            Err(PasswordProblem::ControlCharacter),
            "interior NEL is ControlCharacter",
        ),
        (
            format!("\u{85}{sample}"),
            Err(PasswordProblem::EdgeWhitespace),
            "leading NEL stays EdgeWhitespace",
        ),
    ];
    for (candidate, expected, label) in &cases {
        assert_eq!(check_password(candidate), *expected, "{label}");
    }
}

// ---------------------------------------------------------------------------
// AC-M6-02-10: Unforgeable key-flow tokens and key mutation command scanner
// ---------------------------------------------------------------------------

/// Skips a single Rust `#[cfg(test)]` item starting right after the attribute, preserving the
/// rest of the file. Handles semicolon-terminated items (`use ...;`, `mod tests;`) and braced
/// items (`fn ... { ... }`, `mod ... { ... }`, `impl ... { ... }`).
fn skip_rust_item(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut brace_depth = 0usize;
    let mut saw_brace = false;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if b == b'/' && next == Some(b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && next == Some(b'*') {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if b == b'\'' {
            if let Some(end) = rust_char_literal_end(bytes, i) {
                i = end;
            } else {
                i += 1;
            }
        } else if b == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += if bytes[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(bytes.len());
        } else if b == b'{' {
            saw_brace = true;
            brace_depth += 1;
            i += 1;
        } else if b == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            i += 1;
            if saw_brace && brace_depth == 0 {
                return i;
            }
        } else if b == b';' && !saw_brace {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// If `bytes[i]` starts a Rust char literal (`'a'`, `'"'`, `'\''`, `'\u{...}'`), returns the
/// index right after its closing `'`; otherwise returns `None` (lifetime or label).
fn rust_char_literal_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    if bytes.get(i + 1) == Some(&b'\\') {
        let mut j = i + 3;
        while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' && j - i <= 12 {
            j += 1;
        }
        (bytes.get(j) == Some(&b'\'')).then_some(j + 1)
    } else if bytes.get(i + 2) == Some(&b'\'') {
        Some(i + 3)
    } else {
        // Multi-byte UTF-8 single scalar char literal, e.g. `'ü'`.
        let mut j = i + 2;
        while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' && j - i <= 5 {
            j += 1;
        }
        (bytes.get(j) == Some(&b'\'') && (j - i) > 1).then_some(j + 1)
    }
}

/// Returns true if production Rust source builds a restic `key add`, `key remove`, or
/// `key passwd` command (ignoring comments, char literals, and `#[cfg(test)]` items).
fn builds_key_mutation_command(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut literals: Vec<(usize, String)> = Vec::new();
    let mut fn_positions: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if b == b'/' && next == Some(b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && next == Some(b'*') {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if bytes[i..].starts_with(b"#[cfg(test)]") {
            i = skip_rust_item(bytes, i + b"#[cfg(test)]".len());
        } else if b == b'\'' {
            if let Some(end) = rust_char_literal_end(bytes, i) {
                i = end;
            } else {
                i += 1;
            }
        } else if b == b'r'
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && matches!(next, Some(b'"' | b'#'))
        {
            let mut hashes = 0usize;
            while bytes.get(i + 1 + hashes) == Some(&b'#') {
                hashes += 1;
            }
            if bytes.get(i + 1 + hashes) == Some(&b'"') {
                let start = i + 2 + hashes;
                let mut end = start;
                while end < bytes.len() {
                    if bytes[end] == b'"'
                        && (0..hashes).all(|k| bytes.get(end + 1 + k) == Some(&b'#'))
                    {
                        break;
                    }
                    end += 1;
                }
                literals.push((i, src[start..end.min(bytes.len())].to_string()));
                i = (end + 1 + hashes).min(bytes.len());
            } else {
                i += 1;
            }
        } else if b == b'"' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let end = end.min(bytes.len());
            literals.push((i, src[start..end].to_string()));
            i = (end + 1).min(bytes.len());
        } else if bytes[i..].starts_with(b"fn ")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            fn_positions.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }

    for (idx, (key_pos, key_lit)) in literals.iter().enumerate() {
        if key_lit != "key" {
            continue;
        }
        for (other_pos, other_lit) in literals.iter().skip(idx + 1).take(3) {
            if other_pos.saturating_sub(*key_pos) > 120 {
                break;
            }
            if fn_positions.iter().any(|fp| fp > key_pos && fp < other_pos) {
                break;
            }
            if matches!(other_lit.as_str(), "add" | "remove" | "passwd") {
                return true;
            }
        }
    }
    false
}

/// Self-test for `builds_key_mutation_command`.
#[test]
fn key_mutation_scanner_catches_all_forms_and_ignores_benign_code() {
    for bad in [
        r#"["key", "add"]"#,
        r#"vec!["key".to_string(), "remove".to_string()]"#,
        r#"cmd.arg("key").arg("add");"#,
        "args.push(\"key\");\nargs.push(\"remove\");",
        r#"["key", "--no-lock", "remove"]"#,
        r#"["key", "passwd"]"#,
        "vec![\n    \"key\".to_owned(),\n    \"add\".to_owned()\n]",
        r##"vec![r"key", r#"add"#]"##,
        r#"fn f() { let q = '"'; let _ = ["key", "add"]; }"#,
        "#[cfg(test)]\nfn helper() {}\nfn prod() { let _ = [\"key\", \"remove\"]; }",
    ] {
        assert!(builds_key_mutation_command(bad), "missed: {bad}");
    }
    for ok in [
        r#"// vec!["key", "add"]"#,
        r#"/* ["key", "remove"] */"#,
        r#"vec!["key".to_string(), "list".to_string()]"#,
        "fn a() { let _ = \"key\"; }\nfn b() { let _ = \"add\"; }",
        "#[cfg(test)]\nmod tests { fn t() { let _ = [\"key\", \"add\"]; } }",
    ] {
        assert!(!builds_key_mutation_command(ok), "false positive: {ok}");
    }
}

/// AC-M6-02-10: the proof tokens cannot be made outside the engine, and only the engine builds
/// `key add`, `key remove`, or `key passwd` command lines.
#[test]
fn ac_m6_02_10_key_added_is_unforgeable() {
    let root = kestic_test_support::workspace::workspace_root();
    let engine = fs::read_to_string(root.join("core/src/keys/flow.rs")).expect("engine");
    for token in ["KeyAdded", "KeyProven", "NewSecretSecured", "RemovalGrant"] {
        let start = engine
            .find(&format!("pub struct {token} {{"))
            .unwrap_or_else(|| panic!("{token} defined"));
        let body = &engine[start..start + engine[start..].find('}').expect("end")];
        assert!(
            !body
                .lines()
                .skip(1)
                .any(|l| l.trim_start().starts_with("pub")),
            "{token} has non-private fields"
        );
    }
    let flow_types = fs::read_to_string(root.join("core/src/keys/flow_types.rs")).expect("types");
    for token in ["DailyKeyConnected", "RecoveryKeyRenewed"] {
        let start = flow_types
            .find(&format!("pub struct {token} {{"))
            .unwrap_or_else(|| panic!("{token} defined"));
        let body = &flow_types[start..start + flow_types[start..].find('}').expect("end")];
        assert!(
            !body.lines().skip(1).any(|l| {
                let t = l.trim_start();
                t.contains("grant:") && (t.starts_with("pub ") || t.starts_with("pub(crate)"))
            }),
            "{token}.grant is exposed outside keys"
        );
    }
    let mut builders = Vec::new();
    for dir in ["core/src", "daemon/src", "gui/src"] {
        for file in kestic_test_support::workspace::files_with_ext(&root.join(dir), "rs") {
            let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if file_name == "tests.rs" || file_name.ends_with("_tests.rs") {
                continue;
            }
            let text = fs::read_to_string(&file).expect("source");
            if builds_key_mutation_command(&text) {
                builders.push(file.strip_prefix(&root).expect("rel").to_path_buf());
            }
        }
    }
    assert_eq!(
        builders,
        vec![std::path::PathBuf::from("core/src/keys/flow.rs")],
        "only the engine builds key add/remove/passwd"
    );
}
