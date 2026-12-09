// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{go_json_escaped, json_escaped, quote_shell, redact_secrets};

/// A value `shlex` cannot quote (a NUL byte) is still quoted so that a `'` in it cannot end
/// the quotes in the shown command.
#[test]
fn quote_shell_escapes_quotes_when_shlex_refuses() {
    let quoted = quote_shell("x\u{0}';id;'");
    assert_eq!(quoted, "'x\u{0}'\\'';id;'\\'''");
}

#[test]
fn redact_secrets_handles_backspace_and_formfeed_in_both_go_and_rfc_json() {
    let secret = "pw\x08mid\x0cend";
    let go_line = r#"{"message":"bad pw\u0008mid\u000cend"}"#;
    let rfc_line = r#"{"message":"bad pw\bmid\fend"}"#;
    assert_eq!(
        redact_secrets(go_line, &[secret]),
        r#"{"message":"bad ***REDACTED***"}"#
    );
    assert_eq!(
        redact_secrets(rfc_line, &[secret]),
        r#"{"message":"bad ***REDACTED***"}"#
    );
    assert_eq!(json_escaped("a<b>&c\x08", true), r"a<b>&c\b");
    assert_eq!(
        json_escaped("a<b>&c\x08", false),
        r"a\u003cb\u003e\u0026c\u0008"
    );
    assert_eq!(
        redact_secrets(r#"{"message":"a<b>&c\b"}"#, &["a<b>&c\x08"]),
        r#"{"message":"***REDACTED***"}"#
    );
    assert_eq!(
        go_json_escaped("a<b>&c\x08"),
        r"a\u003cb\u003e\u0026c\u0008"
    );
}

/// AC-M7-425-2 (a), (c): `redact_secrets` catches single-quoted shell escapes, double-quoted
/// shell escapes, and Rust `Debug` formatting while leaving benign plain paths untouched.
#[test]
fn redact_secrets_covers_shell_and_debug_escapes() {
    let secret = kestic_test_support::password::strong_password();
    let single_quoted = quote_shell(&secret);
    let double_quoted = super::shell_double_quoted_escaped(&secret);
    let debug_escaped = format!("{secret:?}");
    let plain_path = "/volume1/NetBackup/test-ssh-backup";
    let line =
        format!("cmd={single_quoted} dq=\"{double_quoted}\" dbg={debug_escaped} path={plain_path}");
    let redacted = redact_secrets(&line, &[&secret]);
    kestic_test_support::password::assert_no_secret(&redacted, &secret, "shell and debug line");
    assert!(redacted.contains(plain_path), "plain path stays verbatim");

    let prefixed_secret = "-x_AbCdEf123456_'y z$w";
    let merged = quote_shell(&format!("err: {prefixed_secret}"));
    let redacted_merged = redact_secrets(&merged, &[prefixed_secret]);
    assert!(
        !redacted_merged.contains("AbCdEf123456"),
        "embedded shlex-quoted secret with apostrophe must be redacted: {redacted_merged}"
    );

    let json_shell_secret = "-a\"_ZyXwVu654321_\\$c";
    let json_shell_line = serde_json::json!({ "cmd": quote_shell(json_shell_secret) }).to_string();
    let redacted_json_shell = redact_secrets(&json_shell_line, &[json_shell_secret]);
    kestic_test_support::password::assert_no_secret(
        &redacted_json_shell,
        json_shell_secret,
        "json-escaped shell secret",
    );
}
