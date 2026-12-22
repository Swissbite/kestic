// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    StreamLog, StreamingCallbacks, handle_stream_line, run_restic,
    run_restic_streaming_with_events, send_lines,
};
use crate::clock::FakeClock;
use crate::model::{Destination, DestinationKind};
use crate::restic::{ResticCommandSpec, ResticStreamEvent};
use std::sync::mpsc;
use time::macros::datetime;

#[test]
fn ac_m9_155_1_live_stderr_errors_arrive_while_stdout_is_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let hold_log = dir.path().join("hold-log");
    let hold_log_timed_out = dir.path().join("hold-log.timed_out");
    let hold_data = dir.path().join("hold-data");
    let hold_data_timed_out = dir.path().join("hold-data.timed_out");
    let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
    let dest = Destination::new(
        "local",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("dest");

    let script_path = dir.path().join("fake-restic.sh");
    let script = r#"#!/bin/sh
hold="$KESTIC_TEST_HOLD_FILE"
touch "$hold"
printf '%s\n' '{"message_type":"status","percent_done":0.1}'
printf '%s\n' 'plain stderr noise' >&2
printf '%s\n' '{"message_type":"error","error":{"message":"open /a: no such file"},"during":"restore","item":"/a"}' >&2
n=0
while [ -f "$hold" ] && [ "$n" -lt 100 ]; do
  sleep 0.05
  n=$((n + 1))
done
if [ -f "$hold" ]; then
  touch "$hold.timed_out"
fi
printf '%s\n' '{"message_type":"exit_error","code":1,"message":"Fatal: failed"}' >&2
printf '%s\n' 'SECRET_DATA_LINE'
"#;
    std::fs::write(&script_path, script).expect("write script");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755))
        .expect("chmod script");
    let spec = {
        let mut spec = ResticCommandSpec::for_destination(&script_path, "/bin/true", &dest, vec![]);
        spec.low_priority = false;
        spec.json_output = false;
        spec.password_command_override = Some("true".into());
        spec
    };
    let hold_log_str = hold_log.to_string_lossy().into_owned();
    let hold_data_str = hold_data.to_string_lossy().into_owned();

    use crate::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
    let secret_store = InMemorySecretStore::new();
    secret_store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret("SECRET_DATA_LINE"),
        )
        .expect("set secret");

    // (a) run_restic (StdoutSink::Log) delivers stderr error live before stdout closes.
    let mut log_errors = 0u64;
    let mut log_hold_removed_live = false;
    let log_res = run_restic(
        &spec,
        &dest,
        Some(&secret_store),
        &clock,
        None,
        &[("KESTIC_TEST_HOLD_FILE", &hold_log_str)],
        |ev| {
            if matches!(ev, ResticStreamEvent::Error(_)) {
                log_errors += 1;
                if hold_log.exists() && !hold_log_timed_out.exists() {
                    let _ = std::fs::remove_file(&hold_log);
                    log_hold_removed_live = true;
                }
            }
        },
    )
    .expect("run_restic");
    assert!(
        !hold_log_timed_out.exists(),
        "(a) fake script timed out before run_restic delivered stderr error"
    );
    assert!(
        log_hold_removed_live,
        "(a) run_restic must deliver stderr error while stdout is open"
    );
    assert_eq!(
        log_errors, 1,
        "(c) only JSON error lines increment error count for run_restic"
    );
    assert_eq!(log_res.errors.len(), 1);
    assert!(
        !log_res
            .log_lines
            .iter()
            .any(|l| l.contains("SECRET_DATA_LINE")),
        "(d) run_restic must redact secrets in log_lines: {:?}",
        log_res.log_lines
    );

    // (b) run_restic_streaming_with_events (StdoutSink::Data) delivers stderr error live before
    // stdout closes, (c) skips non-error/exit_error stderr, (d) keeps stdout unredacted/unlogged.
    let data_lines = std::cell::RefCell::new(Vec::new());
    let mut data_errors = 0u64;
    let mut data_hold_removed_live = false;
    let data_res = run_restic_streaming_with_events(
        &spec,
        &dest,
        Some(&secret_store),
        &clock,
        None,
        &[("KESTIC_TEST_HOLD_FILE", &hold_data_str)],
        StreamingCallbacks {
            on_line: &mut |line| data_lines.borrow_mut().push(line.to_string()),
            on_event: &mut |ev| {
                if matches!(ev, ResticStreamEvent::Error(_)) {
                    data_errors += 1;
                    assert!(
                        !data_lines.borrow().iter().any(|l| l == "SECRET_DATA_LINE"),
                        "(b) stderr error must arrive before post-hold stdout lines: {:?}",
                        data_lines.borrow()
                    );
                    if hold_data.exists() && !hold_data_timed_out.exists() {
                        let _ = std::fs::remove_file(&hold_data);
                        data_hold_removed_live = true;
                    }
                }
            },
        },
    )
    .expect("run_restic_streaming_with_events");
    let data_lines = data_lines.into_inner();
    assert!(
        !hold_data_timed_out.exists(),
        "(b) fake script timed out before streaming run delivered stderr error"
    );
    assert!(
        data_hold_removed_live,
        "(b) streaming run must deliver stderr error while stdout is open"
    );
    assert_eq!(
        data_errors, 1,
        "(c) only JSON error lines increment error count for streaming run"
    );
    assert_eq!(data_res.errors.len(), 1);
    assert!(
        data_lines.iter().any(|l| l == "SECRET_DATA_LINE"),
        "(d) stdout data line passed through unredacted: {data_lines:?}"
    );
    assert!(
        !data_res
            .log_lines
            .iter()
            .any(|l| l.contains("SECRET_DATA_LINE")),
        "(d) stdout data line must not be logged: {:?}",
        data_res.log_lines
    );
}

#[test]
fn send_lines_preserves_lines_after_non_utf8_bytes_and_strips_cr() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
    let (tx, rx) = mpsc::channel();
    let payload = b"prefix \xff invalid\r\n{\"message_type\":\"error\",\"error\":{\"message\":\"boom\"}}\n{\"message_type\":\"summary\",\"files_new\":1}\r\n";
    send_lines(&payload[..], true, &clock, &tx);
    drop(tx);
    let received: Vec<String> = rx.into_iter().map(|(_, _, line)| line).collect();
    assert_eq!(received.len(), 3, "all three lines must arrive");
    assert!(received[0].starts_with("prefix "), "first line lossy");
    assert_eq!(
        received[1],
        r#"{"message_type":"error","error":{"message":"boom"}}"#
    );
    assert_eq!(received[2], r#"{"message_type":"summary","files_new":1}"#);
}

#[test]
fn handle_stream_line_parses_json_before_redacting_json_keyword_secrets() {
    let secrets = ["summary", "error", "1", ":"];
    let mut log = StreamLog::default();
    let mut events = Vec::new();

    let summary_line = r#"{"message_type":"summary","files_new":2,"snapshot_id":"a1b2c3d4"}"#;
    let out_summary = handle_stream_line(summary_line, &secrets, true, &mut log, &mut |ev| {
        events.push(ev.clone());
    });
    assert!(
        log.stats.as_ref().is_some_and(|s| s.files_new == 2),
        "summary stats must be parsed even when secret matches JSON keys"
    );
    assert_eq!(
        log.stats.as_ref().and_then(|s| s.snapshot_id.as_ref()),
        None,
        "snapshot_id matching a secret is cleared rather than leaking or storing redacted text"
    );
    assert!(!out_summary.contains("summary"));
    assert!(!out_summary.contains("a1b2c3d4"));

    let error_line =
        r#"{"message_type":"error","error":{"message":"failed: error 1"},"item":"/tmp/error"}"#;
    let out_error = handle_stream_line(error_line, &secrets, false, &mut log, &mut |ev| {
        events.push(ev.clone());
    });
    assert_eq!(log.errors.len(), 1, "error must still be extracted");
    assert_eq!(log.errors[0].item.as_deref(), Some("/tmp/***REDACTED***"));
    assert!(!out_error.contains("error"));

    let exit_line = r#"{"message_type":"exit_error","code":1,"message":"Fatal: 1"}"#;
    let _ = handle_stream_line(exit_line, &secrets, false, &mut log, &mut |ev| {
        events.push(ev.clone());
    });
    assert_eq!(
        log.exit_error.as_deref(),
        Some("Fatal***REDACTED*** ***REDACTED***")
    );
    assert!(matches!(
        events.last(),
        Some(ResticStreamEvent::ExitError { code: Some(1), .. })
    ));
}
