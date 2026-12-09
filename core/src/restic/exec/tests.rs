// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{StreamLog, handle_stream_line, send_lines};
use crate::clock::FakeClock;
use crate::restic::ResticStreamEvent;
use std::sync::mpsc;
use time::macros::datetime;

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
