// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S03: renewing the recovery kit on the key flow, with one failure injected per step into
//! a fake restic that logs every call.

use crate::common;

use common::key_flow_fake::{FakeRig, id, secret};
use kestic_core::keys::flow::{
    ExpectedRole, KeyFlow, KeyFlowError, RecoveryKeyRenewed, RemovalRefusal,
};
use kestic_core::model::{KeyId, KeyOwner};
use kestic_test_support::password::strong_password;
use serde_json::json;
use std::sync::LazyLock;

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
    let proofs = position(&rig, |c| c.cmd == "snapshots" && c.argv.contains(&id(10)));
    let removes = position(&rig, |c| c.cmd == "key remove");
    assert!(
        proofs.first() < removes.first(),
        "(b) snapshots with K2 before key remove"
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
