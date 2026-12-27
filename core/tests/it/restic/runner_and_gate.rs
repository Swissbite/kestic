// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Non-restic (unit/fake-script) integration tests for the restic runner, run gate, exit-code
//! classification, provider resolution, and isolated SSH command construction.

use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, load_optional_config, parse_config_str, save_config};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::probe_repository;
use kestic_core::destination::sftp::{KnownHostsPathError, KnownHostsPaths, restic_options_for};
use kestic_core::model::{Destination, DestinationKind, ResticProvider, RunStatus};
use kestic_core::provider::{
    MIN_RESTIC_VERSION, ResolvedRestic, ResticLocations, ResticProviderError, ResticSurvey,
    check_binary_version, parse_version_text, resolve_and_check, resolve_with,
};
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_core::restic::{
    RecoveryAction, ResticCommandSpec, ResticFailureKind, ResticStreamEvent, classify_exit,
    parse_json_line, redact_secrets, run_restic,
};
use kestic_core::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
use kestic_i18n::codes::{ResticPathProblem, ResticStatusCode};
use kestic_i18n::messages::ResticStatusParams;
use kestic_test_support::gui::run_with_temp_home;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::process::run_in_isolated_process;
use kestic_test_support::release_mock::{
    write_restic_0_16_4_stand_in, write_restic_stand_in as json_stand_in,
};
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::try_poll_every;
use semver::Version;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;
use time::macros::datetime;

// ---------------------------------------------------------------------------
// M5-S06b: Run gate
// ---------------------------------------------------------------------------

const BLOCKED: Duration = Duration::from_millis(400);
const DONE: Duration = Duration::from_secs(10);

fn stand_in(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let marker = dir.join("starts");
    let hold = dir.join("hold");
    let path = dir.join("restic");
    write_executable(
        &path,
        &format!(
            "#!/bin/sh\necho start >> '{marker}'\nwhile [ -f '{hold}' ]; do sleep 0.05; done\n\
             echo '{{\"message_type\":\"version\",\"version\":\"0.19.1\"}}'\n",
            marker = marker.display(),
            hold = hold.display(),
        ),
    );
    (path, marker, hold)
}

fn starts(marker: &Path) -> usize {
    std::fs::read_to_string(marker).map_or(0, |text| text.lines().count())
}

fn wait_for_starts(marker: &Path, n: usize) {
    try_poll_every(DONE, Duration::from_millis(20), || {
        (starts(marker) >= n).then_some(())
    })
    .expect("restic did not start");
}

fn local_destination(dir: &Path) -> Destination {
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    Destination::new("Gate", DestinationKind::Local { path: repo }).expect("destination")
}

fn run_snapshots(restic: &Path, dir: &Path) {
    let dest = local_destination(dir);
    let mut spec =
        ResticCommandSpec::for_destination(restic, "kestic", &dest, vec!["snapshots".to_string()]);
    spec.low_priority = false;
    spec.password_command_override = Some("echo password".to_string());
    let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
    run_restic(&spec, &dest, None, &clock, None, &[], |_| {}).expect("run restic");
}

/// The connection test's `restic cat config` (its result does not matter here).
fn probe(restic: &Path, dir: &Path) {
    let dest = local_destination(dir);
    let resolved = ResolvedRestic {
        binary: restic.to_path_buf(),
        version: semver::Version::new(0, 19, 1),
    };
    let store = InMemorySecretStore::default();
    let env = crate::common::TempResticEnv::new(dir, datetime!(2026-12-01 12:00:00 UTC));
    let runtime = env.runtime(&resolved, &store);
    // Only whether and when restic starts counts; the stand-in is no repository.
    drop(probe_repository(
        &dest,
        &BackendCredentials::none(),
        &runtime,
    ));
}

/// AC-M5-06-8 (c): a run (`run_restic`), a version check and a connection test that start while
/// the binary is being replaced wait until the replacement is done.
#[test]
fn ac_m5_06_8_restic_waits_during_replacement() {
    run_in_isolated_process(
        "ac_m5_06_8_restic_waits_during_replacement",
        "KESTIC_M5_06_8_WAIT_INNER",
        || {
            let dir = tempfile::tempdir().expect("dir");
            let (restic, marker, _hold) = stand_in(dir.path());
            let lease = ResticBinaryGate::global()
                .replace_when_idle(&|| false)
                .expect("idle gate");

            let (run_done, run_rx) = mpsc::channel();
            let run_restic_bin = restic.clone();
            let run_dir = dir.path().to_path_buf();
            let run = thread::spawn(move || {
                run_snapshots(&run_restic_bin, &run_dir);
                run_done.send(()).expect("send");
            });
            let (check_done, check_rx) = mpsc::channel();
            let check_bin = restic.clone();
            let check = thread::spawn(move || {
                let resolved = check_binary_version(&check_bin).expect("version check");
                check_done.send(resolved.version.to_string()).expect("send");
            });

            let (probe_done, probe_rx) = mpsc::channel();
            let probe_bin = restic;
            let probe_dir = dir.path().join("probe");
            let probing = thread::spawn(move || {
                probe(&probe_bin, &probe_dir);
                probe_done.send(()).expect("send");
            });

            // (c) none of them starts restic while the replace lease is held
            assert!(run_rx.recv_timeout(BLOCKED).is_err());
            assert!(check_rx.recv_timeout(Duration::ZERO).is_err());
            assert!(probe_rx.recv_timeout(Duration::ZERO).is_err());
            assert_eq!(starts(&marker), 0, "restic started during the replacement");

            drop(lease);
            assert_eq!(run_rx.recv_timeout(DONE), Ok(()));
            assert_eq!(check_rx.recv_timeout(DONE), Ok("0.19.1".to_string()));
            assert_eq!(probe_rx.recv_timeout(DONE), Ok(()));
            assert_eq!(starts(&marker), 3);
            run.join().expect("run");
            check.join().expect("check");
            probing.join().expect("probe");
        },
    );
}

/// AC-M5-06-8 (b): the replacement waits while a restic process of a run is still running.
#[test]
fn ac_m5_06_8_replacement_waits_for_running_restic() {
    run_in_isolated_process(
        "ac_m5_06_8_replacement_waits_for_running_restic",
        "KESTIC_M5_06_8_REPLACE_INNER",
        || {
            let dir = tempfile::tempdir().expect("dir");
            let (restic, marker, hold) = stand_in(dir.path());
            std::fs::write(&hold, b"").expect("hold");
            let run_dir = dir.path().to_path_buf();
            let run = thread::spawn(move || run_snapshots(&restic, &run_dir));
            wait_for_starts(&marker, 1);
            assert_eq!(ResticBinaryGate::global().readers(), 1);

            let (replaced, replaced_rx) = mpsc::channel();
            let replacer = thread::spawn(move || {
                let lease = ResticBinaryGate::global().replace_when_idle(&|| false);
                replaced.send(lease.is_some()).expect("send");
            });
            assert!(
                replaced_rx.recv_timeout(BLOCKED).is_err(),
                "the binary must not be replaced while restic runs"
            );
            std::fs::remove_file(&hold).expect("release");
            run.join().expect("run");
            assert_eq!(replaced_rx.recv_timeout(DONE), Ok(true));
            replacer.join().expect("replacer");
        },
    );
}

/// A repository password that is no UTF-8 cannot be redacted from restic's output: the run
/// fails before restic starts, so no restic is left running without its read lease.
#[test]
fn run_restic_with_unusable_secret_starts_nothing() {
    run_in_isolated_process(
        "run_restic_with_unusable_secret_starts_nothing",
        "KESTIC_M5_06_8_SECRET_INNER",
        || {
            let dir = tempfile::tempdir().expect("dir");
            let (restic, marker, _hold) = stand_in(dir.path());
            let dest = local_destination(dir.path());
            let store = InMemorySecretStore::default();
            store
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_bytes(vec![0xff, 0xfe]),
                )
                .expect("store secret");
            let mut spec = ResticCommandSpec::for_destination(
                &restic,
                "kestic",
                &dest,
                vec!["snapshots".to_string()],
            );
            spec.low_priority = false;
            let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
            let result = run_restic(&spec, &dest, Some(&store), &clock, None, &[], |_| {});
            // (a) the run fails
            assert!(result.is_err(), "a password that is no UTF-8 is refused");
            // quiet window: restic must not start at all, so there is no event to wait for
            thread::sleep(BLOCKED);
            // (b) restic never started
            assert_eq!(starts(&marker), 0);
            // (c) no read lease is left
            assert_eq!(ResticBinaryGate::global().readers(), 0);
        },
    );
}

/// A panic while restic's output is handled (in `on_event`) still stops restic: (a) the process
/// is gone afterwards and (b) no read lease of the gate is left.
#[test]
fn run_restic_stops_restic_when_the_output_handler_panics() {
    run_in_isolated_process(
        "run_restic_stops_restic_when_the_output_handler_panics",
        "KESTIC_M5_06_8_PANIC_INNER",
        || {
            let dir = tempfile::tempdir().expect("dir");
            let pid_file = dir.path().join("pid");
            let restic = dir.path().join("restic");
            write_executable(
                &restic,
                &format!(
                    "#!/bin/sh\necho $$ > '{pid}'\n\
                     echo '{{\"message_type\":\"status\",\"percent_done\":0.1}}'\nexec sleep 30\n",
                    pid = pid_file.display(),
                ),
            );
            let dest = local_destination(dir.path());
            let mut spec = ResticCommandSpec::for_destination(
                &restic,
                "kestic",
                &dest,
                vec!["backup".to_string()],
            );
            spec.low_priority = false;
            spec.password_command_override = Some("echo password".to_string());
            let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_restic(&spec, &dest, None, &clock, None, &[], |_| {
                    panic!("output handler fails")
                })
            }));
            assert!(outcome.is_err(), "precondition: the handler panicked");
            let pid = std::fs::read_to_string(&pid_file).expect("pid of restic");
            // (a)
            assert!(
                !Path::new(&format!("/proc/{}", pid.trim())).exists(),
                "restic {} still runs",
                pid.trim()
            );
            // (b)
            assert_eq!(ResticBinaryGate::global().readers(), 0);
        },
    );
}

// ---------------------------------------------------------------------------
// M1-S03 / M1-S15: JSON parser, exit classification, nice/ionice (fake restic)
// ---------------------------------------------------------------------------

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
                stats
                    .snapshot_id
                    .as_ref()
                    .map(kestic_core::model::SnapshotId::as_str),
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

// ---------------------------------------------------------------------------
// M1-S04: Provider checks (fake stand-ins)
// ---------------------------------------------------------------------------

#[test]
fn ac_m1_04_1_too_old_restic_mock_is_rejected_with_reason() {
    let dir = TempDir::new().expect("tempdir");
    let fake_restic = dir.path().join("restic");
    write_restic_0_16_4_stand_in(&fake_restic);

    let provider = ResticProvider::Custom { path: fake_restic };
    let err = resolve_and_check(&provider).expect_err("0.16.4 must be rejected");
    match err {
        ResticProviderError::TooOld {
            ref found,
            ref min_version,
            ..
        } => {
            assert_eq!(found, &Version::new(0, 16, 4));
            assert_eq!(min_version, "0.18.0");
        }
        other => panic!("expected TooOld, got {other:?}"),
    }
    assert!(err.to_string().contains("0.16.4"));
    assert!(err.to_string().contains("0.18.0"));
}

#[test]
fn ac_m1_04_3_invalid_custom_path_is_rejected() {
    let dir = TempDir::new().expect("tempdir");
    let missing = dir.path().join("does-not-exist");
    let err = resolve_and_check(&ResticProvider::Custom { path: missing })
        .expect_err("missing path must fail");
    assert!(matches!(err, ResticProviderError::InvalidCustomPath { .. }));

    let non_exec = dir.path().join("not-executable");
    fs::write(&non_exec, "#!/bin/sh\n").expect("write");
    let mut perms = fs::metadata(&non_exec).expect("meta").permissions();
    perms.set_mode(0o644);
    fs::set_permissions(&non_exec, perms).expect("chmod");

    let err = resolve_and_check(&ResticProvider::Custom { path: non_exec })
        .expect_err("non-executable path must fail");
    assert!(matches!(err, ResticProviderError::InvalidCustomPath { .. }));
}

/// AC-M1-04-4: missing system and app-managed restic reports `NotFound` with minimum version
/// 0.18.0 through `resolve_with` and `ResticSurvey::probe`.
#[test]
fn ac_m1_04_4_missing_system_restic_reports_not_found() {
    let dir = TempDir::new().expect("tempdir");
    let empty = ResticLocations::default();
    let expected = ResticProviderError::NotFound {
        min_version: MIN_RESTIC_VERSION.to_string(),
    };

    for (label, provider, locations) in [
        ("automatic + empty", ResticProvider::Automatic, &empty),
        ("system + empty", ResticProvider::System, &empty),
        ("app_managed + empty", ResticProvider::AppManaged, &empty),
    ] {
        let err = resolve_with(&provider, locations).expect_err(label);
        assert_eq!(err, expected, "{label}");
        let msg = err.to_string();
        assert!(msg.contains("restic not found"), "{label}: {msg}");
        assert!(msg.contains("0.18.0"), "{label}: {msg}");
    }

    let missing_app = ResticLocations {
        system: None,
        app_managed: Some(dir.path().join("missing-restic")),
    };
    for (label, provider) in [
        ("automatic + missing app_managed", ResticProvider::Automatic),
        (
            "app_managed + missing app_managed",
            ResticProvider::AppManaged,
        ),
    ] {
        let err = resolve_with(&provider, &missing_app).expect_err(label);
        assert_eq!(err, expected, "{label}");
        let msg = err.to_string();
        assert!(msg.contains("restic not found"), "{label}: {msg}");
        assert!(msg.contains("0.18.0"), "{label}: {msg}");
    }

    let survey_err = ResticSurvey::probe(&empty)
        .resolve(&ResticProvider::Automatic)
        .expect_err("survey automatic + empty");
    assert_eq!(survey_err, expected, "survey automatic + empty");
    let survey_msg = survey_err.to_string();
    assert!(survey_msg.contains("restic not found"), "{survey_msg}");
    assert!(survey_msg.contains("0.18.0"), "{survey_msg}");

    let survey_missing_err = ResticSurvey::probe(&missing_app)
        .resolve(&ResticProvider::Automatic)
        .expect_err("survey automatic + missing app_managed");
    assert_eq!(
        survey_missing_err, expected,
        "survey automatic + missing app_managed"
    );
    let survey_missing_msg = survey_missing_err.to_string();
    assert!(
        survey_missing_msg.contains("restic not found"),
        "{survey_missing_msg}"
    );
    assert!(
        survey_missing_msg.contains("0.18.0"),
        "{survey_missing_msg}"
    );
}

#[test]
fn ac_m1_04_5_json_failure_falls_back_to_text_and_unreadable_is_rejected() {
    assert_eq!(
        parse_version_text("restic 0.16.4 compiled with go1.22 on linux/amd64"),
        Some(Version::new(0, 16, 4))
    );
    assert_eq!(parse_version_text("gibberish without version"), None);

    let dir = TempDir::new().expect("tempdir");
    let unreadable = dir.path().join("broken-restic");
    let script = "#!/usr/bin/env sh\necho 'not a version'\nexit 0\n";
    write_executable(&unreadable, script);

    let err = check_binary_version(&unreadable).expect_err("unreadable version must fail");
    assert!(matches!(err, ResticProviderError::UnreadableVersion { .. }));
    assert!(
        err.to_string()
            .contains("unable to determine restic version")
    );
}

// ---------------------------------------------------------------------------
// M5-S07: Restic source resolution & config migration (fake stand-ins)
// ---------------------------------------------------------------------------

fn locations(system: Option<PathBuf>, app_managed: PathBuf) -> ResticLocations {
    ResticLocations {
        system,
        app_managed: Some(app_managed),
    }
}

fn version(v: &str) -> Version {
    Version::parse(v).expect("version")
}

/// AC-M5-07-1: «Automatic» with a system restic 0.18.1 and an app-managed 0.19.1 uses the
/// system one.
#[test]
fn ac_m5_07_1_automatic_uses_system_restic() {
    let dir = TempDir::new().expect("tempdir");
    let system = json_stand_in(&dir.path().join("bin/restic"), "0.18.1");
    let app = json_stand_in(&dir.path().join("data/kestic/restic"), "0.19.1");
    let locations = locations(Some(system.clone()), app);

    let resolved = resolve_with(&ResticProvider::Automatic, &locations).expect("resolved");
    // (a) the system restic is used
    assert_eq!(resolved.binary, system);
    assert_eq!(resolved.version, version("0.18.1"));
    // the survey the daemon reports resolves the same way
    let survey = ResticSurvey::probe(&locations);
    assert_eq!(
        survey.resolve(&ResticProvider::Automatic).expect("survey"),
        resolved
    );
}

/// AC-M5-07-2: «Automatic» with a system restic 0.16.4 and an app-managed 0.19.1 uses the
/// app-managed one; so it does without any system restic.
#[test]
fn ac_m5_07_2_automatic_falls_back_to_app_managed() {
    let dir = TempDir::new().expect("tempdir");
    let system = write_restic_0_16_4_stand_in(&dir.path().join("bin/restic"));
    let app = json_stand_in(&dir.path().join("data/kestic/restic"), "0.19.1");

    let too_old_system = locations(Some(system), app.clone());
    let resolved = resolve_with(&ResticProvider::Automatic, &too_old_system).expect("resolved");
    // (a) the app-managed restic is used
    assert_eq!(resolved.binary, app);
    assert_eq!(resolved.version, version("0.19.1"));
    let survey = ResticSurvey::probe(&too_old_system);
    assert_eq!(
        survey.resolve(&ResticProvider::Automatic).expect("survey"),
        resolved
    );

    let no_system = locations(None, app.clone());
    let resolved = resolve_with(&ResticProvider::Automatic, &no_system).expect("resolved");
    assert_eq!(resolved.binary, app);
}

/// AC-M5-07-6 (core): «System» chosen explicitly with a system restic 0.16.4 resolves to no
/// binary, even with a usable app-managed restic.
#[test]
fn ac_m5_07_6_explicit_system_too_old_blocks_runs() {
    let dir = TempDir::new().expect("tempdir");
    let system = write_restic_0_16_4_stand_in(&dir.path().join("bin/restic"));
    let app = json_stand_in(&dir.path().join("data/kestic/restic"), "0.19.1");
    let locations = locations(Some(system.clone()), app);

    let err = resolve_with(&ResticProvider::System, &locations).expect_err("too old");
    // (a) no binary: a run cannot start
    assert_eq!(
        err,
        ResticProviderError::TooOld {
            binary: system,
            found: version("0.16.4"),
            min_version: "0.18.0".to_string(),
        }
    );
    let survey = ResticSurvey::probe(&locations);
    assert!(survey.resolve(&ResticProvider::System).is_err());
}

/// AC-M5-07-7: a custom path that is no executable file, or restic older than 0.18.0, is
/// rejected with the reason; restic 0.18.0 is used.
#[test]
fn ac_m5_07_7_custom_path_rejected_or_used() {
    let dir = TempDir::new().expect("tempdir");
    let no_restic = ResticLocations::default();
    let custom = |path: &Path| {
        resolve_with(
            &ResticProvider::Custom {
                path: path.to_path_buf(),
            },
            &no_restic,
        )
    };
    let problem = |path: &Path| match custom(path) {
        Err(ResticProviderError::InvalidCustomPath { problem, .. }) => problem,
        other => panic!(
            "{}: expected an invalid path, got {other:?}",
            path.display()
        ),
    };

    // (a) missing file
    assert_eq!(
        problem(&dir.path().join("missing")),
        ResticPathProblem::NotFound
    );
    // (a) not executable
    let plain = dir.path().join("plain");
    fs::write(&plain, "#!/bin/sh\n").expect("write");
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).expect("chmod");
    assert_eq!(problem(&plain), ResticPathProblem::NotExecutable);
    // (a) a folder
    let folder = dir.path().join("folder");
    fs::create_dir(&folder).expect("mkdir");
    assert_eq!(problem(&folder), ResticPathProblem::NotAFile);
    // (a) a parent folder without access
    let locked = dir.path().join("locked");
    let hidden = json_stand_in(&locked.join("restic"), "0.18.0");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
    let denied = problem(&hidden);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("chmod back");
    assert_eq!(denied, ResticPathProblem::PermissionDenied);
    // (a) restic 0.17.1
    let old = json_stand_in(&dir.path().join("old/restic"), "0.17.1");
    match custom(&old) {
        Err(ResticProviderError::TooOld { found, .. }) => assert_eq!(found, version("0.17.1")),
        other => panic!("expected TooOld, got {other:?}"),
    }
    // the reason reaches the user as a text naming the path
    let text = ResticStatusCode::InvalidCustomPath
        .message(&ResticStatusParams {
            binary_path: Some("/opt/restic"),
            path_problem: Some(ResticPathProblem::NotExecutable),
            detail: Some("raw"),
            min_version: "0.18.0",
            ..ResticStatusParams::default()
        })
        .english();
    assert_eq!(
        text,
        "Custom restic path is invalid: /opt/restic cannot be started"
    );

    // (a) another program whose `version` prints a version is not restic
    let other = dir.path().join("other");
    write_executable(
        &other,
        "#!/bin/sh
if [ \"${2:-}\" = --json ]; then exit 129; fi
echo 'git version 2.53.0'
",
    );
    assert!(
        matches!(
            custom(&other),
            Err(ResticProviderError::UnreadableVersion { .. })
        ),
        "{:?}",
        custom(&other)
    );
    // (a) a relative path, which restic would look up in `PATH` instead
    assert_eq!(problem(Path::new("restic")), ResticPathProblem::Other);

    // (b) restic 0.18.0 is used
    let good = json_stand_in(&dir.path().join("good/restic"), "0.18.0");
    let resolved = custom(&good).expect("0.18.0 is accepted");
    assert_eq!(resolved.binary, good);
    assert_eq!(resolved.version, version("0.18.0"));
}

/// AC-M5-07-7 (a): a custom path to a program that never answers `version` is refused after the
/// probe's time limit, and the binary's lease is released.
#[test]
fn ac_m5_07_7_custom_path_that_never_answers_is_refused_in_time() {
    kestic_test_support::process::run_in_isolated_process(
        "ac_m5_07_7_custom_path_that_never_answers_is_refused_in_time",
        "KESTIC_M5_07_7_INNER",
        || {
            let dir = TempDir::new().expect("tempdir");
            let hanging = dir.path().join("hanging");
            write_executable(&hanging, "#!/bin/sh\nexec sleep 600\n");
            let started = std::time::Instant::now();
            let result = check_binary_version(&hanging);
            assert!(
                matches!(result, Err(ResticProviderError::UnreadableVersion { .. })),
                "{result:?}"
            );
            assert!(
                started.elapsed() < std::time::Duration::from_secs(15),
                "asked for {:?}",
                started.elapsed()
            );
            assert_eq!(ResticBinaryGate::global().readers(), 0, "lease released");
        },
    );
}

/// AC-M5-07-8: a stand-in like the real 0.16.4 (no `version --json`) is recognised as 0.16.4
/// from its text and reported as too old, not as an unreadable version.
#[test]
fn ac_m5_07_8_text_fallback_detects_016() {
    let dir = TempDir::new().expect("tempdir");
    let old = write_restic_0_16_4_stand_in(&dir.path().join("restic"));
    let provider = ResticProvider::Custom { path: old.clone() };

    let err = resolve_with(&provider, &ResticLocations::default()).expect_err("too old");
    match &err {
        ResticProviderError::TooOld {
            found, min_version, ..
        } => {
            // (a) 0.16.4 from the text
            assert_eq!(found, &version("0.16.4"));
            // (b) «too old, at least 0.18.0»
            assert_eq!(min_version, "0.18.0");
        }
        other => panic!("expected TooOld, got {other:?}"),
    }
    assert!(
        !matches!(
            check_binary_version(&old),
            Err(ResticProviderError::UnreadableVersion { .. })
        ),
        "no unreadable version"
    );
}

/// AC-M5-07-8 (a): a `version --json` answer that is no version message (another
/// `message_type`, or none) is not taken as the version; the text fallback reads it.
#[test]
fn ac_m5_07_8_text_fallback_without_version_message() {
    let dir = TempDir::new().expect("tempdir");
    for (label, json) in [
        (
            "other type",
            r#"{"message_type":"status","version":"0.99.0"}"#,
        ),
        ("no type", r#"{"version":"0.99.0"}"#),
    ] {
        let binary = dir.path().join(label.replace(' ', "-"));
        write_executable(
            &binary,
            &format!(
                "#!/bin/sh\n\
                 if [ \"${{1:-}}\" = version ] && [ \"${{2:-}}\" = --json ]; then\n\
                 echo '{json}'\n\
                 exit 0\n\
                 fi\n\
                 if [ \"${{1:-}}\" = version ]; then\n\
                 echo 'restic 0.18.1 compiled with go1.24.1 on linux/amd64'\n\
                 exit 0\n\
                 fi\n\
                 exit 2\n"
            ),
        );

        let resolved = check_binary_version(&binary).unwrap_or_else(|e| panic!("{label}: {e}"));
        // (a) the version from the text, not from the JSON answer
        assert_eq!(resolved.version, version("0.18.1"), "{label}");
    }
}

const CONFIG_V3: &str = r#"config_version = 3

[restic_provider]
kind = "system"
"#;

/// AC-M5-07-10: a version-3 config turns «System» into «Automatic», keeps a custom path, turns an
/// app-managed binary outside Kestic's own place into a custom path and is
/// written as version 4 only by the next save. Kestic's own place comes from `HOME` and
/// `XDG_DATA_HOME`, so the test runs in a temp home.
#[test]
fn ac_m5_07_10_migrates_config_3_to_4() {
    run_with_temp_home(
        "ac_m5_07_10_migrates_config_3_to_4",
        "KESTIC_M5_07_10_INNER",
        |_| migrates_config_3_to_4(),
    );
}

fn migrates_config_3_to_4() {
    // (a) system becomes automatic
    let migrated = parse_config_str(CONFIG_V3).expect("v3");
    assert_eq!(migrated.restic_provider, ResticProvider::Automatic);
    assert_eq!(migrated.config_version, 4);

    // (b) a custom path stays as it was
    let custom = parse_config_str(
        "config_version = 3\n\n[restic_provider]\nkind = \"custom\"\npath = \"/opt/restic/restic\"\n",
    )
    .expect("v3 custom");
    assert_eq!(
        custom.restic_provider,
        ResticProvider::Custom {
            path: PathBuf::from("/opt/restic/restic")
        }
    );

    // (c) the file stays as it is until the next save, which writes version 4
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("config.toml");
    fs::write(&path, CONFIG_V3).expect("write");
    let loaded = load_optional_config(&path).expect("load").expect("config");
    assert_eq!(fs::read_to_string(&path).expect("read"), CONFIG_V3);
    save_config(&path, &loaded).expect("save");
    let saved = fs::read_to_string(&path).expect("read");
    assert!(saved.contains("config_version = 4"), "{saved}");
    assert!(saved.contains("kind = \"automatic\""), "{saved}");

    // a version-4 «System» was chosen on purpose and stays
    let v4 = parse_config_str("config_version = 4\n\n[restic_provider]\nkind = \"system\"\n")
        .expect("v4");
    assert_eq!(v4.restic_provider, ResticProvider::System);
    // an app-managed source of version 3 still carried its path: Kestic's own place stays
    // app-managed, a binary elsewhere keeps running as a custom path
    let own = kestic_data_dir(
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("XDG_DATA_HOME").as_deref(),
    )
    .map(|dir| app_managed_binary(&dir))
    .expect("data dir");
    assert!(
        own.starts_with(std::env::var_os("KESTIC_TEST_ROOT").expect("temp home")),
        "{}",
        own.display()
    );
    let app = parse_config_str(&format!(
        "config_version = 3\n\n[restic_provider]\nkind = \"app_managed\"\npath = \"{}\"\n",
        own.display()
    ))
    .expect("v3 app-managed");
    assert_eq!(app.restic_provider, ResticProvider::AppManaged);
    let spelled = own
        .parent()
        .expect("data dir")
        .join("..")
        .join("kestic")
        .join(".")
        .join("restic");
    let app = parse_config_str(&format!(
        "config_version = 3\n\n[restic_provider]\nkind = \"app_managed\"\npath = \"{}\"\n",
        spelled.display()
    ))
    .expect("v3 app-managed spelled differently");
    assert_eq!(
        app.restic_provider,
        ResticProvider::AppManaged,
        "{}",
        spelled.display()
    );
    let elsewhere = parse_config_str(
        "config_version = 3\n\n[restic_provider]\nkind = \"app_managed\"\npath = \"/opt/kestic/restic\"\n",
    )
    .expect("v3 app-managed elsewhere");
    assert_eq!(
        elsewhere.restic_provider,
        ResticProvider::Custom {
            path: PathBuf::from("/opt/kestic/restic")
        }
    );
    // a new config starts with «Automatic» and checks for releases
    let fresh = AppConfig::default();
    assert_eq!(fresh.restic_provider, ResticProvider::Automatic);
    assert!(fresh.restic_release_check);
}

// ---------------------------------------------------------------------------
// M1-Q1: Isolated SSH/SFTP command construction (real production builder)
// ---------------------------------------------------------------------------

fn parse_sftp_args_tokens(options: &[String]) -> Vec<String> {
    assert_eq!(
        options.len(),
        2,
        "expected [\"-o\", \"\\\"sftp.args=...\\\"\"]"
    );
    assert_eq!(options[0], "-o");
    let inner = options[1]
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .expect("CSV-quoted -o value");
    let mut unquoted = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            assert_eq!(
                chars.next(),
                Some('"'),
                "unescaped quote inside CSV-quoted sftp.args value: {}",
                options[1]
            );
        }
        unquoted.push(ch);
    }
    let args = unquoted
        .strip_prefix("sftp.args=")
        .expect("sftp.args= prefix");
    shlex::split(args).expect("valid shell quoting in sftp.args")
}

fn assert_flag_value(tokens: &[String], flag: &str, value: &str, ctx: &str) {
    assert!(
        tokens.windows(2).any(|w| w[0] == flag && w[1] == value),
        "{ctx}: missing consecutive {flag} {value:?} in {tokens:?}"
    );
}

fn assert_strict_ssh_options(tokens: &[String], ctx: &str) {
    for strict in [
        "StrictHostKeyChecking=yes",
        "UpdateHostKeys=no",
        "BatchMode=yes",
        "ConnectTimeout=10",
    ] {
        assert_flag_value(tokens, "-o", strict, ctx);
    }
}

#[test]
fn ac_m1_q1_build_isolated_ssh_sftp_command_enforces_known_hosts_and_test_flags() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let xdg_data = dir.path().join("data");
    let ssh_config = dir.path().join("ssh_config");

    // (a) Production paths leave ssh with user config and enforce known_hosts + strict options.
    let prod_paths = KnownHostsPaths::from_vars(Some(home.as_os_str()), Some(xdg_data.as_os_str()))
        .expect("prod paths");
    assert_eq!(prod_paths.kestic, xdg_data.join("kestic/known_hosts"));
    assert_eq!(prod_paths.user, home.join(".ssh/known_hosts"));
    assert_eq!(prod_paths.ssh_config, None);

    let prod_tokens = parse_sftp_args_tokens(&restic_options_for(&prod_paths).expect("prod opts"));
    let prod_kh = format!(
        "UserKnownHostsFile=\"{}\" \"{}\"",
        prod_paths.kestic.display(),
        prod_paths.user.display()
    );
    assert_flag_value(&prod_tokens, "-o", &prod_kh, "(a)");
    assert_strict_ssh_options(&prod_tokens, "(a)");
    assert!(
        !prod_tokens.iter().any(|t| t == "-F"),
        "(a) production options must not include -F: {prod_tokens:?}"
    );
    assert!(
        !prod_tokens.iter().any(|t| t == "IdentitiesOnly=yes"),
        "(a) production options must not force IdentitiesOnly=yes: {prod_tokens:?}"
    );

    // (b) Isolated test paths add consecutive -F <cfg> and -o IdentitiesOnly=yes plus strict options.
    let test_paths = prod_paths.with_ssh_config(Some(&ssh_config));
    let test_tokens = parse_sftp_args_tokens(&restic_options_for(&test_paths).expect("test opts"));
    assert_flag_value(
        &test_tokens,
        "-F",
        ssh_config.to_string_lossy().as_ref(),
        "(b)",
    );
    assert_flag_value(&test_tokens, "-o", "IdentitiesOnly=yes", "(b)");
    assert_flag_value(&test_tokens, "-o", &prod_kh, "(b)");
    assert_strict_ssh_options(&test_tokens, "(b)");

    // (c) Paths containing spaces remain single tokens after CSV unescaping and shlex::split.
    let spaced_home = dir.path().join("my home");
    let spaced_data = dir.path().join("my data");
    let spaced_cfg = dir.path().join("my ssh config");
    let spaced_paths =
        KnownHostsPaths::from_vars(Some(spaced_home.as_os_str()), Some(spaced_data.as_os_str()))
            .expect("spaced paths")
            .with_ssh_config(Some(&spaced_cfg));
    let spaced_tokens =
        parse_sftp_args_tokens(&restic_options_for(&spaced_paths).expect("spaced opts"));
    let spaced_kh = format!(
        "UserKnownHostsFile=\"{}\" \"{}\"",
        spaced_paths.kestic.display(),
        spaced_paths.user.display()
    );
    assert_flag_value(&spaced_tokens, "-o", &spaced_kh, "(c)");
    assert_flag_value(
        &spaced_tokens,
        "-F",
        spaced_cfg.to_string_lossy().as_ref(),
        "(c)",
    );
    assert_flag_value(&spaced_tokens, "-o", "IdentitiesOnly=yes", "(c)");
    assert_strict_ssh_options(&spaced_tokens, "(c)");

    // (d) Unquotable paths and missing/empty/relative HOME fail closed.
    for bad_path in [
        Path::new("/tmp/o'brien/ssh_config"),
        Path::new("/tmp/a\"b/ssh_config"),
        Path::new("/tmp/a\\b/ssh_config"),
        Path::new("/tmp/a%hb/ssh_config"),
        Path::new("/tmp/a$HOME/ssh_config"),
        Path::new("/tmp/a\nb/ssh_config"),
    ] {
        let bad_cfg = spaced_paths.clone().with_ssh_config(Some(bad_path));
        assert!(
            matches!(
                restic_options_for(&bad_cfg),
                Err(KnownHostsPathError::Unquotable(_))
            ),
            "(d) expected Unquotable for ssh_config {bad_path:?}"
        );
        let bad_kestic = KnownHostsPaths {
            kestic: bad_path.to_path_buf(),
            ..spaced_paths.clone()
        };
        assert!(
            matches!(
                restic_options_for(&bad_kestic),
                Err(KnownHostsPathError::Unquotable(_))
            ),
            "(d) expected Unquotable for kestic path {bad_path:?}"
        );
        let bad_user = KnownHostsPaths {
            user: bad_path.to_path_buf(),
            ..spaced_paths.clone()
        };
        assert!(
            matches!(
                restic_options_for(&bad_user),
                Err(KnownHostsPathError::Unquotable(_))
            ),
            "(d) expected Unquotable for user path {bad_path:?}"
        );
    }

    for bad_home in [
        None,
        Some(std::ffi::OsStr::new("")),
        Some(std::ffi::OsStr::new("relative/home")),
    ] {
        assert_eq!(
            KnownHostsPaths::from_vars(bad_home, Some(xdg_data.as_os_str())),
            Err(KnownHostsPathError::NoHome),
            "(d) expected NoHome for HOME={bad_home:?}"
        );
    }
}
