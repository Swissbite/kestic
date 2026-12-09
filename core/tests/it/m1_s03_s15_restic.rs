// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::common;
use common::VersionDependent;

use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::tools::write_executable;

use kestic_core::clock::FakeClock;
use kestic_core::model::{Destination, DestinationKind, RunStatus};
use kestic_core::restic::{
    RecoveryAction, ResticCommandSpec, ResticFailureKind, ResticStreamEvent, classify_exit,
    parse_json_line, redact_secrets, run_restic,
};
use kestic_core::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
use std::fs;
use std::process::Command;
use tempfile::TempDir;
use time::macros::datetime;

#[test]
fn ac_m1_03_1_tolerant_json_parser_ignores_unknown_fields_and_message_types() {
    let unknown_msg = r#"{"message_type":"future_metric_v2","foo":"bar","nested":[1,2,3]}"#;
    let parsed_unknown = parse_json_line(unknown_msg).expect("unknown message type must parse");
    assert_eq!(
        parsed_unknown,
        ResticStreamEvent::Unknown {
            message_type: Some("future_metric_v2".to_string())
        }
    );

    let summary_with_extra = r#"{
        "message_type":"summary",
        "files_new":12,
        "files_changed":3,
        "files_unmodified":100,
        "dirs_new":2,
        "dirs_changed":1,
        "dirs_unmodified":10,
        "data_added":4096,
        "total_files_processed":115,
        "total_bytes_processed":987654,
        "snapshot_id":"abc123def456",
        "unexpected_future_field":{"ok":true}
    }"#;
    match parse_json_line(summary_with_extra).expect("summary with unknown field must parse") {
        ResticStreamEvent::Summary(stats) => {
            assert_eq!(
                stats.snapshot_id.as_ref().map(|s| s.as_str()),
                Some("abc123def456")
            );
            assert_eq!(stats.files_new, 12);
            assert_eq!(stats.total_files_processed, 115);
            assert_eq!(stats.total_bytes_processed, 987_654);
        }
        other => panic!("expected Summary, got {other:?}"),
    }
}

/// AC-M1-03-2 (NFR-10): exit codes 0, 3, 10, 11, 12 and an undocumented one map to the run status
/// and failure kind; an undocumented code keeps restic's raw message.
#[test]
fn ac_m1_03_2_exit_codes_map_to_status_and_failure_kind() {
    assert_eq!(classify_exit(0, None, vec![], "").status, RunStatus::Ok);

    let w = classify_exit(
        3,
        None,
        vec!["/home/alice/secret.key".to_string()],
        "incomplete",
    );
    assert_eq!(w.status, RunStatus::Warning);

    let e10 = classify_exit(10, Some("repository does not exist"), vec![], "");
    assert_eq!(e10.status, RunStatus::Error);
    assert_eq!(e10.kind, ResticFailureKind::RepositoryMissing);

    let e11 = classify_exit(11, Some("unable to create lock in backend"), vec![], "");
    assert_eq!(e11.status, RunStatus::Error);
    assert_eq!(e11.kind, ResticFailureKind::RepositoryLocked);

    let e12 = classify_exit(12, Some("wrong password or no key found"), vec![], "");
    assert_eq!(e12.status, RunStatus::Error);
    assert_eq!(e12.kind, ResticFailureKind::WrongPassword);

    let e99 = classify_exit(99, None, vec![], "weird backend boom");
    assert_eq!(e99.status, RunStatus::Error);
    assert_eq!(e99.kind, ResticFailureKind::Unknown { exit_code: 99 });
    assert_eq!(e99.raw_detail.as_deref(), Some("weird backend boom"));
}

/// AC-M1-15-1, AC-M1-15-2 (FR-37): failures offer their recovery action, a network failure of exit
/// 1 is a destination problem, and an unknown exit code names the code in its summary.
#[test]
fn ac_m1_15_1_failures_offer_recovery_action_and_unknown_code_is_named() {
    let w = classify_exit(
        3,
        None,
        vec!["/home/alice/secret.key".to_string()],
        "incomplete",
    );
    assert_eq!(w.action, Some(RecoveryAction::AddToExcludes));

    let e12 = classify_exit(12, Some("wrong password or no key found"), vec![], "");
    assert_eq!(e12.action, Some(RecoveryAction::UpdateStoredPassword));

    let e1_net = classify_exit(1, Some("dial tcp: connection refused"), vec![], "");
    assert_eq!(e1_net.kind, ResticFailureKind::DestinationUnreachable);

    let e99 = classify_exit(99, None, vec![], "weird backend boom");
    assert!(e99.kind.default_summary().contains("99"));
}

#[test]
fn classify_exit_maps_no_matching_id_found_to_snapshot_missing() {
    let res = classify_exit(1, Some("Fatal: no matching ID found"), vec![], "");
    assert_eq!(res.status, RunStatus::Error);
    assert_eq!(res.kind, ResticFailureKind::SnapshotMissing);
    assert_eq!(
        res.kind.error_kind(),
        kestic_i18n::codes::ErrorKind::SnapshotMissing
    );
    assert!(!res.kind.is_permanent());

    // Source item paths containing "no matching ID found" in stderr JSON must not mask a network error.
    let net = classify_exit(
        1,
        Some("dial tcp 127.0.0.1:8000: connection refused"),
        vec![],
        r#"{"message_type":"error","error":{"message":"permission denied"},"during":"archival","item":"/tmp/src/no matching ID found/secret"}"#,
    );
    assert_eq!(net.kind, ResticFailureKind::DestinationUnreachable);

    // Path substrings in exit_error or JSON error lines must not misclassify as SnapshotMissing.
    let target_perm = classify_exit(
        1,
        Some(
            "cannot create target directory: mkdir /tmp/no matching ID found/ro/out: permission denied",
        ),
        vec![],
        "",
    );
    assert_ne!(target_perm.kind, ResticFailureKind::SnapshotMissing);

    let disk_full = classify_exit(
        1,
        None,
        vec![],
        "{\"message_type\":\"error\",\"error\":{\"message\":\"permission denied\"},\"during\":\"archival\",\"item\":\"/tmp/src/no matching ID found/secret\"}\nFatal: disk full",
    );
    assert_ne!(disk_full.kind, ResticFailureKind::SnapshotMissing);

    // Repo paths containing DNS/auth keywords must not mask a missing-snapshot prefix.
    let lookup_path = classify_exit(
        1,
        Some(
            "failed to load snapshot 739d1379: open /tmp/my lookup dir/repo/snapshots/739d1379: no such file or directory",
        ),
        vec![],
        "",
    );
    assert_eq!(lookup_path.kind, ResticFailureKind::SnapshotMissing);

    let auth_path = classify_exit(
        1,
        Some(
            "Fatal: failed to find snapshot: failed to load snapshot 739d1379: open /tmp/unauthorized/repo/snapshots/739d1379: no such file or directory",
        ),
        vec![],
        "",
    );
    assert_eq!(auth_path.kind, ResticFailureKind::SnapshotMissing);

    // Non-missing-snapshot failures during snapshot load must still classify by their real cause.
    assert_eq!(
        classify_exit(
            1,
            Some(
                "failed to load snapshot 237b6993: unexpected HTTP response (401): 401 Unauthorized"
            ),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::BackendAuthFailed
    );
    assert_eq!(
        classify_exit(
            1,
            Some("Fatal: failed to find snapshot: failed to load snapshot 237b6993: unexpected HTTP response (403): 403 Forbidden"),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::BackendAuthFailed
    );
    assert_eq!(
        classify_exit(
            1,
            Some("failed to load snapshot 237b6993: open /tmp/repo/snapshots/237b6993: permission denied"),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::GenericFailure
    );
    assert_eq!(
        classify_exit(
            1,
            Some("failed to load snapshot 07f0d233: LoadRaw(<snapshot/07f0d23304>): invalid data returned"),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::GenericFailure
    );
    assert_eq!(
        classify_exit(
            1,
            Some("failed to load snapshot 237b6993: Get \"http://127.0.0.1:1/snapshots/237b6993\": dial tcp 127.0.0.1:1: connection refused"),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::DestinationUnreachable
    );
    assert_eq!(
        classify_exit(
            1,
            Some("failed to load snapshot 7d8f6558: <snapshot/7d8f6558c6> does not exist"),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::SnapshotMissing
    );
    assert_eq!(
        classify_exit(
            1,
            Some("failed to load snapshot 7d8f6558: The specified key does not exist."),
            vec![],
            "",
        )
        .kind,
        ResticFailureKind::SnapshotMissing
    );
}

#[test]
fn deleted_64hex_snapshot_classifies_as_snapshot_missing_across_restic_versions() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("repo");
        let src_dir = dir.path().join("src");
        let restore_dir = dir.path().join("restore");
        fs::create_dir_all(&src_dir).expect("src");
        fs::create_dir_all(&restore_dir).expect("restore");
        fs::write(src_dir.join("file.txt"), b"hello").expect("write");

        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
        let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
        let password_file = dir.path().join("repo-password");
        fs::write(&password_file, format!("{}\n", strong_password())).expect("write password");
        let pw_cmd = format!(
            "cat {}",
            shlex::try_quote(&password_file.to_string_lossy()).expect("quote path")
        );

        let make_spec = |args: Vec<String>| {
            let mut spec = ResticCommandSpec::for_destination(&restic_bin, "kestic", &dest, args)
                .with_cache_dir(Some(&cache_dir));
            spec.low_priority = false;
            spec.password_command_override = Some(pw_cmd.clone());
            spec
        };

        let init_res = run_restic(
            &make_spec(vec!["init".into()]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("init");
        assert_eq!(init_res.exit_code, 0, "[{label}] init failed");

        let mut snap_id = None;
        let backup_res = run_restic(
            &make_spec(vec![
                "backup".into(),
                "--json".into(),
                src_dir.display().to_string(),
            ]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |ev| {
                if let ResticStreamEvent::Summary(s) = ev {
                    snap_id = s.snapshot_id.clone();
                }
            },
        )
        .expect("backup");
        assert_eq!(backup_res.exit_code, 0, "[{label}] backup failed");
        let id = snap_id.expect("snapshot id");
        assert!(id.is_full(), "[{label}] expected 64-hex snapshot id");

        let forget_res = run_restic(
            &make_spec(vec!["forget".into(), "--prune".into(), id.to_string()]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("forget");
        assert_eq!(forget_res.exit_code, 0, "[{label}] forget failed");

        let ls_res = run_restic(
            &make_spec(vec![
                "ls".into(),
                "--no-lock".into(),
                "--json".into(),
                id.to_string(),
            ]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("ls");
        assert_eq!(ls_res.exit_code, 1, "[{label}] ls on deleted snapshot");
        assert_eq!(
            ls_res.presentation.kind,
            ResticFailureKind::SnapshotMissing,
            "[{label}] ls detail: {:?}",
            ls_res.presentation.raw_detail
        );
        assert_eq!(
            ls_res.presentation.kind.error_kind(),
            kestic_i18n::codes::ErrorKind::SnapshotMissing
        );

        let restore_res = run_restic(
            &make_spec(vec![
                "restore".into(),
                "--dry-run".into(),
                "--no-lock".into(),
                "--json".into(),
                "--target".into(),
                restore_dir.display().to_string(),
                id.to_string(),
            ]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("restore");
        assert_eq!(
            restore_res.exit_code, 1,
            "[{label}] restore --dry-run on deleted snapshot"
        );
        assert_eq!(
            restore_res.presentation.kind,
            ResticFailureKind::SnapshotMissing,
            "[{label}] restore detail: {:?}",
            restore_res.presentation.raw_detail
        );
    }
}

#[test]
fn ac_m1_15_3_exit_error_json_from_real_restic_stderr_is_captured() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let missing_repo = dir.path().join("nonexistent-repo");
        let dest = Destination::new("Missing", DestinationKind::Local { path: missing_repo })
            .expect("dest");

        let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
        let mut spec = ResticCommandSpec::for_destination(
            &restic_bin,
            "kestic",
            &dest,
            vec!["snapshots".to_string()],
        )
        .with_cache_dir(Some(&cache_dir));
        spec.low_priority = false;
        let password_file = dir.path().join("repo-password");
        fs::write(&password_file, format!("{}\n", strong_password())).expect("write password");
        spec.password_command_override = Some(format!(
            "cat {}",
            shlex::try_quote(&password_file.to_string_lossy()).expect("quote path")
        ));

        let res = run_restic(&spec, &dest, None, &clock, None, &[], |_| {})
            .unwrap_or_else(|e| panic!("{label}: runner failed: {e}"));

        assert_eq!(
            res.exit_code, 10,
            "{label} expected exit 10 on missing repo"
        );
        assert_eq!(res.presentation.kind, ResticFailureKind::RepositoryMissing);
        let detail = res
            .presentation
            .raw_detail
            .as_deref()
            .expect("exit_error message captured");
        assert!(
            detail.contains("does not exist"),
            "{label} unexpected exit_error detail: {detail}"
        );
    }
}

#[test]
fn ac_m1_03_3_and_03_4_nice_ionice_and_no_secrets_in_proc_cmdline() {
    let dir = TempDir::new().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir");

    let dest = Destination::new(
        "REST Test",
        DestinationKind::Rest {
            url: "https://backup.example.invalid/repo".to_string(),
            username: Some("alice".to_string()),
        },
    )
    .expect("dest");

    let store = InMemorySecretStore::new();
    let repo_secret = strong_password();
    let rest_secret = strong_password();
    let repo_secret = repo_secret.as_str();
    let rest_secret = rest_secret.as_str();
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(repo_secret),
        )
        .expect("set repo secret");
    store
        .set_secret(
            &dest.id,
            &SecretKind::Rest,
            &SecretValue::from_str_secret(rest_secret),
        )
        .expect("set rest secret");

    // Fake executable simulating `restic`: inspects /proc/self/stat (field 19 = nice),
    // `ionice -p $$`, `/proc/self/cmdline`, and env vars.
    let probe = dir.path().join("fake-restic");
    let out_file = dir.path().join("probe.out");
    let script = format!(
        r#"#!/usr/bin/env sh
nice_val=$(awk '{{print $19}}' /proc/$$/stat)
io_val=$(ionice -p $$)
cmdline=$(tr '\0' ' ' < /proc/$$/cmdline)
printf 'nice=%s\nio=%s\ncmdline=%s\nhas_pw_env=%s\nhas_pw_cmd=%s\nhas_rest_pw=%s\n' \
    "$nice_val" "$io_val" "$cmdline" \
    "${{RESTIC_PASSWORD:+YES}}" "${{RESTIC_PASSWORD_COMMAND:-NONE}}" "${{RESTIC_REST_PASSWORD:-NONE}}" \
    > {}
printf '{{"message_type":"summary","files_new":1,"snapshot_id":"deadbeef"}}\n'
"#,
        shlex::try_quote(&out_file.to_string_lossy()).unwrap()
    );
    write_executable(&probe, &script);

    let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
    let mut spec = ResticCommandSpec::for_destination(
        &probe,
        "/usr/bin/kestic",
        &dest,
        vec!["backup".to_string(), "/tmp".to_string()],
    );
    spec.low_priority = true;

    let res = run_restic(&spec, &dest, Some(&store), &clock, None, &[], |_| {}).expect("run probe");
    assert_eq!(res.exit_code, 0);

    let stat = fs::read_to_string("/proc/self/stat").expect("read /proc/self/stat");
    let (_, after_comm) = stat.rsplit_once(')').expect("comm in /proc/self/stat");
    // Fields after `comm` start at field 3 (state), so field 19 (nice) is index 16.
    let own_nice: i32 = after_comm
        .split_whitespace()
        .nth(16)
        .expect("nice field in /proc/self/stat")
        .parse()
        .expect("parse nice");
    let expected_nice = (own_nice + 10).min(19);

    let captured = fs::read_to_string(&out_file).expect("read probe output");
    // Failure messages show the probe output with both secrets replaced.
    let shown = captured
        .replace(repo_secret, "<repo secret>")
        .replace(rest_secret, "<rest secret>");
    assert!(
        captured.contains(&format!("nice={expected_nice}\n")),
        "captured:\n{shown}"
    );
    assert!(captured.contains("io=idle\n"), "captured:\n{shown}");
    assert!(
        captured.contains("has_pw_env=\n"),
        "RESTIC_PASSWORD must not be set:\n{shown}"
    );
    assert!(
        captured.contains(&format!(
            "has_pw_cmd=/usr/bin/kestic secret get {}",
            dest.id
        )),
        "captured:\n{shown}"
    );
    assert_no_secret(&captured, repo_secret, "probe output (repo secret)");
    let cmdline = captured
        .lines()
        .find(|l| l.starts_with("cmdline="))
        .expect("cmdline line");
    assert_no_secret(cmdline, rest_secret, "probe cmdline (rest secret)");

    // Also verify real `ionice`/`nice` values via command transparency string (AC-M1-14-1, AC-M1-14-2).
    let shell_cmd = spec.to_transparent_shell_command();
    assert!(shell_cmd.contains("ionice -c 3 nice -n 10"));
    assert!(shell_cmd.contains(&format!(
        "RESTIC_PASSWORD_COMMAND='kestic secret get {}'",
        dest.id
    )));
    assert!(shell_cmd.contains(&format!(
        "RESTIC_REST_PASSWORD=\"$(kestic secret get {} rest)\"",
        dest.id
    )));
    assert_no_secret(&shell_cmd, repo_secret, "transparency string (repo secret)");
    assert_no_secret(&shell_cmd, rest_secret, "transparency string (rest secret)");

    // Verify redaction helper never leaves secrets in logs.
    let redacted = redact_secrets(
        &format!("error with {repo_secret} and {rest_secret}"),
        &[repo_secret, rest_secret],
    );
    assert_no_secret(&redacted, repo_secret, "redacted log (repo secret)");
    assert_no_secret(&redacted, rest_secret, "redacted log (rest secret)");

    // Sanity-check `Command::new("ionice")` exists on host.
    assert!(Command::new("ionice").arg("-V").status().is_ok());
}
