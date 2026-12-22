// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! AC-M9-478-1 & AC-M9-478-4: recovery kit verification and reminder unit/restic integration tests.

use crate::common::{self, ResticRig, VersionDependent};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::keys::files::{KeyFilesError, KeyRuntimeDir};
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::{
    KitTestReminderInput, KitTestReminderSnooze, KitTestReminderSnoozes, PasswordProblem,
    TestKitInputError, TestKitOutcome, TestRecoveryKitDeps, is_kit_test_reminder_due,
    kit_test_reminder_anchor_date, kit_test_reminder_snooze_path, kit_test_reminder_snoozed,
    load_kit_test_reminder_snoozes, prune_kit_test_reminder_snoozes, run_test_recovery_kit,
    save_kit_test_reminder_snoozes, validate_test_kit_passphrase,
};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::Destination;
use kestic_core::provider::ResolvedRestic;
use kestic_core::secrets::SecretStore;
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::{short_tempdir, write_executable};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

fn setup_repo_with_kit(
    restic: &Path,
) -> (
    tempfile::TempDir,
    ResticRig,
    Destination,
    KeyRuntimeDir,
    String,
    String,
    String,
) {
    let dir = short_tempdir("kestic-testkit-478");
    let rig = ResticRig::new(
        dir.path(),
        restic,
        time::macros::datetime!(2026-12-10 12:00 UTC),
    );
    let repo_dir = dir.path().join("repo");
    let daily_pw = strong_password();
    let kit_pw = strong_password();
    let repo = copy_template_repo_with_passwords(restic, &repo_dir, &daily_pw, Some(&kit_pw));
    let kit_id = repo.kit_key_id.expect("kit key id");
    let dest = Destination::new(
        "KitRepo",
        kestic_core::model::DestinationKind::Local { path: repo_dir },
    )
    .expect("dest");
    rig.store
        .set_secret(
            &dest.id,
            &kestic_core::secrets::SecretKind::Repo,
            &kestic_core::secrets::SecretValue::from_str_secret(daily_pw.clone()),
        )
        .expect("store daily pw");
    let runtime = make_runtime(dir.path());
    let runtime_dir = KeyRuntimeDir::open(Some(runtime.as_os_str())).expect("open runtime");
    (dir, rig, dest, runtime_dir, daily_pw, kit_pw, kit_id)
}

/// AC-M9-478-1 (a), (b), (f): real restic 0.18.0 + latest test `matched` (empty repo with 0
/// snapshots), `other_key` (everyday password), and `wrong_password` (exit 12), leaving no `pw-*`
/// files behind.
#[test]
fn ac_m9_478_1_real_restic_matched_other_key_and_wrong_password() {
    for (version, restic_bin) in common::restic_versions::all(VersionDependent::KeyList) {
        let (_dir, rig, dest, runtime_dir, daily_pw, kit_pw, kit_id) =
            setup_repo_with_kit(&restic_bin);
        let d = deps(&rig.resolved, &rig.helper, &runtime_dir);

        // Matched (template repo with 0 snapshots).
        let out_ok = run_test_recovery_kit(
            &d,
            &dest,
            &BackendCredentials::none(),
            &kit_id,
            &SecretText::from_string(kit_pw),
        );
        assert_eq!(
            out_ok,
            TestKitOutcome::Matched {
                matched_key_id: kit_id.parse().expect("kit id")
            },
            "restic {version}: kit passphrase must match"
        );

        // Other key (daily backup password opens repo, but key id != kit_id).
        let out_other = run_test_recovery_kit(
            &d,
            &dest,
            &BackendCredentials::none(),
            &kit_id,
            &SecretText::from_string(daily_pw),
        );
        match out_other {
            TestKitOutcome::OtherKey { matched_key_id } => {
                assert_ne!(matched_key_id.as_str(), kit_id);
            }
            other => panic!("expected OtherKey, got {other:?}"),
        }

        // Wrong password (exit 12).
        let out_wrong = run_test_recovery_kit(
            &d,
            &dest,
            &BackendCredentials::none(),
            &kit_id,
            &SecretText::from_string("definitely-wrong-passphrase-478".to_owned()),
        );
        assert_eq!(out_wrong, TestKitOutcome::WrongPassword);

        // No temporary password files left behind.
        let leftovers: Vec<_> = fs::read_dir(runtime_dir.password_dir())
            .expect("read pw dir")
            .flatten()
            .collect();
        assert!(leftovers.is_empty(), "leftover pw files: {leftovers:?}");
    }
}

/// AC-M9-478-1 (a), (b), (e): fake restic verifies call order (`key list` before `snapshots`,
/// NO `snapshots` on `other_key`), `0600` password file mode, passphrase absent from
/// `/proc/<pid>/cmdline`, Go-JSON-escaped secret redaction, `snapshots` exit 12 -> `wrong_password`,
/// malformed `key list` JSON -> `error`, and cleanup on error.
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
