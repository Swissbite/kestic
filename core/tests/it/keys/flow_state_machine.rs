// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S02a: the rules of the key write path (AC-M6-02-9 to -14), each checked by a failure
//! injected at its step into a fake restic that logs every call.

use crate::common;

use common::key_flow_fake::{FakeRig, OddStore, STORED, id, secret};
use kestic_core::destination::generic::{EnvVar, GenericInputError, validate_variable_name};
use kestic_core::keys::files::FlowKind;
use kestic_core::keys::flow::{
    ExpectedRole, KEY_CHANGE_LIMIT, KEY_CHECK_LIMIT, KeyFlow, KeyFlowError, KeyFlowLimits, KeyStep,
    RemovalGrant, RemovalRefusal, Staying, StayingAccess,
};
use kestic_core::model::{DestinationKind, KeyId, KeyOwner};
use kestic_core::secrets::{SecretKind, SecretStore};
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::process::is_process_alive;
use kestic_test_support::wait::wait_until_within;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::LazyLock;
use std::time::Duration;

static OLD_KIT: LazyLock<String> = LazyLock::new(strong_password);
static NEW_KIT: LazyLock<String> = LazyLock::new(strong_password);
static OLD_OWNER: LazyLock<KeyOwner> =
    LazyLock::new(|| KeyOwner::new("kestic", "box").expect("valid owner"));

fn kid(n: u32) -> KeyId {
    KeyId::parse(id(n)).expect("valid key id")
}

/// A rig with the Alltags key `id(1)` and an old recovery key `id(2)`.
fn rig_with_old_kit() -> FakeRig {
    FakeRig::new(&[(&id(2), &OLD_KIT, "kestic", "box", "2026-11-01 10:00:00")])
}

fn old_kit_role() -> ExpectedRole<'static> {
    ExpectedRole::RecoveryKey {
        owner: &OLD_OWNER,
        created: "2026-11-01 10:00:00",
    }
}

/// Renews the kit on the engine: add the new key, prove it, confirm it, and return the grant.
fn add_new_kit(flow: &KeyFlow<'_>) -> Result<RemovalGrant, KeyFlowError> {
    let new = secret(&NEW_KIT);
    let added = flow.add_key(&new, FlowKind::CreateRecoveryKit, 0)?;
    let proven = flow.prove(&added, &new)?;
    let secured = flow.confirm_recovery_kit(&added, true)?;
    Ok(RemovalGrant::new(&added, &proven, &secured).expect("grant"))
}

fn remove_old_kit(flow: &KeyFlow<'_>, grant: &RemovalGrant) -> Result<(), KeyFlowError> {
    let new = secret(&NEW_KIT);
    flow.remove_key(
        grant,
        &id(2),
        &old_kit_role(),
        &[
            Staying {
                id: kid(10),
                access: StayingAccess::Secret(&new),
            },
            Staying {
                id: kid(1),
                access: StayingAccess::Stored,
            },
        ],
        &[],
    )
}

/// AC-M6-02-10: (a) every `key add` comes before every `key remove`; (b) a failing `key add`
/// that stored nothing leads to no `key remove`, and a `key add` that failed after storing its
/// key is found by the reconciliation without a second `key add`.
#[test]
fn ac_m6_02_10_add_before_remove() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    remove_old_kit(&flow, &grant).expect("old kit removed");
    let calls = rig.calls();
    let last_add = calls.iter().rposition(|c| c.cmd == "key add").expect("add");
    let first_remove = calls
        .iter()
        .position(|c| c.cmd == "key remove")
        .expect("remove");
    assert!(last_add < first_remove, "(a) key add before key remove");

    let rig = rig_with_old_kit();
    rig.inject("key add", json!({"exit": 1}));
    let result = rig
        .flow()
        .add_key(&secret(&NEW_KIT), FlowKind::CreateRecoveryKit, 0);
    assert_eq!(result.err(), Some(KeyFlowError::NotAdded), "(b) not added");
    assert_eq!(rig.count("key remove"), 0, "(b) no key remove");
    assert_eq!(rig.key_ids(), vec![id(1), id(2)], "(b) old keys unchanged");

    let rig = rig_with_old_kit();
    rig.inject("key add", json!({"exit": 1, "store": true}));
    let added = rig
        .flow()
        .add_key(&secret(&NEW_KIT), FlowKind::CreateRecoveryKit, 1)
        .expect("found by reconciliation");
    assert_eq!(added.entry().id, kid(10), "(b) stored key adopted");
    assert_eq!(rig.count("key add"), 1, "(b) no second key add");
}

/// AC-M6-02-10: only exit 12 of the reconciliation means "nothing stored"; exit 1, 10, 11, a
/// kill or an output that is no key list stop the flow with the record kept, without retry.
#[test]
fn ac_m6_02_10_only_exit_12_means_absent() {
    for injected in [
        json!({"exit": 1}),
        json!({"exit": 10}),
        json!({"exit": 11}),
        json!({"exit": 0, "stdout": "{\"not\":\"a list\"}"}),
    ] {
        let rig = rig_with_old_kit();
        rig.inject("key add", json!({"exit": 1}));
        // The pre-check and the list before `key add` come first; the third `key list` is the
        // reconciliation, which gets the injected answer.
        let mut item = injected.clone();
        item["skip"] = json!(2);
        rig.inject("key list", item);
        let result = rig
            .flow()
            .add_key(&secret(&NEW_KIT), FlowKind::CreateRecoveryKit, 1);
        assert!(
            matches!(result, Err(KeyFlowError::Unverifiable { .. })),
            "{injected}: {}",
            common::flow_result_kind(&result)
        );
        assert_eq!(rig.count("key add"), 1, "{injected}: no retry");
        assert!(rig.record_exists(), "{injected}: record kept");
    }
}

/// AC-M6-02-10: a key another computer adds meanwhile is neither adopted nor removed; a real
/// duplicate of this flow is removed only through the removal rules; a password some key
/// already has is refused before `key add`.
#[test]
fn ac_m6_02_10_foreign_key_is_never_removed() {
    let rig = FakeRig::new(&[]);
    rig.inject("key add", json!({"foreign": true}));
    let created = rig
        .flow()
        .create_recovery_key(&secret(&NEW_KIT), true)
        .expect("kit");
    assert_eq!(created.entry.id, kid(10), "own key adopted");
    assert!(rig.key_ids().contains(&id(11)), "foreign key stays");
    assert_eq!(rig.count("key remove"), 0, "foreign key never removed");

    let rig = FakeRig::new(&[]);
    rig.inject("key add", json!({"copies": 2}));
    let created = rig
        .flow()
        .create_recovery_key(&secret(&NEW_KIT), true)
        .expect("kit");
    assert_eq!(
        created.entry.id,
        kid(11),
        "the key of restic's output line is adopted"
    );
    assert_eq!(
        rig.key_ids(),
        vec![id(1), id(11)],
        "duplicate removed, adopted key stays"
    );
    let remove = rig
        .calls()
        .into_iter()
        .find(|c| c.cmd == "key remove")
        .expect("remove");
    assert!(
        remove.argv.contains(&id(10)),
        "the duplicate was removed: {:?}",
        remove.argv
    );

    let rig = FakeRig::new(&[]);
    let result = rig
        .flow()
        .add_key(&secret(&STORED), FlowKind::CreateRecoveryKit, 1);
    assert_eq!(
        result.err(),
        Some(KeyFlowError::PasswordInUse),
        "password in use"
    );
    assert_eq!(rig.count("key add"), 0, "nothing added");
}

/// AC-M6-02-11: (a) a real `snapshots` with the new password through the new key exits 0 before
/// anything is removed; (b) when it fails, nothing is removed — also when it fails only for the
/// re-proof inside the removal.
#[test]
fn ac_m6_02_11_new_key_proven_before_remove() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    remove_old_kit(&flow, &grant).expect("removed");
    let calls = rig.calls();
    let proof = calls
        .iter()
        .position(|c| c.cmd == "snapshots" && c.argv.contains(&id(10)))
        .expect("(a) snapshots with the new key");
    let remove = calls
        .iter()
        .position(|c| c.cmd == "key remove")
        .expect("remove");
    assert!(proof < remove, "(a) proof before removal");
    assert!(
        calls[proof].argv.iter().any(|a| a == "--password-file"),
        "(a) new password through a file"
    );

    let rig = rig_with_old_kit();
    rig.inject("snapshots", json!({"hint": id(10), "exit": 12}));
    let flow = rig.flow();
    assert_eq!(
        add_new_kit(&flow).err(),
        Some(KeyFlowError::ProofFailed),
        "(b) proof fails"
    );
    assert_eq!(rig.count("key remove"), 0, "(b) no key remove");
    assert!(rig.key_ids().contains(&id(2)), "(b) old key unchanged");

    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    rig.inject("snapshots", json!({"hint": id(10), "exit": 12}));
    assert_eq!(
        remove_old_kit(&flow, &grant).err(),
        Some(KeyFlowError::ProofFailed),
        "(b) re-proof at removal fails"
    );
    assert_eq!(rig.count("key remove"), 0, "(b) no key remove");
}

/// AC-M6-02-11: a check that hits its time limit is no negative proof: "nicht prüfbar", the new
/// key stays and nothing is removed.
#[test]
fn ac_m6_02_11_check_timeout_is_not_a_negative_proof() {
    let rig = rig_with_old_kit();
    let limits = KeyFlowLimits {
        check: Duration::from_secs(2),
        kill_grace: Duration::from_millis(500),
        ..KeyFlowLimits::default()
    };
    let flow = KeyFlow::new(rig.deps(limits), &rig.destination).expect("flow");
    rig.inject("snapshots", json!({"hint": id(10), "hang": 30}));
    let result = add_new_kit(&flow);
    assert!(
        matches!(result, Err(KeyFlowError::Unverifiable { .. })),
        "{}",
        common::flow_result_kind(&result)
    );
    assert!(rig.key_ids().contains(&id(10)), "new key stays");
    assert_eq!(rig.count("key remove"), 0, "nothing removed");
}

/// AC-M6-02-12: (a) the new Alltags password must be stored and read back exactly, the recovery
/// key confirmed in this flow; (b) a store that ignores the write, returns nothing, is locked,
/// returns another value or fails after writing secures nothing — the previous password is put
/// back — and a missing confirmation secures nothing either.
#[test]
fn ac_m6_02_12_new_secret_secured_before_remove() {
    let new_daily_text = strong_password();
    let new_daily = secret(&new_daily_text);
    for mode in [
        "ignores_set",
        "returns_none",
        "locked_set",
        "locked_get",
        "adds_newline",
        "set_fails_after_write",
    ] {
        let rig = FakeRig::new(&[]);
        let store = OddStore::with_stored(mode);
        let flow = rig.flow_with_store(&store);
        let added = flow
            .add_key(&new_daily, FlowKind::CreateRecoveryKit, 0)
            .expect("added");
        let result = flow.secure_stored(&added, &new_daily);
        match mode {
            "locked_set" | "locked_get" | "set_fails_after_write" => assert!(
                matches!(result, Err(KeyFlowError::SecretStoreLocked(_))),
                "(b) {mode}: secret store locked"
            ),
            _ => assert!(
                matches!(result, Err(KeyFlowError::SecretNotSecured(_))),
                "(b) {mode}: not secured"
            ),
        }
        if mode == "set_fails_after_write" {
            assert_eq!(
                store.value.lock().expect("lock").as_deref(),
                Some(STORED.as_bytes()),
                "(b) previous password restored"
            );
        }
        assert_eq!(rig.count("key remove"), 0, "(b) {mode}: no key remove");
    }

    let rig = FakeRig::new(&[]);
    let flow = rig.flow();
    let added = flow
        .add_key(&new_daily, FlowKind::CreateRecoveryKit, 0)
        .expect("added");
    flow.secure_stored(&added, &new_daily)
        .expect("(a) stored and read back");
    let stored = rig
        .store
        .get_secret(&rig.destination.id, &SecretKind::Repo)
        .expect("get")
        .expect("value");
    assert_eq!(
        stored.as_bytes(),
        new_daily_text.as_bytes(),
        "(a) exact value stored"
    );
}

/// AC-M6-02-12: a recovery key removal needs the confirmation of this flow: `false` is refused,
/// and the proofs of another flow never make a grant.
#[test]
fn ac_m6_02_12_recovery_removal_needs_confirmation_of_this_flow() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let new = secret(&NEW_KIT);
    let added = flow
        .add_key(&new, FlowKind::CreateRecoveryKit, 0)
        .expect("added");
    assert_eq!(
        flow.confirm_recovery_kit(&added, false).err(),
        Some(KeyFlowError::NotConfirmed),
        "unconfirmed"
    );
    let proven = flow.prove(&added, &new).expect("proven");

    let other = rig.flow();
    let other_new = secret(&strong_password());
    let other_added = other
        .add_key(&other_new, FlowKind::CreateRecoveryKit, 0)
        .expect("added");
    let other_secured = other
        .confirm_recovery_kit(&other_added, true)
        .expect("confirmed");
    assert!(
        RemovalGrant::new(&added, &proven, &other_secured).is_none(),
        "confirmation of another flow makes no grant"
    );
    assert_eq!(rig.count("key remove"), 0, "no key remove");
}

/// AC-M6-02-13: (a) a fresh `key list` right before; (b) no `key remove` when the target is
/// missing or has another role (user, host or an implausible `created`); (c) never the current
/// key.
#[test]
fn ac_m6_02_13_key_list_checked_before_remove() {
    let other_user = KeyOwner::new("someone", "box").expect("valid owner");
    let other_host = KeyOwner::new("kestic", "elsewhere").expect("valid owner");
    let cases: [(&str, ExpectedRole<'_>, RemovalRefusal); 3] = [
        (
            "other user",
            ExpectedRole::RecoveryKey {
                owner: &other_user,
                created: "2026-11-01 10:00:00",
            },
            RemovalRefusal::RoleMismatch,
        ),
        (
            "other host",
            ExpectedRole::RecoveryKey {
                owner: &other_host,
                created: "2026-11-01 10:00:00",
            },
            RemovalRefusal::RoleMismatch,
        ),
        (
            "implausible created",
            ExpectedRole::RecoveryKey {
                owner: &OLD_OWNER,
                created: "2026-11-01 10:07:00",
            },
            RemovalRefusal::RoleMismatch,
        ),
    ];
    for (what, role, refusal) in cases {
        let rig = rig_with_old_kit();
        let flow = rig.flow();
        let grant = add_new_kit(&flow).expect("new kit");
        let new = secret(&NEW_KIT);
        let result = flow.remove_key(
            &grant,
            &id(2),
            &role,
            &[Staying {
                id: kid(10),
                access: StayingAccess::Secret(&new),
            }],
            &[],
        );
        assert_eq!(
            result.err(),
            Some(KeyFlowError::RemovalRefused(refusal)),
            "(b) {what}"
        );
        assert_eq!(rig.count("key remove"), 0, "(b) {what}: no key remove");
    }

    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    let new = secret(&NEW_KIT);
    let fresh_lists = || {
        rig.calls()
            .iter()
            .filter(|c| c.cmd == "key list" && c.argv.contains(&id(10)))
            .count()
    };
    let mut lists_before = fresh_lists();
    let mut assert_fresh_list = |what: &str| {
        let now = fresh_lists();
        assert!(now > lists_before, "(a) a fresh key list before {what}");
        lists_before = now;
    };
    let missing = flow.remove_key(
        &grant,
        &id(7),
        &old_kit_role(),
        &[Staying {
            id: kid(10),
            access: StayingAccess::Secret(&new),
        }],
        &[],
    );
    assert_eq!(
        missing.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::NotListed)),
        "(b) ID not in the list"
    );
    assert_fresh_list("the unknown ID");
    let current = flow.remove_key(
        &grant,
        &id(1),
        &old_kit_role(),
        &[Staying {
            id: kid(10),
            access: StayingAccess::Secret(&new),
        }],
        &[],
    );
    assert_eq!(
        current.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::CurrentKey)),
        "(c) the key of the stored password is not removed"
    );
    assert_fresh_list("the current key");
    let prefix = flow.remove_key(
        &grant,
        &id(2)[..12],
        &old_kit_role(),
        &[Staying {
            id: kid(10),
            access: StayingAccess::Secret(&new),
        }],
        &[],
    );
    assert_eq!(
        prefix.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::NotListed)),
        "(b) an ID prefix never reaches restic"
    );
    assert_eq!(
        fresh_lists(),
        lists_before,
        "(b) the ID prefix is refused before any key list"
    );
    assert_eq!(rig.count("key remove"), 0, "no key remove");
}

/// AC-M6-02-13 (c): the key the repository is opened with is refused before restic.
#[test]
fn ac_m6_02_13_current_key_is_refused() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    let new = secret(&NEW_KIT);
    // The main staying key is the new kit, so its own list marks it current.
    let result = flow.remove_key(
        &grant,
        &id(10),
        &old_kit_role(),
        &[Staying {
            id: kid(1),
            access: StayingAccess::Stored,
        }],
        &[],
    );
    assert_eq!(
        result.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::RoleMismatch)),
        "a key with another role is refused"
    );
    let result = flow.remove_key(
        &grant,
        &id(1),
        &old_kit_role(),
        &[Staying {
            id: kid(10),
            access: StayingAccess::Secret(&new),
        }],
        &[],
    );
    assert_eq!(
        result.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::CurrentKey)),
        "(c) the key Kestic opens the repository with"
    );
    assert_eq!(rig.count("key remove"), 0, "(c) no key remove");
}

/// AC-M6-02-14: (a) a key proven in the same removal stays; (b) without a staying key, with the
/// target among them, with a `present` key missing, or with a failing re-proof the removal is
/// refused without `key remove`; a staying key lost by the removal is reported loudly.
#[test]
fn ac_m6_02_14_a_proven_key_stays() {
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    remove_old_kit(&flow, &grant).expect("removed");
    assert_eq!(rig.key_ids(), vec![id(1), id(10)], "(a) proven keys stay");

    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    let new = secret(&NEW_KIT);
    let none = flow.remove_key(&grant, &id(2), &old_kit_role(), &[], &[&id(1)]);
    assert_eq!(
        none.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::NoStayingKey)),
        "(b) no staying key"
    );
    let target_stays = flow.remove_key(
        &grant,
        &id(2),
        &old_kit_role(),
        &[Staying {
            id: kid(2),
            access: StayingAccess::Secret(&new),
        }],
        &[],
    );
    assert_eq!(
        target_stays.err(),
        Some(KeyFlowError::RemovalRefused(RemovalRefusal::NoStayingKey)),
        "(b) target among the staying keys"
    );
    let present_missing = flow.remove_key(
        &grant,
        &id(2),
        &old_kit_role(),
        &[Staying {
            id: kid(10),
            access: StayingAccess::Secret(&new),
        }],
        &[&id(9)],
    );
    assert_eq!(
        present_missing.err(),
        Some(KeyFlowError::RemovalRefused(
            RemovalRefusal::StayingKeyMissing
        )),
        "(b) a key that must stay is missing"
    );
    assert_eq!(rig.count("key remove"), 0, "(b) no key remove");

    rig.inject("key remove", json!({"also_remove": id(10)}));
    let lost = remove_old_kit(&flow, &grant);
    assert_eq!(
        lost.err(),
        Some(KeyFlowError::StayingKeyLost),
        "staying key lost"
    );
}

/// AC-M6-02-10: the proofs of a flow on one destination never permit a removal on another.
#[test]
fn ac_m6_02_10_grant_of_another_destination_is_refused() {
    let rig = rig_with_old_kit();
    let other = rig_with_old_kit();
    let grant = add_new_kit(&rig.flow()).expect("new kit");
    let before = other.calls().len();
    let new = secret(&NEW_KIT);
    let result = other.flow().remove_key(
        &grant,
        &id(2),
        &old_kit_role(),
        &[Staying {
            id: kid(10),
            access: StayingAccess::Secret(&new),
        }],
        &[],
    );
    assert_eq!(
        result.err(),
        Some(KeyFlowError::RemovalRefused(
            RemovalRefusal::OtherDestination
        )),
        "grant of another destination"
    );
    assert_eq!(other.calls().len(), before, "no restic call");
}

/// Returns true if production Rust source builds a restic `key add`, `key remove`, or
/// `key passwd` command (ignoring comments and any `#[cfg(test)]` tail).
fn builds_key_mutation_command(src: &str) -> bool {
    let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
    let bytes = prod.as_bytes();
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
                literals.push((i, prod[start..end.min(bytes.len())].to_string()));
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
            literals.push((i, prod[start..end].to_string()));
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

/// AC-M6-02-9: during `key add` the new password is not in the command line of restic, which
/// reads it from a 0600 file below `$XDG_RUNTIME_DIR/kestic/pw/`; the file is gone afterwards,
/// also after a restic error.
#[test]
fn ac_m6_02_9_new_password_only_through_a_private_file() {
    let rig = FakeRig::new(&[]);
    let pidfile = rig.dir.path().join("add.pid");
    rig.inject(
        "key add",
        json!({"hang": 2, "pidfile": pidfile.to_string_lossy()}),
    );
    let new = strong_password();
    let new = new.as_str();
    let observed = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            for _ in 0..200 {
                if let Ok(pid) = fs::read_to_string(&pidfile) {
                    let pid = pid.trim();
                    if pid.parse::<u32>().is_ok() {
                        let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                        if !cmdline.is_empty() {
                            let args: Vec<String> = cmdline
                                .split(|b| *b == 0)
                                .map(|a| String::from_utf8_lossy(a).into_owned())
                                .collect();
                            let file = args
                                .iter()
                                .position(|a| a == "--new-password-file")
                                .and_then(|i| args.get(i + 1).cloned());
                            let mode = file
                                .as_ref()
                                .and_then(|f| fs::metadata(f).ok())
                                .map(|m| m.permissions().mode() & 0o777);
                            return (args, file, mode);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("key add never started");
        });
        rig.flow()
            .create_recovery_key(&secret(new), true)
            .expect("kit");
        watcher.join().expect("watcher")
    });
    let (args, file, mode) = observed;
    assert!(
        !args.iter().any(|a| a.contains(new)),
        "(a) not in the command line"
    );
    let file = file.expect("(b) --new-password-file given");
    assert!(
        file.starts_with(&rig.runtime.join("kestic/pw").to_string_lossy().into_owned()),
        "(b) below $XDG_RUNTIME_DIR/kestic/pw: {file}"
    );
    assert_eq!(mode, Some(0o600), "(b) mode 0600");
    assert!(
        !std::path::Path::new(&file).exists(),
        "(c) gone after the call"
    );

    let rig = FakeRig::new(&[]);
    rig.inject("key add", json!({"exit": 1}));
    let failed = rig
        .flow()
        .add_key(&secret(new), FlowKind::CreateRecoveryKit, 0);
    assert!(failed.is_err(), "restic error");
    assert!(
        rig.password_files().is_empty(),
        "(c) no file left after a restic error"
    );
}

/// AC-M6-02-9: every step gets exactly one password source; inherited password variables, key
/// hints and second repositories never reach restic, and the new password is in no argv or
/// environment. Runs in a child process that carries such an environment.
#[test]
fn ac_m6_02_9_child_environment() {
    const MARKER: &str = "KESTIC_TEST_HOSTILE_ENV";
    let hostile = [
        "RESTIC_PASSWORD",
        "RESTIC_PASSWORD_FILE",
        "RESTIC_PASSWORD_COMMAND",
        "RESTIC_KEY_HINT",
        "RESTIC_FROM_PASSWORD",
        "RESTIC_FROM_PASSWORD_FILE",
        "RESTIC_FROM_PASSWORD_COMMAND",
        "RESTIC_FROM_REPOSITORY",
        "RESTIC_FROM_KEY_HINT",
        "RESTIC_REPOSITORY",
        "RESTIC_REPOSITORY_FILE",
        "RESTIC_CACERT",
        "RESTIC_TLS_CLIENT_CERT",
    ];
    if std::env::var_os(MARKER).is_none() {
        let exe = std::env::current_exe().expect("exe");
        let exact = kestic_test_support::process::resolve_exact_test_name(
            &exe,
            "ac_m6_02_9_child_environment",
        );
        let mut child = std::process::Command::new(&exe);
        child
            .args([exact.as_str(), "--exact", "--nocapture"])
            .env(MARKER, "1");
        for name in hostile {
            child.env(name, "hostile");
        }
        let out = child.output().expect("child test");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "child test failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    let rig = rig_with_old_kit();
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    remove_old_kit(&flow, &grant).expect("removed");
    let calls = rig.calls();
    for cmd in ["key add", "key list", "snapshots", "key remove"] {
        assert!(calls.iter().any(|c| c.cmd == cmd), "{cmd} called");
    }
    for call in calls {
        for name in hostile {
            if name == "RESTIC_PASSWORD_COMMAND" {
                continue;
            }
            assert!(!call.env.contains_key(name), "{} got {name}", call.cmd);
        }
        let from_command = call.env.contains_key("RESTIC_PASSWORD_COMMAND");
        let from_file = call.argv.iter().any(|a| a == "--password-file");
        assert!(
            from_command != from_file,
            "{}: exactly one source",
            call.cmd
        );
        if let Some(command) = call.env.get("RESTIC_PASSWORD_COMMAND") {
            assert_ne!(command, "hostile", "{}: own password command", call.cmd);
        }
        for value in call
            .argv
            .iter()
            .map(String::as_str)
            .chain(call.env.values().filter_map(|v| v.as_str()))
        {
            assert!(
                !value.contains(NEW_KIT.as_str()),
                "{}: new password exposed",
                call.cmd
            );
        }
    }
}

/// AC-M6-02-9: a generic destination cannot bring its own `RESTIC_KEY_HINT`: (a) the name is
/// refused, and (b) from a configuration that skipped the check it reaches no step of a flow.
#[test]
fn ac_m6_02_9_destination_key_hint_never_reaches_restic() {
    assert_eq!(
        validate_variable_name("RESTIC_KEY_HINT"),
        Err(GenericInputError::ReservedVariable(
            "RESTIC_KEY_HINT".to_owned()
        )),
        "(a) name refused"
    );
    let mut rig = rig_with_old_kit();
    rig.destination.kind = DestinationKind::Generic {
        url: rig.dir.path().join("repo").to_string_lossy().into_owned(),
        env: vec![EnvVar {
            name: "RESTIC_KEY_HINT".to_owned(),
            secret: false,
            value: Some(id(2)),
        }],
    };
    let flow = rig.flow();
    let grant = add_new_kit(&flow).expect("new kit");
    remove_old_kit(&flow, &grant).expect("removed");
    let calls = rig.calls();
    assert!(calls.len() >= 4, "(b) the flow ran its steps");
    for call in calls {
        assert!(
            !call.env.contains_key("RESTIC_KEY_HINT"),
            "(b) {} got the destination's key hint",
            call.cmd
        );
    }
}

/// AC-M6-02-9: a generic destination saved with a `RESTIC_KEY_HINT` variable (a) still loads
/// with the variable as saved, and (b) is refused when it is entered or changed again.
#[test]
fn ac_m6_02_9_saved_key_hint_variable_still_loads() {
    let raw = r#"
config_version = 4

[[destinations]]
id = "genhint2"
name = "Generic"

[destinations.kind]
kind = "generic"
url = "b2:bucket:laptop"

[[destinations.kind.env]]
name = "RESTIC_KEY_HINT"
secret = false
value = "0123"

[destinations.secrets]
repo_password_ref = "kestic:dest:genhint2:repo"
"#;
    let config = kestic_core::config::parse_config_str(raw).expect("(a) the config loads");
    let dest = config
        .destinations
        .first()
        .expect("(a) the destination is there");
    let DestinationKind::Generic { env, .. } = &dest.kind else {
        panic!("(a) generic: {:?}", dest.kind);
    };
    assert_eq!(env.len(), 1, "(a) variable kept as saved");
    assert_eq!(
        dest.validate_input(),
        Err(kestic_core::model::ModelError::Generic(
            GenericInputError::ReservedVariable("RESTIC_KEY_HINT".to_owned())
        )),
        "(b) refused on input"
    );
}

/// AC-M6-02-9: a process restic started that keeps restic's output open (an ssh master
/// connection, say) does not hold the step: (a) the step ends well before that process does, and
/// (b) its result is restic's own.
#[test]
fn ac_m6_02_9_lingering_helper_does_not_hold_the_step() {
    let rig = FakeRig::new(&[]);
    rig.inject("key list", json!({"linger": 45}));
    let started = std::time::Instant::now();
    let keys = rig.flow().stored_keys();
    let took = started.elapsed();
    assert!(took < Duration::from_secs(30), "(a) step took {took:?}");
    let keys = keys.expect("(b) key list read");
    assert_eq!(keys.current().id, kid(1), "(b) restic's own list");
}

/// AC-M6-02-10: a kit that fails after `key add` can take its key back: (a) the added key is
/// known, (b) withdrawing removes only that key and keeps the stored key, (c) the stored key was
/// proven before the removal; (d) a flow that added nothing withdraws nothing; (e) with the store
/// locked between the steps nothing is removed and the key stays known to the caller.
#[test]
fn ac_m6_02_10_failed_kit_takes_its_key_back() {
    let rig = FakeRig::new(&[]);
    rig.inject("snapshots", json!({"exit": 1}));
    let flow = rig.flow();
    let failed = flow.create_recovery_key(&secret(&NEW_KIT), true);
    assert!(
        matches!(failed, Err(KeyFlowError::Unverifiable { .. })),
        "proof fails"
    );
    let added = flow.added_key().expect("(a) added key known");
    assert_eq!(added.id, kid(10), "(a) the flow's key");
    flow.withdraw_added_key(&secret(&NEW_KIT))
        .expect("(b) withdrawn");
    assert_eq!(rig.key_ids(), vec![id(1)], "(b) only the stored key stays");
    let calls = rig.calls();
    let remove = calls
        .iter()
        .position(|c| c.cmd == "key remove")
        .expect("(b) key remove");
    assert!(
        calls[..remove]
            .iter()
            .any(|c| c.cmd == "snapshots" && c.env.contains_key("RESTIC_PASSWORD_COMMAND")),
        "(c) stored key proven before the removal"
    );
    assert_eq!(flow.added_key(), None, "(b) nothing left to withdraw");

    let rig = FakeRig::new(&[]);
    rig.inject("key add", json!({"exit": 1, "times": 2}));
    let flow = rig.flow();
    assert!(
        flow.create_recovery_key(&secret(&NEW_KIT), true).is_err(),
        "key add fails"
    );
    flow.withdraw_added_key(&secret(&NEW_KIT))
        .expect("(d) nothing to withdraw");
    assert_eq!(rig.count("key remove"), 0, "(d) no key remove");

    let rig = FakeRig::new(&[]);
    rig.inject("snapshots", json!({"exit": 1}));
    let flow = rig.flow();
    assert!(
        flow.create_recovery_key(&secret(&NEW_KIT), true).is_err(),
        "proof fails"
    );
    fs::remove_file(rig.dir.path().join("secrets.hex")).expect("lock the store");
    assert!(
        flow.withdraw_added_key(&secret(&NEW_KIT)).is_err(),
        "(e) no withdrawal without the stored key"
    );
    assert_eq!(rig.count("key remove"), 0, "(e) no key remove");
    assert_eq!(
        flow.added_key().map(|e| e.id),
        Some(kid(10)),
        "(e) the key stays known for a later removal"
    );
}

/// AC-M6-02-10: when `key add` lands twice and the flow fails before the duplicate is removed,
/// (a) both keys stay known to the flow, the adopted one first, and (b) the withdrawal removes
/// both, so only the stored key stays.
#[test]
fn ac_m6_02_10_failed_kit_takes_its_duplicates_back() {
    let rig = FakeRig::new(&[]);
    rig.inject("key add", json!({"copies": 2}));
    rig.inject("snapshots", json!({"exit": 1}));
    let flow = rig.flow();
    assert!(
        flow.create_recovery_key(&secret(&NEW_KIT), true).is_err(),
        "proof fails"
    );
    let known: Vec<String> = flow
        .added_keys()
        .into_iter()
        .map(|e| e.id.to_string())
        .collect();
    assert_eq!(known, vec![id(11), id(10)], "(a) adopted key and duplicate");
    flow.withdraw_added_key(&secret(&NEW_KIT))
        .expect("(b) withdrawn");
    assert_eq!(rig.key_ids(), vec![id(1)], "(b) only the stored key stays");
    assert!(flow.added_keys().is_empty(), "(b) nothing left to withdraw");
}

/// AC-M6-02-10: restic reports a saved key, but no key opens with the new password: (a) the flow
/// stops as unverifiable instead of trying again, (b) after exactly one `key add`, and (c) the
/// record stays.
#[test]
fn ac_m6_02_10_saved_key_that_does_not_open_stops_the_flow() {
    let rig = FakeRig::new(&[]);
    rig.inject("key add", json!({"mangle": true}));
    let failed = rig.flow().create_recovery_key(&secret(&NEW_KIT), true);
    assert!(
        matches!(failed, Err(KeyFlowError::Unverifiable { .. })),
        "(a) unverifiable: {}",
        common::flow_result_kind(&failed)
    );
    assert_eq!(rig.count("key add"), 1, "(b) one key add");
    assert!(rig.record_exists(), "(c) record kept");
    assert_eq!(
        rig.record_new_id(),
        Some(id(10)),
        "(d) the record names the key restic reported"
    );
}

/// AC-M6-02-10: the flow record cannot be written after `key add`: (a) the flow fails, (b) it
/// still knows the key it added, and (c) withdraws it, so only the stored key stays.
#[test]
fn ac_m6_02_10_unwritable_record_still_takes_the_key_back() {
    use std::os::unix::fs::PermissionsExt;
    let rig = FakeRig::new(&[]);
    let flows = rig.flows_dir();
    rig.inject(
        "key add",
        json!({"lock": flows.to_string_lossy().into_owned()}),
    );
    let flow = rig.flow();
    let failed = flow.create_recovery_key(&secret(&NEW_KIT), true);
    fs::set_permissions(&flows, fs::Permissions::from_mode(0o700)).expect("unlock");
    assert!(
        matches!(failed, Err(KeyFlowError::RuntimeDir(_))),
        "(a) record not written: {}",
        common::flow_result_kind(&failed)
    );
    assert_eq!(
        flow.added_key().map(|e| e.id),
        Some(kid(10)),
        "(b) added key known"
    );
    flow.withdraw_added_key(&secret(&NEW_KIT))
        .expect("(c) withdrawn");
    assert_eq!(rig.key_ids(), vec![id(1)], "(c) only the stored key stays");
}

/// AC-M6-02-9: restic tries at most 20 keys without a hint, so a flow names the key it means:
/// (a) once a listing showed the stored key, every later step with the stored password passes it
/// with `--key-hint`, and (b) the check after `key add` names the key restic reported as saved.
#[test]
fn ac_m6_02_9_steps_name_their_key() {
    let rig = FakeRig::new(&[]);
    rig.flow()
        .create_recovery_key(&secret(&NEW_KIT), true)
        .expect("kit");
    let hint = |c: &common::key_flow_fake::Call| {
        c.argv
            .iter()
            .position(|a| a == "--key-hint")
            .and_then(|i| c.argv.get(i + 1))
            .cloned()
    };
    let calls = rig.calls();
    let stored: Vec<_> = calls
        .iter()
        .filter(|c| c.env.contains_key("RESTIC_PASSWORD_COMMAND"))
        .collect();
    assert!(stored.len() > 2, "(a) several stored-password steps");
    for call in &stored[1..] {
        assert_eq!(
            hint(call),
            Some(id(1)),
            "(a) {} names the stored key",
            call.cmd
        );
    }
    let add = calls
        .iter()
        .position(|c| c.cmd == "key add")
        .expect("key add");
    let check = calls[add + 1..]
        .iter()
        .find(|c| c.cmd == "key list" && c.argv.iter().any(|a| a == "--password-file"))
        .expect("(b) check with the new password");
    assert_eq!(hint(check), Some(id(10)), "(b) names the saved key");
}

/// Every file below `dir`, recursively.
fn files_below(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_below(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// Scans what a flow leaves for `planted`: (1) the error texts given, (2) every file below the
/// rig (the call log of the fake with the argv and the `RESTIC_*` environment of every restic
/// call, the flow record and any password file), except the fake's key store.
fn assert_planted_nowhere(label: &str, rig: &FakeRig, planted: &str, errors: &[String]) {
    for (i, text) in errors.iter().enumerate() {
        assert_no_secret(text, planted, &format!("{label}: error text {i}"));
    }
    for path in files_below(rig.dir.path()) {
        if path == rig.state {
            continue;
        }
        let text = String::from_utf8_lossy(&fs::read(&path).expect("read file")).into_owned();
        assert_no_secret(&text, planted, &format!("{label}: {}", path.display()));
    }
}

/// The Display and Debug text of a flow error.
fn texts(err: &KeyFlowError) -> Vec<String> {
    vec![err.to_string(), format!("{err:?}")]
}

/// AC-M6-02-9 (NFR-02): a planted passphrase appears in no error text (Display and Debug), no
/// argv and no environment of a restic call, no flow record and no other file the flow leaves,
/// when each step of the flow fails in turn: (a) none fails, (b) `key add`, (c) the proof,
/// (d) the `key list` after `key add`, (e) `key remove` of a duplicate, (f) the record write.
/// (g) The fake's key store holds the passphrase, so restic did receive it.
#[test]
fn ac_m6_02_9_planted_passphrase_leaks_nowhere() {
    let rig = FakeRig::new(&[]);
    let planted = strong_password();
    rig.flow()
        .create_recovery_key(&secret(&planted), true)
        .expect("(a) kit");
    assert_planted_nowhere("(a)", &rig, &planted, &[]);
    let lists_before_add = rig
        .calls()
        .iter()
        .take_while(|c| c.cmd != "key add")
        .filter(|c| c.cmd == "key list")
        .count();
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(&rig.state).expect("key store")).expect("json");
    assert!(
        state["keys"]
            .as_array()
            .expect("keys")
            .iter()
            .any(|k| k["password"].as_str() == Some(planted.as_str())),
        "(g) the key store of the fake holds the passphrase"
    );

    let rig = FakeRig::new(&[]);
    let planted = strong_password();
    rig.inject("key add", json!({"exit": 1, "times": 2}));
    let failed = rig
        .flow()
        .create_recovery_key(&secret(&planted), true)
        .expect_err("(b) key add fails");
    assert_eq!(failed, KeyFlowError::NotAdded, "(b) key add failed");
    assert_planted_nowhere("(b)", &rig, &planted, &texts(&failed));

    let rig = FakeRig::new(&[]);
    let planted = strong_password();
    rig.inject("snapshots", json!({"exit": 1}));
    let flow = rig.flow();
    let failed = flow
        .create_recovery_key(&secret(&planted), true)
        .expect_err("(c) proof fails");
    assert!(
        matches!(
            failed,
            KeyFlowError::Unverifiable {
                step: KeyStep::ProveKey,
                ..
            }
        ),
        "(c) the proof failed: {}",
        common::flow_error_kind(&failed)
    );
    flow.withdraw_added_key(&secret(&planted))
        .expect("(c) withdrawn");
    assert_planted_nowhere("(c)", &rig, &planted, &texts(&failed));

    let rig = FakeRig::new(&[]);
    let planted = strong_password();
    rig.inject(
        "key list",
        json!({"exit": 1, "times": 9, "skip": lists_before_add}),
    );
    let failed = rig
        .flow()
        .create_recovery_key(&secret(&planted), true)
        .expect_err("(d) key list after key add fails");
    assert!(
        matches!(
            failed,
            KeyFlowError::Unverifiable {
                step: KeyStep::AddKey,
                ..
            }
        ),
        "(d) the list after key add failed: {}",
        common::flow_error_kind(&failed)
    );
    assert_planted_nowhere("(d)", &rig, &planted, &texts(&failed));

    let rig = FakeRig::new(&[]);
    let planted = strong_password();
    rig.inject("key add", json!({"copies": 2}));
    rig.inject("key remove", json!({"exit": 1}));
    let flow = rig.flow();
    let failed = flow
        .create_recovery_key(&secret(&planted), true)
        .expect_err("(e) key remove fails");
    assert_eq!(failed, KeyFlowError::NotRemoved, "(e) key remove failed");
    let withdrawn = flow.withdraw_added_key(&secret(&planted));
    let mut errors = texts(&failed);
    if let Err(e) = &withdrawn {
        errors.extend(texts(e));
    }
    assert_planted_nowhere("(e)", &rig, &planted, &errors);

    let rig = FakeRig::new(&[]);
    let planted = strong_password();
    let flows = rig.flows_dir();
    rig.inject(
        "key add",
        json!({"lock": flows.to_string_lossy().into_owned()}),
    );
    let flow = rig.flow();
    let failed = flow.create_recovery_key(&secret(&planted), true);
    fs::set_permissions(&flows, fs::Permissions::from_mode(0o700)).expect("unlock");
    let failed = failed.expect_err("(f) record write fails");
    assert!(
        matches!(failed, KeyFlowError::RuntimeDir(_)),
        "(f) the record write failed: {}",
        common::flow_error_kind(&failed)
    );
    flow.withdraw_added_key(&secret(&planted))
        .expect("(f) withdrawn");
    assert_planted_nowhere("(f)", &rig, &planted, &texts(&failed));
}

/// AC-M6-02-9: the time limits are 300 s for changes and 120 s for checks; a step at its limit
/// that ignores SIGTERM is killed with its child after the grace period and reaped before the
/// reconciliation runs, and its password file is gone.
#[test]
fn ac_m6_02_9_time_limit_kills_group_and_reaps() {
    assert_eq!(KEY_CHANGE_LIMIT, Duration::from_secs(300), "change limit");
    assert_eq!(KEY_CHECK_LIMIT, Duration::from_secs(120), "check limit");

    let rig = FakeRig::new(&[]);
    let pidfile = rig.dir.path().join("add.pid");
    let childfile = rig.dir.path().join("child.pid");
    rig.inject(
        "key add",
        json!({"hang": 60, "ignore_term": true,
            "pidfile": pidfile.to_string_lossy(), "childfile": childfile.to_string_lossy()}),
    );
    let limits = KeyFlowLimits {
        change: Duration::from_secs(2),
        kill_grace: Duration::from_secs(1),
        ..KeyFlowLimits::default()
    };
    let flow = KeyFlow::new(rig.deps(limits), &rig.destination).expect("flow");
    let result = flow.add_key(&secret(&NEW_KIT), FlowKind::CreateRecoveryKit, 0);
    assert_eq!(
        result.err(),
        Some(KeyFlowError::NotAdded),
        "nothing stored, verified"
    );
    let restic_pid = fs::read_to_string(&pidfile).expect("pid");
    assert!(
        !std::path::Path::new(&format!("/proc/{}", restic_pid.trim())).exists(),
        "restic {} killed and reaped",
        restic_pid.trim()
    );
    // The child of restic is not ours to reap: once killed it may stay a zombie of init.
    let child_pid: u32 = fs::read_to_string(&childfile)
        .expect("child pid")
        .trim()
        .parse()
        .expect("child pid number");
    wait_until_within(
        Duration::from_secs(5),
        "the child of restic is killed",
        || !is_process_alive(child_pid),
    );
    let calls = rig.calls();
    let add = calls.iter().position(|c| c.cmd == "key add").expect("add");
    assert!(
        calls[add + 1..].iter().any(|c| c.cmd == "key list"),
        "reconciliation after the kill"
    );
    assert!(rig.password_files().is_empty(), "password file gone");
}
