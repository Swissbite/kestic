// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Manual verification of a destination's recovery kit passphrase (`TestRecoveryKit`).
//!
//! Runs `restic key list --json --no-lock --key-hint <kit_id>` first to confirm the passphrase
//! opens the exact recorded recovery key (`current.id == kit_id`), and only on a match runs
//! `restic snapshots --json --no-lock --latest 1 --key-hint <kit_id>` to verify snapshot metadata
//! readability. The passphrase is written solely to a `0600` file under
//! `$XDG_RUNTIME_DIR/kestic/pw/` and deleted when dropped.

use crate::destination::credentials::BackendCredentials;
use crate::keys::files::{KeyFilesError, KeyRuntimeDir};
use crate::keys::flow::key_list_args;
use crate::keys::list::{KeyId, KeyList};
use crate::keys::recovery_kit::{PasswordProblem, password_problem, redact_recovery_passphrases};
use crate::keys::runner::{StepAccess, StepOutput, run_step};
use crate::keys::secret_text::SecretText;
use crate::model::Destination;
use crate::provider::ResolvedRestic;
use crate::restic::{ResticCommandSpec, Transport, classify_exit_for, redact_secrets};
use crate::snapshot::ResticSnapshot;
use kestic_i18n::codes::ErrorKind;
use std::path::Path;
use std::time::Duration;

/// Why an entered recovery kit test passphrase was rejected before running restic.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TestKitInputError {
    #[error("the recovery kit passphrase cannot be used: {0:?}")]
    InvalidPassphrase(PasswordProblem),
    #[error("the destination has no active recovery kit")]
    NoActiveKit,
}

/// Validates a passphrase entered for `TestRecoveryKit` using [`super::recovery_kit::password_problem`].
pub fn validate_test_kit_passphrase(passphrase: &SecretText) -> Result<(), TestKitInputError> {
    if let Some(problem) = password_problem(passphrase) {
        return Err(TestKitInputError::InvalidPassphrase(problem));
    }
    Ok(())
}

/// Dependencies for [`run_test_recovery_kit`].
pub struct TestRecoveryKitDeps<'a> {
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub runtime_dir: &'a KeyRuntimeDir,
    pub ssh_config: Option<&'a Path>,
    pub limit: Duration,
    pub kill_grace: Duration,
}

/// Outcome of verifying a recovery kit passphrase against the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestKitOutcome {
    /// The passphrase opened the exact recorded recovery key and `snapshots --latest 1` succeeded.
    Matched { matched_key_id: KeyId },
    /// The passphrase opened the repository using a different key (for example, the backup password).
    OtherKey { matched_key_id: KeyId },
    /// restic rejected the passphrase with exit code 12.
    WrongPassword,
    /// The verification could not complete (network/repo error, malformed JSON, timeout).
    Error {
        error_kind: ErrorKind,
        detail: String,
    },
    /// The runtime directory could not hold the temporary password file (fail-closed).
    RuntimeDir(KeyFilesError),
}

fn redact_detail(raw: &str, backend: &BackendCredentials, passphrase: &SecretText) -> String {
    let mut secrets = backend.redaction_values();
    let pw_str = passphrase
        .with_str(|s| zeroize::Zeroizing::new(s.to_owned()))
        .ok();
    if let Some(ref pw) = pw_str
        && !pw.is_empty()
    {
        secrets.push(pw.as_str());
    }
    let redacted = redact_secrets(raw, &secrets);
    redact_recovery_passphrases(&redacted, "***REDACTED***")
}

fn classify_step_error(
    destination: &Destination,
    out: &StepOutput,
    backend: &BackendCredentials,
    passphrase: &SecretText,
) -> TestKitOutcome {
    if out.timed_out {
        return TestKitOutcome::Error {
            error_kind: ErrorKind::DestinationUnreachable,
            detail: "restic did not finish within the time limit".to_owned(),
        };
    }
    let code = out.exit_code.unwrap_or(1);
    let raw = out
        .stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("restic failed without a message");
    let safe_stderr = redact_detail(&out.stderr, backend, passphrase);
    let presentation = classify_exit_for(
        Transport::of(&destination.kind),
        code,
        None,
        Vec::new(),
        &safe_stderr,
    );
    let detail = redact_detail(
        presentation.raw_detail.as_deref().unwrap_or(raw),
        backend,
        passphrase,
    );
    TestKitOutcome::Error {
        error_kind: presentation.kind.error_kind(),
        detail,
    }
}

fn make_spec(
    deps: &TestRecoveryKitDeps<'_>,
    destination: &Destination,
    args: Vec<String>,
) -> ResticCommandSpec {
    let mut spec = ResticCommandSpec::for_destination(
        deps.resolved.binary.clone(),
        deps.kestic_binary,
        destination,
        args,
    )
    .with_ssh_config(deps.ssh_config);
    spec.json_output = false;
    spec.low_priority = false;
    spec
}

/// Runs the two-step recovery kit verification against `destination` using `passphrase`.
/// Never touches `SecretStore`; callers supply only the backend credentials required by `destination`.
pub fn run_test_recovery_kit(
    deps: &TestRecoveryKitDeps<'_>,
    destination: &Destination,
    backend: &BackendCredentials,
    expected_kit_id: &str,
    passphrase: &SecretText,
) -> TestKitOutcome {
    let pw_file = match deps.runtime_dir.write_password(passphrase) {
        Ok(file) => file,
        Err(err) => return TestKitOutcome::RuntimeDir(err),
    };
    let access = StepAccess::File(pw_file.path());

    // Step 1: confirm decryption and exact current key ID via `key list`.
    let key_spec = make_spec(deps, destination, key_list_args(Some(expected_kit_id)));
    let key_out = match run_step(&key_spec, access, backend, deps.limit, deps.kill_grace) {
        Ok(out) => out,
        Err(err) => {
            return TestKitOutcome::Error {
                error_kind: ErrorKind::Unknown,
                detail: redact_detail(&err.to_string(), backend, passphrase),
            };
        }
    };
    if key_out.wrong_password() {
        return TestKitOutcome::WrongPassword;
    }
    if !key_out.succeeded() {
        return classify_step_error(destination, &key_out, backend, passphrase);
    }
    let key_list = match KeyList::parse(&key_out.stdout) {
        Ok(list) => list,
        Err(err) => {
            return TestKitOutcome::Error {
                error_kind: ErrorKind::Unknown,
                detail: redact_detail(&err.to_string(), backend, passphrase),
            };
        }
    };
    let current_id = key_list.current().id.clone();
    if current_id.as_str() != expected_kit_id {
        return TestKitOutcome::OtherKey {
            matched_key_id: current_id,
        };
    }

    // Step 2: only after exact key match, verify snapshot metadata readability.
    let snap_args = [
        "snapshots",
        "--json",
        "--no-lock",
        "--latest",
        "1",
        "--key-hint",
        expected_kit_id,
    ]
    .map(str::to_owned)
    .to_vec();
    let snap_spec = make_spec(deps, destination, snap_args);
    let snap_out = match run_step(&snap_spec, access, backend, deps.limit, deps.kill_grace) {
        Ok(out) => out,
        Err(err) => {
            return TestKitOutcome::Error {
                error_kind: ErrorKind::Unknown,
                detail: redact_detail(&err.to_string(), backend, passphrase),
            };
        }
    };
    if snap_out.wrong_password() {
        return TestKitOutcome::WrongPassword;
    }
    if !snap_out.succeeded() {
        return classify_step_error(destination, &snap_out, backend, passphrase);
    }
    let trimmed = snap_out.stdout.trim();
    if serde_json::from_str::<Option<Vec<ResticSnapshot>>>(trimmed).is_err() {
        return TestKitOutcome::Error {
            error_kind: ErrorKind::Unknown,
            detail: "restic snapshots returned invalid JSON".to_owned(),
        };
    }

    TestKitOutcome::Matched {
        matched_key_id: current_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-M9-478-1 (c): non-UTF-8 bytes and > MAX_PASSWORD_BYTES are rejected before restic.
    #[test]
    fn ac_m9_478_1_c_rejects_non_utf8_and_oversized_bytes() {
        assert_eq!(
            validate_test_kit_passphrase(&SecretText::from_bytes(vec![0xff, 0xfe])),
            Err(TestKitInputError::InvalidPassphrase(
                PasswordProblem::NotUtf8
            ))
        );
        assert_eq!(
            validate_test_kit_passphrase(&SecretText::from_bytes(vec![b'a'; 1025])),
            Err(TestKitInputError::InvalidPassphrase(
                PasswordProblem::TooLong
            ))
        );
        assert_eq!(
            validate_test_kit_passphrase(&SecretText::from_bytes(vec![b'a'; 1024])),
            Ok(())
        );
    }

    /// AC-M9-478-4 (b), (d): reminder due calculation handles 0/6/12 intervals, month-end and
    /// leap-day clamping, clock rollback, missing/corrupt `created`, `read_only`, and missing kit.
    #[test]
    fn ac_m9_478_4_kit_test_reminder_due_calculation_and_edge_cases() {
        use crate::keys::recovery_kit::{
            KitTestReminderInput, is_kit_test_reminder_due, kit_test_reminder_anchor_date,
        };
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
        use crate::keys::recovery_kit::{
            KitTestReminderSnooze, KitTestReminderSnoozes, kit_test_reminder_snooze_path,
            kit_test_reminder_snoozed, load_kit_test_reminder_snoozes,
            prune_kit_test_reminder_snoozes, save_kit_test_reminder_snoozes,
        };
        use std::os::unix::fs::symlink;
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
        std::fs::write(&path, "{not-json").expect("write corrupt");
        assert!(load_kit_test_reminder_snoozes(dir.path()).is_empty());

        std::fs::write(&path, vec![b' '; 70 * 1024]).expect("write oversized");
        assert!(load_kit_test_reminder_snoozes(dir.path()).is_empty());

        let real = dir.path().join("real.json");
        std::fs::write(
            &real,
            format!(r#"{{"destaaaa":{{"key_id":"{k1}","at":"2026-12-01T12:00:00Z"}}}}"#),
        )
        .expect("write real");
        std::fs::remove_file(&path).expect("rm oversized");
        symlink(&real, &path).expect("symlink");
        assert!(
            load_kit_test_reminder_snoozes(dir.path()).is_empty(),
            "symlinked snooze file must fail calm"
        );
    }
}
