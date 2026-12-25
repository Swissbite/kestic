// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S10: creating the recovery kit for an existing destination that has only its Alltags key,
//! with one failure injected per step into a fake restic that logs every call.

use crate::common;

use common::key_flow_fake::{Call, FakeRig, id, secret};
use kestic_core::keys::flow::{KeyFlowError, RecoveryKeyCreated, RemovalRefusal};
use kestic_core::keys::list::KeyId;
use kestic_core::keys::recovery_kit::{
    KitBlock, KitHint, KitHintInput, KitHintSnoozes, combined_kit_hint, kit_hint,
    kit_hint_snooze_path, kit_hint_snoozed, load_kit_hint_snoozes, prune_kit_hint_snoozes,
    save_kit_hint_snoozes,
};
use kestic_core::model::{Destination, DestinationKind, RecoveryKitState};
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

fn hint(key: Option<&str>, reachable: bool, locked: bool, rejected: bool) -> KitHint {
    kit_hint(&KitHintInput {
        recovery_kit_key_id: key,
        read_only: false,
        reachable,
        secret_store_locked: locked,
        password_rejected: rejected,
    })
}

/// AC-M6-10-1 (a): a destination without a recorded recovery key ID needs the hint, and «Create
/// Kit…» can start when nothing blocks it; a recorded key ID needs no hint, an empty one counts
/// as none.
#[test]
fn ac_m6_10_1_missing_kit_is_offered() {
    assert_eq!(
        hint(None, true, false, false),
        KitHint::Missing,
        "(a) no key ID"
    );
    assert_eq!(
        hint(Some(" "), true, false, false),
        KitHint::Missing,
        "(a) an empty key ID is no kit"
    );
    assert_eq!(
        hint(Some("4f2a9c"), false, true, true),
        KitHint::HasKit,
        "(a) a recorded kit needs no hint, whatever else holds"
    );
}

/// M6-S10: the overview and tray hint and the kit page decide «has a kit» the same way; an
/// invalid or blank key ID is rejected by `KeyId::parse` and treated as no kit by `kit_hint`.
#[test]
fn m6_s10_one_definition_of_has_a_kit() {
    let mut dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/repo".into(),
        },
    )
    .expect("destination");
    assert!(KeyId::parse("").is_err(), "empty key ID is rejected");
    assert!(KeyId::parse("  ").is_err(), "blank key ID is rejected");
    let valid_key = KeyId::parse("4".repeat(64)).expect("key id");
    for (key, has_kit) in [(None, false), (Some(valid_key), true)] {
        dest.recovery_kit = key.map(|k| RecoveryKitState::active(k, None, None));
        assert_eq!(
            dest.has_recovery_kit(),
            has_kit,
            "kit page and «Security» row for has_kit={has_kit}"
        );
        assert_eq!(
            hint(dest.recovery_kit_key(), true, false, false) == KitHint::HasKit,
            has_kit,
            "overview and tray for has_kit={has_kit}"
        );
    }
    assert_eq!(hint(Some(""), true, false, false), KitHint::Missing);
    assert_eq!(hint(Some("  "), true, false, false), KitHint::Missing);
}

/// AC-M6-10-3: the single tray entry over several destinations is enabled when any destination
/// can get its kit now, otherwise names the first blocked destination's reason, and is disabled
/// without a reason when no kit is missing.
#[test]
fn ac_m6_10_3_tray_entry_over_several_destinations() {
    let blocked = KitHint::Blocked(KitBlock::Unreachable);
    let rejected = KitHint::Blocked(KitBlock::PasswordRejected);
    assert_eq!(
        combined_kit_hint([KitHint::HasKit, blocked, KitHint::Missing]),
        KitHint::Missing,
        "(a) one destination can get its kit: enabled"
    );
    assert_eq!(
        combined_kit_hint([KitHint::HasKit, rejected, blocked]),
        rejected,
        "(b) all blocked: the first blocked destination's reason"
    );
    assert_eq!(
        combined_kit_hint([KitHint::HasKit, KitHint::HasKit]),
        KitHint::HasKit,
        "(a) no kit missing: no entry to enable"
    );
    assert_eq!(combined_kit_hint([]), KitHint::HasKit, "(a) no destination");
}

/// M6-S10, UI spec §7 overview: «Later» and × hide the hint of one destination for 7 days,
/// kept across starts in the state directory; after that, or for another destination, it shows
/// again. A missing, broken or future entry hides nothing.
#[test]
fn m6_s10_kit_hint_later_hides_for_seven_days() {
    let dir = tempfile::tempdir().expect("tempdir");
    let now = time::macros::datetime!(2026-12-01 13:00:00 UTC);
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now),
        "nothing hidden without the file"
    );

    let mut kept = KitHintSnoozes::new();
    kept.insert("nas".to_owned(), now);
    save_kit_hint_snoozes(dir.path(), &kept).expect("save");
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        kit_hint_snoozed(&snoozes, "nas", now + time::Duration::days(6)),
        "hidden within 7 days after a new start"
    );
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now + time::Duration::days(7)),
        "shown again after 7 days"
    );
    assert!(
        !kit_hint_snoozed(&snoozes, "usb", now),
        "another destination stays shown"
    );
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now - time::Duration::hours(1)),
        "an entry in the future (clock set back) hides nothing"
    );

    kept.insert("usb".to_owned(), now);
    save_kit_hint_snoozes(dir.path(), &kept).expect("save a second one");
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        kit_hint_snoozed(&snoozes, "nas", now),
        "the first entry is kept"
    );
    assert!(kit_hint_snoozed(&snoozes, "usb", now), "the second entry");

    std::fs::write(kit_hint_snooze_path(dir.path()), "{not json").expect("break the file");
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now),
        "a broken file hides nothing"
    );
}

/// M6-S10: «Later» is dropped for a destination whose kit is recorded and for a removed one, so
/// a kit lost later (RemoveKey) shows the hint again; «Later» of a destination still without a
/// kit stays.
#[test]
fn m6_s10_later_is_dropped_once_the_kit_is_recorded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let now = time::macros::datetime!(2026-12-01 13:00:00 UTC);
    let mut snoozes: KitHintSnoozes = ["nas", "usb", "gone"]
        .into_iter()
        .map(|id| (id.to_owned(), now))
        .collect();

    // The kit of «nas» is recorded and «gone» was removed; only «usb» still lacks a kit.
    assert!(
        prune_kit_hint_snoozes(&mut snoozes, &["usb"]),
        "dropping entries asks for the file to be written"
    );
    assert!(
        kit_hint_snoozed(&snoozes, "usb", now),
        "a destination still without a kit stays put off"
    );
    assert!(
        !snoozes.contains_key("nas"),
        "dropped once its kit is recorded"
    );
    assert!(
        !snoozes.contains_key("gone"),
        "dropped once the destination is removed"
    );
    save_kit_hint_snoozes(dir.path(), &snoozes).expect("save");
    let stored = load_kit_hint_snoozes(dir.path());
    assert!(
        !stored.contains_key("nas"),
        "the file no longer puts off a destination with a kit"
    );
    assert!(
        stored.contains_key("usb"),
        "the file keeps a destination still without a kit"
    );
    assert!(
        !prune_kit_hint_snoozes(&mut snoozes, &["usb"]),
        "nothing dropped, nothing to write"
    );

    // RemoveKey later takes the kit away again: the hint shows at once, within the seven days.
    prune_kit_hint_snoozes(&mut snoozes, &["usb", "nas"]);
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now + time::Duration::days(1)),
        "a kit lost later shows the hint again"
    );
}
