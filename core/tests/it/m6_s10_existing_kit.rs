// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S10: creating the recovery kit for an existing destination that has only its Alltags key,
//! with one failure injected per step into a fake restic that logs every call.

use crate::common;

use common::key_flow_fake::{Call, FakeRig, id, secret};
use kestic_core::keys::flow::{KeyFlowError, RecoveryKeyCreated, RemovalRefusal};
use kestic_test_support::password::strong_password;
use serde_json::json;
use std::sync::LazyLock;

static KIT: LazyLock<String> = LazyLock::new(strong_password);

/// An existing destination: the repository has only the stored Alltags key `id(1)`. The first
/// key the fake adds is `id(10)`.
fn existing_destination() -> FakeRig {
    FakeRig::new(&[])
}

fn create(rig: &FakeRig) -> Result<RecoveryKeyCreated, KeyFlowError> {
    rig.flow().create_recovery_key(&secret(&KIT), true)
}

fn positions(rig: &FakeRig, what: impl Fn(&Call) -> bool) -> Vec<usize> {
    rig.calls()
        .iter()
        .enumerate()
        .filter(|(_, c)| what(c))
        .map(|(i, _)| i)
        .collect()
}

fn flag(call: &Call, name: &str) -> Option<String> {
    let at = call.argv.iter().position(|a| a == name)?;
    call.argv.get(at + 1).cloned()
}

/// AC-M6-10-4 (a): a failing `key add` leads to no `key remove`, and the Alltags key stays the
/// only key and still opens the repository.
#[test]
fn ac_m6_10_4_a_failed_add_keeps_every_key() {
    let rig = existing_destination();
    rig.inject("key add", json!({"exit": 1, "times": 2}));
    assert!(create(&rig).is_err(), "(a) the kit fails with key add");
    assert_eq!(
        rig.count("key remove"),
        0,
        "(a) no key remove after a failed add"
    );
    assert_eq!(rig.key_ids(), vec![id(1)], "(a) the Alltags key stays");
    let listed = rig.flow().stored_keys().expect("(a) the stored key opens");
    assert_eq!(
        listed.current().id.as_str(),
        id(1),
        "(a) the stored key is still the current key"
    );
}

/// AC-M6-10-4 (b): `snapshots` with the new passphrase runs before the kit counts as created;
/// when it fails, the kit is not created.
#[test]
fn ac_m6_10_4_b_new_passphrase_proven_before_created() {
    let rig = existing_destination();
    let created = create(&rig).expect("kit created");
    assert_eq!(created.entry.id.as_str(), id(10), "the new recovery key");
    let proofs = positions(&rig, |c| {
        c.cmd == "snapshots" && flag(c, "--key-hint") == Some(id(10))
    });
    let adds = positions(&rig, |c| c.cmd == "key add");
    assert!(!adds.is_empty(), "(b) a key add ran");
    assert!(!proofs.is_empty(), "(b) snapshots with the new passphrase");
    assert!(
        adds.last() < proofs.first(),
        "(b) the proof follows the key add"
    );

    let rig = existing_destination();
    rig.inject("snapshots", json!({"hint": id(10), "exit": 12}));
    assert_eq!(
        create(&rig).err(),
        Some(KeyFlowError::ProofFailed),
        "(b) a failing proof: the kit is not created"
    );
    assert!(
        rig.key_ids().contains(&id(1)),
        "(b) the Alltags key stays after the failed proof"
    );
}

/// AC-M6-10-4 (c): without the confirmation «sicher aufbewahrt» restic is not called at all and
/// no new key is recorded.
#[test]
fn ac_m6_10_4_c_nothing_without_confirmation() {
    let rig = existing_destination();
    assert_eq!(
        rig.flow().create_recovery_key(&secret(&KIT), false).err(),
        Some(KeyFlowError::NotConfirmed),
        "(c) not confirmed"
    );
    assert!(rig.calls().is_empty(), "(c) no restic call");
    assert_eq!(rig.record_new_id(), None, "(c) no new key recorded");
    assert_eq!(rig.key_ids(), vec![id(1)], "(c) no key added");
}

/// AC-M6-10-4 (d): the duplicate a `key add` left behind is removed, but never the key the
/// removal accesses the repository with; a fresh `key list` that marks the duplicate as current
/// refuses the removal without `key remove`.
#[test]
fn ac_m6_10_4_d_current_key_never_removed() {
    let rig = existing_destination();
    rig.inject("key add", json!({"copies": 2}));
    create(&rig).expect("kit created");
    let calls = rig.calls();
    let removes: Vec<&Call> = calls.iter().filter(|c| c.cmd == "key remove").collect();
    assert_eq!(removes.len(), 1, "(d) the duplicate is removed");
    for remove in &removes {
        let target = remove
            .argv
            .iter()
            .position(|a| a == "remove")
            .map(|i| &remove.argv[i + 1]);
        assert_ne!(target, Some(&id(1)), "(d) never the Alltags key");
        assert_ne!(
            target.cloned(),
            flag(remove, "--key-hint"),
            "(d) never the key the removal accesses with"
        );
    }
    // The fresh list opens the repository with the key the removal uses; it is the last one
    // with that key before the removal.
    let remove_at = positions(&rig, |c| c.cmd == "key remove")[0];
    let access = flag(&calls[remove_at], "--key-hint");
    let fresh = calls[..remove_at]
        .iter()
        .rposition(|c| c.cmd == "key list" && flag(c, "--key-hint") == access)
        .expect("(d) a fresh key list before the removal");
    let lists_before = calls[..fresh]
        .iter()
        .filter(|c| c.cmd == "key list")
        .count();
    let removed = removes[0].argv[removes[0]
        .argv
        .iter()
        .position(|a| a == "remove")
        .expect("target")
        + 1]
    .clone();

    let rig = existing_destination();
    rig.inject("key add", json!({"copies": 2}));
    let listed = json!([
        {"current": false, "id": id(1), "userName": "kestic", "hostName": "box",
         "created": "2026-11-01 10:00:00"},
        {"current": removed == id(10), "id": id(10), "userName": "kestic", "hostName": "box",
         "created": "2026-11-27 12:10:00"},
        {"current": removed == id(11), "id": id(11), "userName": "kestic", "hostName": "box",
         "created": "2026-11-27 12:11:00"},
    ]);
    rig.inject(
        "key list",
        json!({"skip": lists_before, "stdout": listed.to_string()}),
    );
    assert_eq!(
        create(&rig).err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::CurrentKey)),
        "(d) the current key is refused"
    );
    assert_eq!(rig.count("key remove"), 0, "(d) no key remove");
    assert!(rig.key_ids().contains(&id(1)), "(d) the Alltags key stays");
}

/// AC-M6-10-4 (e): the Alltags key stays and is proven with `snapshots` in the same flow; when
/// that proof fails, the kit is not created.
#[test]
fn ac_m6_10_4_e_alltags_key_untouched_and_proven() {
    let rig = existing_destination();
    create(&rig).expect("kit created");
    let add = positions(&rig, |c| c.cmd == "key add")[0];
    let calls = rig.calls();
    assert!(
        calls[add..]
            .iter()
            .any(|c| c.cmd == "snapshots" && flag(c, "--key-hint") == Some(id(1))),
        "(e) the Alltags key is proven after the key add"
    );
    assert_eq!(
        rig.key_ids(),
        vec![id(1), id(10)],
        "(e) the Alltags key stays beside the new key"
    );

    let rig = existing_destination();
    rig.inject("snapshots", json!({"hint": id(1), "exit": 12}));
    assert_eq!(
        create(&rig).err(),
        Some(KeyFlowError::ProofFailed),
        "(e) the proof of the Alltags key fails"
    );
    assert_eq!(rig.count("key remove"), 0, "(e) no key remove");
    assert!(rig.key_ids().contains(&id(1)), "(e) the Alltags key stays");
}
