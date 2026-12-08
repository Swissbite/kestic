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
