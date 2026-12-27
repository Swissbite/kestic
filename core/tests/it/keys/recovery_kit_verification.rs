// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Non-restic tests for adding a recovery kit to an existing destination (M6-S10) and verifying /
//! reminding about the recovery kit (M9-#478).

use crate::common;

use common::key_flow_fake::{Call, FakeRig, id, secret};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::keys::files::{KeyFilesError, KeyRuntimeDir};
use kestic_core::keys::flow::{KeyFlowError, RecoveryKeyCreated, RemovalRefusal};
use kestic_core::keys::list::{KeyId, KeyList};
use kestic_core::keys::recovery_kit::{
    KitBlock, KitHint, KitHintInput, KitHintSnoozes, KitTestReminderInput, KitTestReminderSnooze,
    KitTestReminderSnoozes, PasswordProblem, TestKitInputError, TestKitOutcome,
    TestRecoveryKitDeps, combined_kit_hint, is_kit_test_reminder_due, kit_hint,
    kit_hint_snooze_path, kit_hint_snoozed, kit_test_reminder_anchor_date,
    kit_test_reminder_snooze_path, kit_test_reminder_snoozed, load_kit_hint_snoozes,
    load_kit_test_reminder_snoozes, prune_kit_hint_snoozes, prune_kit_test_reminder_snoozes,
    run_test_recovery_kit, save_kit_hint_snoozes, save_kit_test_reminder_snoozes,
    validate_test_kit_passphrase,
};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{Destination, DestinationKind, RecoveryKitState};
use kestic_core::provider::ResolvedRestic;
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::tools::{short_tempdir, write_executable};
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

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

// ---------------------------------------------------------------------------
// M9-#478: Recovery kit verification (fake restic) and reminder calculation
// ---------------------------------------------------------------------------

fn make_runtime(root: &Path) -> PathBuf {
    let runtime = root.join("run");
    fs::create_dir_all(&runtime).expect("runtime");
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    runtime
}

fn deps<'a>(
    resolved: &'a ResolvedRestic,
    helper: &'a Path,
    runtime_dir: &'a KeyRuntimeDir,
) -> TestRecoveryKitDeps<'a> {
    TestRecoveryKitDeps {
        resolved,
        kestic_binary: helper,
        runtime_dir,
        ssh_config: None,
        limit: Duration::from_secs(30),
        kill_grace: Duration::from_secs(5),
    }
}

/// AC-M9-478-1 (c): `validate_test_kit_passphrase` rejects empty, >1024 B, invalid UTF-8,
/// edge whitespace, leading BOM, and control chars (incl. NUL), while accepting 1024 B.
#[test]
fn ac_m9_478_1_c_validate_passphrase_rules() {
    assert_eq!(
        validate_test_kit_passphrase(&SecretText::from_string(String::new())),
        Err(TestKitInputError::InvalidPassphrase(PasswordProblem::Empty))
    );
    assert_eq!(
        validate_test_kit_passphrase(&SecretText::from_string("   ".to_owned())),
        Err(TestKitInputError::InvalidPassphrase(
            PasswordProblem::BlankAtEdge
        ))
    );
    for edge in [" leading", "trailing ", "\u{feff}bom"] {
        assert_eq!(
            validate_test_kit_passphrase(&SecretText::from_string(edge.to_owned())),
            Err(TestKitInputError::InvalidPassphrase(
                PasswordProblem::BlankAtEdge
            )),
            "edge case {edge:?}"
        );
    }
    for ctrl in ["ab\0cd", "ab\ncd", "ab\tcd", "ab\rcd", "ab\x7fcd"] {
        assert_eq!(
            validate_test_kit_passphrase(&SecretText::from_string(ctrl.to_owned())),
            Err(TestKitInputError::InvalidPassphrase(
                PasswordProblem::ControlCharacter
            )),
            "control char {ctrl:?}"
        );
    }
    assert_eq!(
        validate_test_kit_passphrase(&SecretText::from_string("a".repeat(1025))),
        Err(TestKitInputError::InvalidPassphrase(
            PasswordProblem::TooLong
        ))
    );
    assert_eq!(
        validate_test_kit_passphrase(&SecretText::from_string("a".repeat(1024))),
        Ok(())
    );
    assert_eq!(
        validate_test_kit_passphrase(&SecretText::from_string(strong_password())),
        Ok(())
    );
}

struct FakeKitCtx<'a> {
    dir: &'a Path,
    log_path: &'a Path,
    mode_path: &'a Path,
    scenario_path: &'a Path,
    kit_id: &'a str,
    other_id: &'a str,
    secret: &'a str,
    escaped_secret: &'a str,
}

#[test]
fn ac_m9_478_1_fake_restic_order_file_mode_redaction_and_failures() {
    let dir = short_tempdir("kestic-testkit-fake");
    let runtime = make_runtime(dir.path());
    let runtime_dir = KeyRuntimeDir::open(Some(runtime.as_os_str())).expect("open runtime");
    let log_path = dir.path().join("invocations.log");
    let mode_path = dir.path().join("pw_mode.txt");
    let scenario_path = dir.path().join("scenario.txt");
    let kit_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let other_id = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let secret = strong_password();
    let escaped_secret = go_json_escaped(&secret);
    let ctx = FakeKitCtx {
        dir: dir.path(),
        log_path: &log_path,
        mode_path: &mode_path,
        scenario_path: &scenario_path,
        kit_id,
        other_id,
        secret: &secret,
        escaped_secret: &escaped_secret,
    };
    let fake = write_fake_restic_script(&ctx);
    let resolved = ResolvedRestic {
        binary: fake,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Fake",
        kestic_core::model::DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let d = deps(&resolved, Path::new("/bin/false"), &runtime_dir);
    let pw = SecretText::from_string(secret.clone());

    assert_fake_restic_flow(&d, &dest, &ctx, &pw);
    assert_fake_restic_edge_cases(&resolved, &runtime_dir, &dest, &ctx, &pw);
    assert_runtime_dir_fail_closed(dir.path(), &runtime);
    let parsed = KeyList::parse(&format!(
        r#"[{{"current":true,"id":"{kit_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}]"#
    ))
    .expect("valid key list");
    assert_eq!(parsed.current().id.as_str(), kit_id);
}

fn go_json_escaped(secret: &str) -> String {
    let j = serde_json::to_string(secret).expect("json");
    j[1..j.len() - 1]
        .replace('<', r"\u003c")
        .replace('>', r"\u003e")
        .replace('&', r"\u0026")
}

fn write_fake_restic_script(ctx: &FakeKitCtx<'_>) -> std::path::PathBuf {
    let secret_file = ctx.dir.join("secret.txt");
    let escaped_file = ctx.dir.join("escaped.txt");
    fs::write(&secret_file, ctx.secret).expect("write secret");
    fs::write(&escaped_file, ctx.escaped_secret).expect("write escaped");
    let fake = ctx.dir.join("fake-restic");
    write_executable(
        &fake,
        &format!(
            r#"#!/usr/bin/env bash
set -euo pipefail
LOG="{log}"
MODE_FILE="{mode_file}"
SCEN="$(cat "{scen}")"
echo "ARGS:$*" >> "$LOG"
echo "CMDLINE:$(tr '\0' ' ' < "/proc/$$/cmdline")" >> "$LOG"
PW_FILE=""
prev=""
for a in "$@"; do
  if [[ "$prev" == "--password-file" ]]; then PW_FILE="$a"; fi
  prev="$a"
done
if [[ -n "$PW_FILE" ]]; then
  stat -c '%a' "$PW_FILE" > "$MODE_FILE"
fi
if [[ "$*" == *"key list"* ]]; then
  case "$SCEN" in
    ok|snap_null|snap_bad_json|snap_timeout|snap_exit12|snap_err|backend_err_redact)
      echo '[{{"current":true,"id":"{kit_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}]'
      exit 0 ;;
    empty_key_list)
      echo '[]'
      exit 0 ;;
    other)
      echo '[{{"current":true,"id":"{other_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}]'
      exit 0 ;;
    malformed_no_current)
      echo '[{{"current":false,"id":"{kit_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}]'
      exit 0 ;;
    malformed_two_current)
      echo '[{{"current":true,"id":"{kit_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}},{{"current":true,"id":"{other_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}]'
      exit 0 ;;
    malformed_unknown_field)
      echo '[{{"current":true,"id":"{kit_id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00","extra":1}}]'
      exit 0 ;;
    key_err_redact)
      printf 'error echoing %s and %s\n' "$(cat "{secret_file}")" "$(cat "{escaped_file}")" >&2
      exit 1 ;;
  esac
fi
if [[ "$*" == *"snapshots"* ]]; then
  case "$SCEN" in
    ok) echo '[]'; exit 0 ;;
    snap_null) echo 'null'; exit 0 ;;
    snap_bad_json) echo '{{not-json'; exit 0 ;;
    snap_timeout) sleep 2; echo '[]'; exit 0 ;;
    snap_exit12) echo 'wrong password' >&2; exit 12 ;;
    snap_err)
      printf 'boom %s %s\n' "$(cat "{secret_file}")" "$(cat "{escaped_file}")" >&2
      exit 1 ;;
    backend_err_redact)
      printf 'backend leaked %s\n' "${{RESTIC_REST_PASSWORD:-missing}}" >&2
      exit 1 ;;
  esac
fi
exit 99
"#,
            log = ctx.log_path.display(),
            mode_file = ctx.mode_path.display(),
            scen = ctx.scenario_path.display(),
            kit_id = ctx.kit_id,
            other_id = ctx.other_id,
            secret_file = secret_file.display(),
            escaped_file = escaped_file.display(),
        ),
    );
    fake
}

fn assert_fake_restic_flow(
    d: &TestRecoveryKitDeps<'_>,
    dest: &Destination,
    ctx: &FakeKitCtx<'_>,
    pw: &SecretText,
) {
    // 1. Happy path: key list -> snapshots, mode 0600, no secret in cmdline.
    fs::write(ctx.scenario_path, "ok").expect("scen");
    let res = run_test_recovery_kit(d, dest, &BackendCredentials::none(), ctx.kit_id, pw);
    assert_eq!(
        res,
        TestKitOutcome::Matched {
            matched_key_id: ctx.kit_id.parse().expect("id")
        }
    );
    assert_eq!(
        fs::read_to_string(ctx.mode_path).expect("mode").trim(),
        "600"
    );
    let log = fs::read_to_string(ctx.log_path).expect("log");
    assert_no_secret(&log, ctx.secret, "fake restic log");
    let args_lines: Vec<&str> = log.lines().filter(|l| l.starts_with("ARGS:")).collect();
    assert_eq!(args_lines.len(), 2);
    assert!(args_lines[0].contains("key list --json --no-lock --key-hint"));
    assert!(args_lines[1].contains("snapshots --json --no-lock --latest 1 --key-hint"));

    // 2. Other key: stops after key list (NO snapshots call).
    fs::write(ctx.log_path, "").expect("clear log");
    fs::write(ctx.scenario_path, "other").expect("scen");
    let res = run_test_recovery_kit(d, dest, &BackendCredentials::none(), ctx.kit_id, pw);
    assert!(matches!(res, TestKitOutcome::OtherKey { .. }));
    let other_log = fs::read_to_string(ctx.log_path).expect("log");
    assert_eq!(
        other_log.lines().filter(|l| l.starts_with("ARGS:")).count(),
        1
    );
    assert!(!other_log.contains("snapshots"));

    // 3. Snapshots exit 12 -> WrongPassword.
    fs::write(ctx.scenario_path, "snap_exit12").expect("scen");
    assert_eq!(
        run_test_recovery_kit(d, dest, &BackendCredentials::none(), ctx.kit_id, pw),
        TestKitOutcome::WrongPassword
    );

    // 4. Malformed key list JSON -> Error.
    for scen in [
        "malformed_no_current",
        "malformed_two_current",
        "malformed_unknown_field",
    ] {
        fs::write(ctx.scenario_path, scen).expect("scen");
        let res = run_test_recovery_kit(d, dest, &BackendCredentials::none(), ctx.kit_id, pw);
        assert!(
            matches!(res, TestKitOutcome::Error { .. }),
            "{scen} must map to Error, got {res:?}"
        );
    }

    // 5. Redaction of verbatim + Go-JSON-escaped secrets on both key list and snapshots error.
    for scen in ["key_err_redact", "snap_err"] {
        fs::write(ctx.scenario_path, scen).expect("scen");
        match run_test_recovery_kit(d, dest, &BackendCredentials::none(), ctx.kit_id, pw) {
            TestKitOutcome::Error { error_kind, detail } => {
                assert_eq!(error_kind, ErrorKind::Unknown);
                assert_no_secret(&detail, ctx.secret, "error detail verbatim");
                assert!(
                    !detail.contains(ctx.escaped_secret),
                    "error detail must redact Go-JSON-escaped secret"
                );
            }
            other => panic!("{scen}: expected Error, got {other:?}"),
        }
    }
}

fn assert_fake_restic_edge_cases(
    resolved: &ResolvedRestic,
    runtime_dir: &KeyRuntimeDir,
    dest: &Destination,
    ctx: &FakeKitCtx<'_>,
    pw: &SecretText,
) {
    let d = deps(resolved, Path::new("/bin/false"), runtime_dir);

    // snapshots returning null counts as Matched (empty repository).
    fs::write(ctx.scenario_path, "snap_null").expect("scen");
    assert_eq!(
        run_test_recovery_kit(&d, dest, &BackendCredentials::none(), ctx.kit_id, pw),
        TestKitOutcome::Matched {
            matched_key_id: ctx.kit_id.parse().expect("id")
        }
    );

    // key list returning [] and snapshots returning invalid JSON map to Error.
    for scen in ["empty_key_list", "snap_bad_json"] {
        fs::write(ctx.scenario_path, scen).expect("scen");
        let res = run_test_recovery_kit(&d, dest, &BackendCredentials::none(), ctx.kit_id, pw);
        assert!(
            matches!(res, TestKitOutcome::Error { .. }),
            "{scen} must map to Error, got {res:?}"
        );
    }

    // Backend credential redaction in snapshots error detail.
    let backend_secret = strong_password();
    let backend = BackendCredentials::rest(Some(
        kestic_core::secrets::SecretValue::from_str_secret(backend_secret.clone()),
    ));
    fs::write(ctx.scenario_path, "backend_err_redact").expect("scen");
    match run_test_recovery_kit(&d, dest, &backend, ctx.kit_id, pw) {
        TestKitOutcome::Error { detail, .. } => {
            assert_no_secret(&detail, &backend_secret, "backend secret redacted");
        }
        other => panic!("backend_err_redact: expected Error, got {other:?}"),
    }

    // Timeout maps to DestinationUnreachable and leaves password_dir empty.
    let mut short_deps = deps(resolved, Path::new("/bin/false"), runtime_dir);
    short_deps.limit = Duration::from_millis(250);
    short_deps.kill_grace = Duration::from_millis(200);
    fs::write(ctx.scenario_path, "snap_timeout").expect("scen");
    match run_test_recovery_kit(
        &short_deps,
        dest,
        &BackendCredentials::none(),
        ctx.kit_id,
        pw,
    ) {
        TestKitOutcome::Error { error_kind, .. } => {
            assert_eq!(error_kind, ErrorKind::DestinationUnreachable);
        }
        other => panic!("snap_timeout: expected Error, got {other:?}"),
    }
    assert!(
        fs::read_dir(runtime_dir.password_dir())
            .expect("read password dir")
            .next()
            .is_none(),
        "password_dir must be empty after timeout"
    );
}

fn assert_runtime_dir_fail_closed(dir: &Path, runtime: &Path) {
    assert_eq!(
        KeyRuntimeDir::open(None).unwrap_err(),
        KeyFilesError::RuntimeDirMissing
    );
    assert!(KeyRuntimeDir::open(Some("relative/path".as_ref())).is_err());
    let wide = dir.join("wide");
    fs::create_dir(&wide).expect("wide");
    fs::set_permissions(&wide, fs::Permissions::from_mode(0o750)).expect("chmod 0750");
    assert!(KeyRuntimeDir::open(Some(wide.as_os_str())).is_err());
    let link = dir.join("link");
    symlink(runtime, &link).expect("symlink");
    assert!(KeyRuntimeDir::open(Some(link.as_os_str())).is_err());
}

/// AC-M9-478-4 (b), (d): reminder due calculation handles 0/6/12 intervals, month-end and
/// leap-day clamping, clock rollback, missing/corrupt `created`, `read_only`, and missing kit.
#[test]
fn ac_m9_478_4_kit_test_reminder_due_calculation_and_edge_cases() {
    use time::macros::datetime;

    let base = KitTestReminderInput {
        interval_months: 6,
        has_active_kit: true,
        read_only: false,
        kit_created: Some("2026-01-15 10:00:00"),
        last_tested_at: None,
    };

    for disabled in [0u32, 3, 24] {
        let input = KitTestReminderInput {
            interval_months: disabled,
            ..base
        };
        assert!(!is_kit_test_reminder_due(
            &input,
            datetime!(2027-01-15 00:00 UTC)
        ));
    }
    assert!(!is_kit_test_reminder_due(
        &KitTestReminderInput {
            has_active_kit: false,
            ..base
        },
        datetime!(2027-01-15 00:00 UTC)
    ));
    assert!(!is_kit_test_reminder_due(
        &KitTestReminderInput {
            read_only: true,
            ..base
        },
        datetime!(2027-01-15 00:00 UTC)
    ));
    assert!(!is_kit_test_reminder_due(
        &base,
        datetime!(2026-07-14 23:59 UTC)
    ));
    assert!(is_kit_test_reminder_due(
        &base,
        datetime!(2026-07-15 00:00 UTC)
    ));

    let tested = KitTestReminderInput {
        last_tested_at: Some(datetime!(2026-06-20 12:00 UTC)),
        ..base
    };
    assert!(!is_kit_test_reminder_due(
        &tested,
        datetime!(2026-12-19 23:59 UTC)
    ));
    assert!(is_kit_test_reminder_due(
        &tested,
        datetime!(2026-12-20 00:00 UTC)
    ));
    assert!(!is_kit_test_reminder_due(
        &tested,
        datetime!(2025-01-01 00:00 UTC)
    ));

    let aug31 = KitTestReminderInput {
        interval_months: 6,
        kit_created: Some("2026-08-31 09:00:00"),
        ..base
    };
    assert!(!is_kit_test_reminder_due(
        &aug31,
        datetime!(2027-02-27 23:59 UTC)
    ));
    assert!(is_kit_test_reminder_due(
        &aug31,
        datetime!(2027-02-28 00:00 UTC)
    ));

    let leap = KitTestReminderInput {
        interval_months: 12,
        kit_created: Some("2024-02-29 09:00:00"),
        ..base
    };
    assert!(!is_kit_test_reminder_due(
        &leap,
        datetime!(2025-02-27 23:59 UTC)
    ));
    assert!(is_kit_test_reminder_due(
        &leap,
        datetime!(2025-02-28 00:00 UTC)
    ));

    for bad in [None, Some(""), Some("2026-02-30 12:00:00"), Some("garbage")] {
        let input = KitTestReminderInput {
            kit_created: bad,
            last_tested_at: None,
            ..base
        };
        assert_eq!(kit_test_reminder_anchor_date(bad, None), None);
        assert!(!is_kit_test_reminder_due(
            &input,
            datetime!(2030-01-01 00:00 UTC)
        ));
    }
}

/// AC-M9-478-4 (d): 30-day snooze persists `{ key_id, at }`, rejects snooze after key renewal,
/// ignores clock rollback, prunes non-due entries, and fails calm on corrupt/oversized/symlinked files.
#[test]
fn ac_m9_478_4_kit_test_reminder_snooze_keyed_by_key_id_and_fail_calm() {
    use time::macros::datetime;

    let dir = tempfile::tempdir().expect("tempdir");
    let now = datetime!(2026-12-01 12:00 UTC);
    let k1 = "1111111111111111111111111111111111111111111111111111111111111111";
    let k2 = "2222222222222222222222222222222222222222222222222222222222222222";

    let mut snoozes = KitTestReminderSnoozes::new();
    snoozes.insert(
        "destaaaa".to_string(),
        KitTestReminderSnooze {
            key_id: k1.to_string(),
            at: now,
        },
    );
    save_kit_test_reminder_snoozes(dir.path(), &snoozes).expect("save snoozes");

    let loaded = load_kit_test_reminder_snoozes(dir.path());
    assert!(kit_test_reminder_snoozed(
        &loaded,
        "destaaaa",
        k1,
        now + time::Duration::days(29)
    ));
    assert!(!kit_test_reminder_snoozed(
        &loaded,
        "destaaaa",
        k1,
        now + time::Duration::days(30)
    ));
    assert!(!kit_test_reminder_snoozed(
        &loaded,
        "destaaaa",
        k2,
        now + time::Duration::days(1)
    ));
    assert!(!kit_test_reminder_snoozed(
        &loaded,
        "destaaaa",
        k1,
        now - time::Duration::seconds(1)
    ));

    let mut to_prune = loaded;
    assert!(prune_kit_test_reminder_snoozes(
        &mut to_prune,
        &[("destaaaa", k2)]
    ));
    assert!(to_prune.is_empty());

    let path = kit_test_reminder_snooze_path(dir.path());
    fs::write(&path, "{not-json").expect("write corrupt");
    assert!(load_kit_test_reminder_snoozes(dir.path()).is_empty());

    fs::write(&path, vec![b' '; 70 * 1024]).expect("write oversized");
    assert!(load_kit_test_reminder_snoozes(dir.path()).is_empty());

    let real = dir.path().join("real.json");
    fs::write(
        &real,
        format!(r#"{{"destaaaa":{{"key_id":"{k1}","at":"2026-12-01T12:00:00Z"}}}}"#),
    )
    .expect("write real");
    fs::remove_file(&path).expect("rm oversized");
    symlink(&real, &path).expect("symlink");
    assert!(
        load_kit_test_reminder_snoozes(dir.path()).is_empty(),
        "symlinked snooze file must fail calm"
    );
}
