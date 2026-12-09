// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::redact_diagnostic_text;
use crate::clock::{Clock, FakeClock};
use crate::diagnostics::tests::base_restic_info;
use crate::diagnostics::{
    DiagnosticBuildStamp, DiagnosticConfigSource, DiagnosticReportInput, JournalOutput,
    build_diagnostic_report, resolve_diagnostic_save_path,
};
use crate::restic::quote_shell;
use kestic_test_support::password::{
    assert_no_markerless_secret, assert_no_secret, strong_password,
};
use time::Duration;
use time::macros::datetime;

fn regression_report(
    journal_lines: Vec<String>,
    config: DiagnosticConfigSource,
    extra_secrets: &[&str],
) -> String {
    let clock = FakeClock::new(datetime!(2026-12-09 15:00:00 UTC));
    build_diagnostic_report(
        &DiagnosticReportInput {
            generated_at: clock.now_utc(),
            gui_build: None,
            daemon_build: DiagnosticBuildStamp {
                version: "0.7.0".to_string(),
                commit: "abcdef0".to_string(),
            },
            restic: base_restic_info(),
            secret_store_note: "unlocked".to_string(),
            journal_since: clock.now_utc() - Duration::days(7),
            journal: Ok(JournalOutput {
                lines: journal_lines,
                truncated: false,
            }),
            runs: Vec::new(),
            config,
        },
        extra_secrets,
    )
}

/// AC-M7-425-2, AC-M7-425-3: regression cases for UTF-8 backslash escapes in multiline TOML,
/// multiline chaining, internal unescaped quotes, JSON-escaped keys/values, `Authorization` forms,
/// and unreadable `config.toml` constructs.
#[test]
fn ac_m7_425_2_and_3_utf8_quote_json_and_config_redaction_regressions() {
    let raw_broken = [
        r#"password = """\ä""""#,
        r#"password = """\ä_SecUtf8Single_""""#,
        "password = \"\"\"\n\\ä\n_SecUtf8Multi_\n\"\"\"",
        "password = \"\"\"\nFirstMultiChain\n\"\"\", token = \"\"\"\nSecondMultiChain\n\"\"\"",
        r#"password = "pre"MidSecret123"post""#,
        r#""password" = "QuotedKeySec""#,
        r#"'value' = 'SingleQuotedValueSec'"#,
        "\"name\" = \"CUSTOM_SECRET_ENV\" # inline comment\n\"value\" = \"\"\"\nInlineMultilineSec\n\"\"\"",
        "env = { name = \"INLINE_TOKEN\", value = \"\"\"\nInlineTableMultiSec\n\"\"\" }",
        "[invalid",
    ]
    .join("\n");

    let parse_err_snippet = [
        r#"5 | value = "ParseErrInlineSecret""#,
        r#"{"err":"\"value\"=\"ParseErrQuotedKey\""}"#,
        "  |         ^^^^^^^^^^^^^^^^^^^^^^^^",
    ]
    .join("\n");

    let journal_lines = vec![
        r#"https://nas.local?token="QueryDqSecret""#.to_string(),
        "https://nas.local?token='QuerySqSecret'".to_string(),
        r#"{"url":"https://nas.local?token=\"QueryJsonSecret\""}"#.to_string(),
        r#"msg="AWS_SECRET_ACCESS_KEY='pa'\''ShellAssignSecret'""#.to_string(),
        r#"err="password=\"JsonEscAssignSecret\"""#.to_string(),
        r#"{"err":"\"password\" = \"JsonQuotedKeySecret\""}"#.to_string(),
        r#"{"msg":"password=\"My\\\"InnerEscSecret\""}"#.to_string(),
        r#"{"token":"UnstoredTok123","secret":true,"password":"UnstoredPw123","ok":true}"#
            .to_string(),
        r#"{"Authorization": 'pa'\''AuthSqSecret'}"#.to_string(),
        r#"{\"Authorization\":\"Bearer AuthJsonEscSecret\",\"ok\":true}"#.to_string(),
        r#"{"Authorization": Bearer AuthUnquotedSecret, "ok": true}"#.to_string(),
        r#"{"Authorization": ["Bearer AuthArraySecret"]}"#.to_string(),
        r#"Authorization = "Bearer AuthAssignSecret""#.to_string(),
    ];

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Unreadable {
            error: parse_err_snippet,
            raw_content: Some(raw_broken),
        },
        &[],
    );

    for leaked in [
        "SecUtf8Single",
        "SecUtf8Multi",
        "FirstMultiChain",
        "SecondMultiChain",
        "MidSecret123",
        "QuotedKeySec",
        "SingleQuotedValueSec",
        "InlineMultilineSec",
        "InlineTableMultiSec",
        "ParseErrInlineSecret",
        "ParseErrQuotedKey",
        "JsonQuotedKeySecret",
        "InnerEscSecret",
        "UnstoredTok123",
        "UnstoredPw123",
        "QueryDqSecret",
        "QuerySqSecret",
        "QueryJsonSecret",
        "ShellAssignSecret",
        "JsonEscAssignSecret",
        "AuthSqSecret",
        "AuthJsonEscSecret",
        "AuthUnquotedSecret",
        "AuthArraySecret",
        "AuthAssignSecret",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert!(
        report.contains(r#""secret":true"#),
        "AC-M7-425-2: bare JSON boolean values under secret-named keys must remain intact"
    );
    assert!(
        report.contains(r#",\"ok\":true"#),
        "AC-M7-425-2: trailing JSON-escaped keys after Authorization must remain intact"
    );
    assert!(
        report.contains(r#", "ok": true"#),
        "AC-M7-425-2: trailing JSON keys after unquoted Authorization must remain intact"
    );
}

/// AC-M7-425-2: regression cases for URL credential parsing edge cases (`<`, `@`-in-password,
/// pathless hosts, `[::1]:8000`, `@` in path filenames) and mixed-quote `shlex` forms.
#[test]
fn ac_m7_425_2_url_and_shlex_redaction_regressions() {
    let mixed_shlex_1 = "a!b\\c";
    let mixed_shlex_2 = "a\\b$c";
    let mixed_shlex_3 = "-'abc$def";
    let mixed_shlex_dollar = "-'a_Marker123456_b$c";

    let journal_lines = vec![
        "https://alice:1234 DigitSpaceSecret@nas.local/repo".to_string(),
        r#"https://alice:1234"DigitQuoteSecret"@nas.local/repo"#.to_string(),
        "https://alice:1234<DigitAngleSecret@nas.local".to_string(),
        "https://alice:1234/a<DigitSlashAngleSecret@nas.local/repo".to_string(),
        "https://alice:foo@bar _SpaceAtSecret_@nas.local/repo".to_string(),
        "https://alice:p1@p2/p3PathlessAtSecret@nas.local".to_string(),
        "https://alice:Sec1@bob/Sec2PathlessHostSecret@nas.local:8000".to_string(),
        "https://alice:UrlPassOne@nas.local/repo status=ok".to_string(),
        "https://nas.local/repo bob@example.org/docs".to_string(),
        "https://[::1]:8000/repo contact@example.org".to_string(),
        "smb://nas.local/share/user@file.txt".to_string(),
        "smb://nas.local/user@dir/file.txt".to_string(),
        "smb://nas.local:445/share/notes.txt".to_string(),
        "(https://alice:sec retParen@nas.local)".to_string(),
        "<https://alice:sec retAngle@nas.local>".to_string(),
        "url=https://alice:sec retComma@nas.local,mode=1".to_string(),
        "https://alice://SchemeInPassSecret@nas.local/repo".to_string(),
        "https://alice@corp:sec retAtUser@nas.local/repo".to_string(),
        "https://alice:-a@b/cAtBeforeSlashSecret@nas.local/repo".to_string(),
        format!(
            "shlex1: {}",
            quote_shell(&format!("err: {mixed_shlex_1} done"))
        ),
        format!("shlex2: {}", quote_shell(&format!("--arg={mixed_shlex_2}"))),
        format!("shlex3: {}", quote_shell(&format!("dir\\{mixed_shlex_3}"))),
        format!(
            "shlex4: {}",
            quote_shell(&format!("$DIR/{mixed_shlex_dollar}"))
        ),
    ];

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Missing,
        &[
            mixed_shlex_1,
            mixed_shlex_2,
            mixed_shlex_3,
            mixed_shlex_dollar,
        ],
    );

    for leaked in [
        "DigitSpaceSecret",
        "DigitQuoteSecret",
        "DigitAngleSecret",
        "DigitSlashAngleSecret",
        "_SpaceAtSecret_",
        "p3PathlessAtSecret",
        "Sec2PathlessHostSecret",
        "UrlPassOne",
        "retParen",
        "retAngle",
        "retComma",
        "SchemeInPassSecret",
        "retAtUser",
        "cAtBeforeSlashSecret",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert_no_markerless_secret(&report, mixed_shlex_1, "mixed shlex 1");
    assert_no_markerless_secret(&report, mixed_shlex_2, "mixed shlex 2");
    assert_no_markerless_secret(&report, mixed_shlex_3, "mixed shlex 3");
    assert_no_markerless_secret(&report, mixed_shlex_dollar, "mixed shlex dollar prefix");
    assert!(
        report.contains("https://alice:***REDACTED***@nas.local/repo status=ok"),
        "AC-M7-425-2: non-email tail after credentialed URL must remain intact:\n{report}"
    );
    assert!(
        report.contains("https://nas.local/repo bob@example.org/docs"),
        "AC-M7-425-2: path after passwordless URL must remain intact:\n{report}"
    );
    assert!(
        report.contains("https://[::1]:8000/repo contact@example.org"),
        "AC-M7-425-2: passwordless IPv6 host:port + email must remain intact"
    );
    assert!(
        report.contains("smb://nas.local/share/user@file.txt"),
        "AC-M7-425-2: passwordless URL filename containing @ must remain intact"
    );
    assert!(
        report.contains("smb://nas.local/user@dir/file.txt"),
        "AC-M7-425-2: passwordless URL subfolder containing @ must remain intact"
    );
    assert!(
        report.contains("smb://nas.local:445/share/notes.txt"),
        "AC-M7-425-2: port URL without @ must remain intact"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for `access_key_id` vs `recovery_kit_key_id`,
/// single/double quote boundary edge cases with trailing escapes/unterminated quotes, rclone
/// `:path` URLs, and digits+slash+space / embedded `@<host>/` URL passwords.
#[test]
fn ac_m7_425_2_access_key_id_quote_pair_and_nested_url_redaction() {
    let input = [
        "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE",
        "rclone::s3,access_key_id=AKIAIOSFODNN7EXAMPLE:bucket",
        r#"{"s3_access_key_id":"AKIAIOSFODNN7EXAMPLE"}"#,
        r#"recovery_kit_key_id = "4f2a9c0b12345678""#,
        r#"{"err":"token='FirstSec'\" password=' LEAKED_SQ_SECRET'"}"#,
        r#"{"token":"Sec1","password":" LEAKED_DQ_SECRET","note":"unterminated"#,
        "https://alice:1234/sec ret@nas.local/repo",
        "https://alice:pw@v1.0/Secret123@nas.local/repo",
        "https://alice:foo@bar/baz qux@nas.local/repo",
        "rclone::webdav,url=https://u:pw-Rc88@h.example.org:path",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "AKIAIOSFODNN7EXAMPLE",
        "FirstSec",
        "LEAKED_SQ_SECRET",
        "LEAKED_DQ_SECRET",
        "sec ret",
        "Secret123",
        "baz qux",
        "pw-Rc88",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains(r#"recovery_kit_key_id = "4f2a9c0b12345678""#),
        "AC-M7-425-2: key ID reference recovery_kit_key_id must stay intact:\n{redacted}"
    );
    assert!(
        redacted.contains("https://u:***REDACTED***@h.example.org:path"),
        "AC-M7-425-2: rclone :path URL must redact password and preserve :path:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for nested `@v1.0/` pathless/spaced URLs,
/// empty-username `/` URLs, `=` before quoted `:` fields, multiple inline TOML env entries,
/// `B2_APPLICATION_KEY_ID` / `secret_key_id`, IPv6 rclone `:path`, underscore hosts, and space boundaries.
#[test]
fn ac_m7_425_2_nested_url_empty_user_env_and_key_id_redaction() {
    let input = [
        "https://alice:pw@v1.0/Secret123@nas.local",
        "https://alice:pw@v1.0/Secret123@nas.local:8000",
        "https://alice:pw@v1.0/sec ret@nas.local/repo",
        "https://:Sec/ret123@nas.local/repo",
        r#"{"err":"msg=\"password\":\"LeakedColonEq\""}"#,
        r#"{"err":"msg=\"password\": \"LeakedColonSpace\""}"#,
        r#"env = [{ name = "REGION", value = "eu-central-1" }, { name = "AWS_SECRET_ACCESS_KEY", value = "LeakedInlineSec" }]"#,
        "B2_APPLICATION_KEY_ID=B2Sec123",
        "rclone::s3,secret_key_id=SecKey456:bucket",
        r#"recovery_kit_key_id = "4f2a9c0b12345678""#,
        "rclone::webdav,url=https://u:pw-Rc88@[::1]:path",
        "https://alice:pw@rest_server/repo",
        "https://alice:pw/sub@nas.local/repo status=ok",
        "https://nas.local/repo bob@example.org/docs",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "Secret123",
        "sec ret",
        "Sec/ret123",
        "LeakedColonEq",
        "LeakedColonSpace",
        "LeakedInlineSec",
        "B2Sec123",
        "SecKey456",
        "pw-Rc88",
        "alice:pw",
        "pw/sub",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains("eu-central-1"),
        "AC-M7-425-2: non-secret inline env value must stay intact:\n{redacted}"
    );
    assert!(
        redacted.contains(r#"recovery_kit_key_id = "4f2a9c0b12345678""#),
        "AC-M7-425-2: recovery_kit_key_id must stay intact:\n{redacted}"
    );
    assert!(
        redacted.contains("https://u:***REDACTED***@[::1]:path"),
        "AC-M7-425-2: IPv6 rclone :path URL must preserve @[::1]:path:\n{redacted}"
    );
    assert!(
        redacted.contains("https://alice:***REDACTED***@rest_server/repo"),
        "AC-M7-425-2: underscore hostname must be preserved after redaction:\n{redacted}"
    );
    assert!(
        redacted.contains("https://alice:***REDACTED***@nas.local/repo status=ok"),
        "AC-M7-425-2: trailing option after space must not be swallowed:\n{redacted}"
    );
    assert!(
        redacted.contains("https://nas.local/repo bob@example.org/docs"),
        "AC-M7-425-2: email after passwordless URL must not be swallowed:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for IPv6 rclone `:path` with `/` in password,
/// pathless digit-space URLs, JSON-escaped TOML multiline strings, array RHS values, escaped
/// `\n` before quoted keys, JSON `EnvVar` objects, and passwords containing whitespace + `://`.
#[test]
fn ac_m7_425_2_json_multiline_arrays_env_and_ipv6_rclone_redaction() {
    let journal_lines = vec![
        "rclone::webdav,url=https://u:pw/1@[::1]:path".to_string(),
        "rclone::webdav,url=https://u:pw/1@[::1]:path/sub".to_string(),
        "https://alice:1234/sec ret@nas.local".to_string(),
        "https://:1234/sec ret@nas.local:8000".to_string(),
        "https://alice:1234 DigitSpaceSecret@nas.local".to_string(),
        r#"{"err":"password = \"\"\"JsonMultilineSecret\"\"\"","ok":true}"#.to_string(),
        r#"{"err":"line 5\n\"password\"=\"LeakedNewlineEq\""}"#.to_string(),
        r#"{"err":"line 5\n\"password\":\"LeakedNewlineColon\""}"#.to_string(),
        r#"[{"name":"REGION","value":"eu-central-1"},{"name":"AWS_SECRET_ACCESS_KEY","secret":false,"value":"LeakedJsonEnv"}]"#.to_string(),
        "https://alice:foo bar://baz@nas.local/repo".to_string(),
    ];

    let raw_broken = [
        r#"password = ["ArraySecret1", "ArraySecret2"]"#,
        r#"value = ["ArrayEnvSecret"]"#,
        "[invalid",
    ]
    .join("\n");

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Unreadable {
            error: "array secret test".to_string(),
            raw_content: Some(raw_broken),
        },
        &[],
    );

    for leaked in [
        "pw/1",
        "sec ret",
        "DigitSpaceSecret",
        "JsonMultilineSecret",
        "ArraySecret1",
        "ArraySecret2",
        "ArrayEnvSecret",
        "LeakedNewlineEq",
        "LeakedNewlineColon",
        "LeakedJsonEnv",
        "foo",
        "baz",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert!(
        report.contains("https://u:***REDACTED***@[::1]:path\n")
            && report.contains("https://u:***REDACTED***@[::1]:path/sub"),
        "AC-M7-425-2: IPv6 rclone :path with / in password must preserve @[::1]:path:\n{report}"
    );
    assert!(
        report.contains(r#""ok":true"#),
        "AC-M7-425-2: JSON sibling after escaped multiline must stay intact:\n{report}"
    );
    assert!(
        report.contains(r#""value":"eu-central-1""#) && report.contains(r#""secret":false"#),
        "AC-M7-425-2: non-secret JSON EnvVar fields must stay intact:\n{report}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for option/multiline alignment, multi-line `[`
/// arrays, escaped delimiters (`\n`/`\uXXXX`/`:`), and JSON/TOML `EnvVar` secret flag order.
#[test]
fn ac_m7_425_2_multiline_arrays_escaped_delims_and_env_object_redaction() {
    let journal_lines = vec![
        r#"{"err":"msg: password=\"\"\"JsonMultilineSecret\"\"\"","ok":true}"#.to_string(),
        r#"msg: password="""Json" Secret""""#.to_string(),
        r#"msg: password=["ArrSec1", "ArrSec2"]"#.to_string(),
        r#"{"msg":"err\npw=EscapedNewlineSecret"}"#.to_string(),
        r#"{"msg":"err\nAuthorization: Bearer EscapedAuthSecret"}"#.to_string(),
        r#"log:"password"="ColonQuotedSecret""#.to_string(),
        r#"\u003c"password"="UnicodeBoundSecret""#.to_string(),
        r#"\u003cpw=UnicodeUnquotedSecret"#.to_string(),
        r#"[{"name":"CUSTOM_FIELD","secret":true,"value":"LeakedCustom"}]"#.to_string(),
        r#"[{"value":"LeakedFirst","name":"AWS_SECRET_ACCESS_KEY"}]"#.to_string(),
        r#"{"name":"AWS_SECRET_ACCESS_KEY"} value="LeakedMixed""#.to_string(),
        r#"[{"name":"AWS_SECRET_ACCESS_KEY","value":"Sec1"},{"name":"PUBLIC_REGION","value":"eu-central-1"}]"#.to_string(),
    ];

    let raw_broken = [
        "password = [\n  \"ArrLine1\",\n  [\"ArrLine2\"],\n]",
        "\"password\": [\n  \"JsonArr1\"\n]",
        "Authorization: [\n  \"Bearer AuthArr1\"\n]",
        "err\\nvalue=\"EscapedUnreadableSecret\"",
        "[[destinations.env]]\nname = \"CUSTOM_FIELD\"\nsecret = true\nvalue = \"LeakedTomlCustom\"",
        "[invalid",
    ]
    .join("\n");

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Unreadable {
            error: "multiline array & env object test".to_string(),
            raw_content: Some(raw_broken),
        },
        &[],
    );

    for leaked in [
        "JsonMultilineSecret",
        "Json\" Secret",
        "ArrSec1",
        "ArrSec2",
        "ArrLine1",
        "ArrLine2",
        "JsonArr1",
        "AuthArr1",
        "EscapedNewlineSecret",
        "EscapedAuthSecret",
        "ColonQuotedSecret",
        "UnicodeBoundSecret",
        "UnicodeUnquotedSecret",
        "EscapedUnreadableSecret",
        "LeakedCustom",
        "LeakedFirst",
        "LeakedMixed",
        "LeakedTomlCustom",
        "Sec1",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert!(
        report.contains(r#"","ok":true}"#),
        "AC-M7-425-2: trailing JSON keys after triple-quoted msg option must remain intact:\n{report}"
    );
    assert!(
        report.contains("eu-central-1"),
        "AC-M7-425-2: non-secret second EnvVar object value must stay intact:\n{report}"
    );
}

/// AC-M7-425-2: regression tests for scheme-in-space-password URLs, dotted-user numeric URL
/// passwords, digit-prefixed IPv6 rclone `:path`, and `@<domain>/sub/<sec>@<real_host>` URLs.
#[test]
fn ac_m7_425_2_url_dotted_user_scheme_ipv6_and_subdir_redaction() {
    let input = [
        "https://alice:foo https://bar@nas.local/repo",
        "https://alice.smith:1234/MySecret@nas.local/repo",
        "https://alice.smith:1234 Secret@nas.local",
        "https://host:1234 Secret@nas.local",
        "rclone::webdav,url=https://u:pw/1@[::1]:123dir/sub",
        "https://alice:pw@v1.a/sub/Secret123@nas.local",
        "https://alice:pw@v1.ab/sub/Secret123@nas.local",
        "https://[::1]:8000/repo contact@example.org",
        "smb://nas.local/share/user@file.txt",
        "smb://nas.local/user@dir/file.txt",
        "smb://nas.local:445/share/notes.txt",
        "rclone::webdav,url=https://u:pw-Rc88@h.example.org:path",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "alice:foo",
        "https://bar@",
        "MySecret",
        "1234/MySecret",
        "1234 Secret",
        "pw/1",
        "Secret123",
        "pw-Rc88",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: URL redaction must not leak {leaked}:\n{redacted}"
        );
    }
    for preserved in [
        "@[::1]:123dir/sub",
        "https://[::1]:8000/repo contact@example.org",
        "smb://nas.local/share/user@file.txt",
        "smb://nas.local/user@dir/file.txt",
        "smb://nas.local:445/share/notes.txt",
        "https://u:***REDACTED***@h.example.org:path",
    ] {
        assert!(
            redacted.contains(preserved),
            "AC-M7-425-2: non-secret URL form `{preserved}` must stay intact:\n{redacted}"
        );
    }
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for UTF-8 char boundaries in escaped delimiters,
/// unclosed/backslash-ended JSON-escaped triple quotes, multi-line TOML/JSON `EnvVar` field orders,
/// triple-quoted inner `]` inside bracket arrays, and `\b`/`\f` escape keys.
#[test]
fn ac_m7_425_2_utf8_delimiters_json_triple_quotes_and_multiline_env_redaction() {
    let pretty_json_env = [
        "[",
        "  {",
        r#"    "name": "PUBLIC_REGION","#,
        r#"    "value": "eu-central-1""#,
        "  },",
        "  {",
        r#"    "name": "AWS_SECRET_ACCESS_KEY","#,
        r#"    "value": "LeakedPrettyJson""#,
        "  },",
        "  {",
        r#"    "value": "LeakedPrettyJsonRev","#,
        r#"    "name": "AWS_SECRET_ACCESS_KEY""#,
        "  }",
        "]",
    ]
    .join("\n");

    let input = [
        r#"€abc"password"="NoPanicUtf8" €abcauthorization: Bearer NoPanicUtf8"#,
        "a🙂bAuthorization: Bearer NoPanicEmoji",
        r#""🙂a"password"="NoPanicEmojiKey""#,
        r#"€\u003c"password"="SecretUtf8Json" €\nAuthorization: Bearer SecretUtf8Auth"#,
        r#"a🙂\nAuthorization: Bearer SecretEmojiAuth"#,
        r#""🙂\t"password"="SecretEmojiKey""#,
        r#"{"err":"password=\"\"\"UnclosedJsonTripleSecret"}"#,
        r#"{"err":"password=\"\"\"EscapedBackslashSecret\\\\\"\"\"","ok":true}"#,
        r#"{"err":"password=\"\"\"InnerQuote\\\"\"\"StillSecret\"\"\"","ok":true}"#,
        "[[destinations.kind.env]]\nsecret = true\nname = \"CUSTOM_FIELD\"\nvalue = \"LeakedTomlSecretFirst\"",
        "[[destinations.kind.env]]\nvalue = \"LeakedTomlValueFirst\"\nname = \"AWS_SECRET_ACCESS_KEY\"",
        &pretty_json_env,
        "password = [\n  \"\"\"\n  SecretLine1 ]\n  LeakedArrayMultilineSecret\n  \"\"\"\n]",
        r#"{"err":"msg\bpw=BackspaceSecret"}"#,
        r#"{"err":"msg\fpw=FormfeedSecret"}"#,
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "SecretUtf8Json",
        "SecretUtf8Auth",
        "SecretEmojiAuth",
        "SecretEmojiKey",
        "UnclosedJsonTripleSecret",
        "EscapedBackslashSecret",
        "StillSecret",
        "LeakedTomlSecretFirst",
        "LeakedTomlValueFirst",
        "LeakedPrettyJson",
        "LeakedPrettyJsonRev",
        "SecretLine1",
        "LeakedArrayMultilineSecret",
        "BackspaceSecret",
        "FormfeedSecret",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains(r#"","ok":true}"#),
        "AC-M7-425-2: JSON trailing object field after escaped triple quotes must remain intact:\n{redacted}"
    );
    assert!(
        redacted.contains(r#""value": "eu-central-1""#),
        "AC-M7-425-2: non-secret pretty JSON EnvVar value must remain intact:\n{redacted}"
    );
}

/// AC-M7-425-2: regression tests for fail-closed URL query/fragment/dotted-user/later-host forms
/// and unquoted option/doubled-quote boundaries.
#[test]
fn ac_m7_425_2_fail_closed_url_and_option_quote_boundary_redaction() {
    let input = [
        "https://alice:SecretPw99@nas.local?q=1/2",
        "https://alice.smith:1234/MySecret@nas/repo",
        "https://alice:1234 https://SecretPw@nas.local/repo",
        "https://alice:pw@a.bc/d Secret123@nas.local/repo",
        "https://alice:pw@a.bc Secret123@nas.local",
        "https://nas.local?token=abc\"LeakTailQuery",
        "rclone::sftp,pass=abc'LeakTailSq:/srv",
        r#"rclone::sftp,pass="abc"" LeakTailDoubled":/srv"#,
        r#"password = "pre" LeakTailLaterQuote"post", host = "nas.local""#,
        r#"{"url":"https://nas.local?token=QueryValidJsonSecret","ok":true}"#,
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "SecretPw99",
        "MySecret",
        "SecretPw",
        "Secret123",
        "LeakTailQuery",
        "LeakTailSq",
        "LeakTailDoubled",
        "LeakTailLaterQuote",
        "QueryValidJsonSecret",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains(r#"host = "nas.local""#),
        "AC-M7-425-2: sibling quoted assignment after broken quote must remain intact:\n{redacted}"
    );
    assert!(
        redacted.contains(r#"","ok":true}"#),
        "AC-M7-425-2: JSON wrapper after query secret must remain intact:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3, AC-M7-425-4: regression tests for JSON-escaped URL endings, trailing
/// host colons, `@`-containing usernames with digit-slash passwords, encoded rclone `:path`,
/// multi-line JSON/TOML `EnvVar` brace/quote boundaries, unquoted colon secret fields, and
/// JSON-escaped shell-quoted secrets.
#[test]
fn ac_m7_425_2_and_4_escaped_url_rclone_colon_header_and_multiline_brace_redaction() {
    let multiline_json_closing_brace = concat!(
        "[\n  {\n    \"name\": \"PUBLIC_VAR\",\n    \"value\": \"eu-central-1\"\n  },\n",
        "  {\n    \"value\": \"LeakedClosingBraceSecret\",\n",
        "    \"name\": \"AWS_SECRET_ACCESS_KEY\" }\n]\n",
        "{\n  \"env\": { \"value\": \"LeakedKeyBraceSecret\",\n",
        "    \"name\": \"AWS_SECRET_ACCESS_KEY\"\n  }\n}"
    );
    let multiline_toml_env = concat!(
        "env = [\n  { value = \"LeakedInlineTomlSecret\",\n",
        "    name = \"AWS_SECRET_ACCESS_KEY\" }\n]\n",
        "[[destinations.kind.env]]\nvalue = \"\"\"\n{\n",
        "  \"k\": \"LeakedTomlMultilineEnv\"\n}\n\"\"\"\nname = \"AWS_SECRET_ACCESS_KEY\""
    );
    let shell_json_secret = "-a\"_AbCdEf123456_\\$c";
    let json_shell_line = serde_json::json!({ "cmd": quote_shell(shell_json_secret) }).to_string();

    let input = [
        r#"{"err":"Get \"https://alice:SecretPass99@nas.local\""}"#,
        r#"{"err":"https://alice:SecretPass99@nas.local\nEOF"}"#,
        "connecting to https://alice:SecretPass99@nas.local: connection refused",
        "https://alice:SecretPass99@[::1]: refused",
        "rclone::webdav,url=https://u:SecretPass99@nas.local:/sub",
        "https://alice@corp:1234/SecretPw99@nas.local/repo",
        "rclone::webdav,url=https://u:pw/1@nas.local:my%20path",
        multiline_json_closing_brace,
        multiline_toml_env,
        "X-Auth-Token: SecTok123",
        "X-Auth-Token: Bearer SecBearer456",
        "password: \"YamlSec456\"",
        "Secret store: unlocked",
        &json_shell_line,
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[shell_json_secret]);
    for leaked in [
        "SecretPass99",
        "SecretPw99",
        "pw/1",
        "LeakedClosingBraceSecret",
        "LeakedKeyBraceSecret",
        "LeakedInlineTomlSecret",
        "LeakedTomlMultilineEnv",
        "SecTok123",
        "SecBearer456",
        "YamlSec456",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert_no_secret(&redacted, shell_json_secret, "json-escaped shell secret");
    assert!(
        redacted.contains(r#""value": "eu-central-1""#),
        "AC-M7-425-2: non-secret EnvVar object value must remain intact:\n{redacted}"
    );
    assert!(
        redacted.contains("Secret store: unlocked"),
        "AC-M7-425-2: harmless report label with colon must remain intact:\n{redacted}"
    );
    assert!(
        redacted.contains("https://alice:***REDACTED***@nas.local: connection refused"),
        "AC-M7-425-2: trailing colon outside URL must remain after redaction:\n{redacted}"
    );

    let file_err =
        resolve_diagnostic_save_path("file:/alice@corp:1234/SecretPw99@nas.local/diag.txt")
            .expect_err("file:/ URL with @-user and digit/slash secret rejected");
    assert!(
        !file_err.0.contains("SecretPw99"),
        "AC-M7-425-4: file:/ save error must not leak password: {}",
        file_err.0
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for non-ASCII URL punctuation/apostrophe usernames,
/// triple-quoted TOML env names, quoted/escaped JSON `EnvVar` objects, unquoted colon values, TOML
/// section headers with comments, `# ]` inside bracket arrays, and comma-separated quoted halves.
#[test]
fn ac_m7_425_2_and_3_punctuation_url_toml_comment_bracket_and_colon_redaction() {
    let input = [
        "«https://alice:SecretPass99@nas.local»",
        "“https://alice:SecretPass99@nas.local”",
        "https://alice:SecretPass99@nas.local!",
        "https://o'malley:SecretPass99@nas.local/repo",
        "[[destinations.kind.env]]\nname = \"\"\"AWS_SECRET_ACCESS_KEY\"\"\"\nvalue = \"LeakedTripleDqName\"",
        "[[destinations.kind.env]]\nname = '''AWS_SECRET_ACCESS_KEY'''\nvalue = \"LeakedTripleSqName\"",
        r#"err="{\"value\":\"LeakedQuotedJsonEnv\",\"name\":\"AWS_SECRET_ACCESS_KEY\"}""#,
        r#"err='{"value":"LeakedSingleQuotedEnv","secret":true}'"#,
        r#"{"password": UnquotedJsonSec99} {"err":"\"token\": UnquotedTok99"}"#,
        "password:ColonNoSpaceSec99 X-Auth-Token:HeaderNoSpaceTok99",
        "[[destinations.kind.env]] # token\nvalue = \"LeakedCommentSectionSecret\"\n\nname = \"API_TOKEN\"",
        "[[destinations.kind.env]]\nsecret = true\nvalue = [\n  # ]\n  \"LeakedAfterCommentBracket\"\n]",
        "password = \"a\", \"b_LeakedDq\"",
        "rclone::sftp,pass='a','b_LeakedSq':/srv",
        "password = 'a','b_LeakedSq2'",
        r#"{"secret":true,"password":"UnquotedSafeCheck","host":"nas.local"}"#,
        "Secret store: unlocked",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "SecretPass99",
        "LeakedTripleDqName",
        "LeakedTripleSqName",
        "LeakedQuotedJsonEnv",
        "LeakedSingleQuotedEnv",
        "UnquotedJsonSec99",
        "UnquotedTok99",
        "ColonNoSpaceSec99",
        "HeaderNoSpaceTok99",
        "LeakedCommentSectionSecret",
        "LeakedAfterCommentBracket",
        "b_LeakedDq",
        "b_LeakedSq",
        "b_LeakedSq2",
        "UnquotedSafeCheck",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    for preserved in [
        r#""secret":true"#,
        r#""host":"nas.local""#,
        "Secret store: unlocked",
        "https://o'malley:***REDACTED***@nas.local/repo",
        "rclone::sftp,pass=***REDACTED***",
    ] {
        assert!(
            redacted.contains(preserved),
            "AC-M7-425-2: expected intact output containing `{preserved}`:\n{redacted}"
        );
    }
}

/// AC-M7-425-2: URL passwords with non-ASCII IDN hostnames and IPv6 zone IDs are redacted.
#[test]
fn ac_m7_425_2_idn_and_ipv6_zone_url_passwords_redacted() {
    let input = [
        "https://alice:SecretPw99@büro.local/repo",
        "https://alice:SecretPw99@münchen.local:8443/repo",
        "https://alice:SecretPw99@[fe80::1%eth0]/repo",
        "https://alice:SecretPw99@[fe80::1%25eth0]:8080/repo",
        "https://büro.local/public",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    assert!(
        !redacted.contains("SecretPw99"),
        "AC-M7-425-2: IDN or IPv6-zone URL password leaked:\n{redacted}"
    );
    for expected in [
        "https://alice:***REDACTED***@büro.local/repo",
        "https://alice:***REDACTED***@münchen.local:8443/repo",
        "https://alice:***REDACTED***@[fe80::1%eth0]/repo",
        "https://alice:***REDACTED***@[fe80::1%25eth0]:8080/repo",
        "https://büro.local/public",
    ] {
        assert!(
            redacted.contains(expected),
            "AC-M7-425-2: expected `{expected}` in:\n{redacted}"
        );
    }
}

/// AC-M7-425-2: doubled inner quotes with space-quoted even tails and comma-separated rclone
/// relative paths redact completely without misclassifying relative remote paths as JSON keys.
#[test]
fn ac_m7_425_2_doubled_quote_even_tail_and_rclone_relative_path_redacted() {
    let input = [
        "password = \"abc\"\" \"SecretTail\"\"",
        "rclone::sftp,pass='abc'' 'Secret' 'Tail':/srv",
        "rclone::sftp,pass='a','b_LeakedSq':backups",
        "rclone::sftp,pass=\"a\",\"b_LeakedDq\":backups",
        r#"{"pass":"a_JsonSec","user":"bob","ok":true,"n":42}"#,
        "rclone::sftp,pass=\"abc_RcloneSec\":/srv backup \"/home/user\"",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "SecretTail",
        "Secret",
        "Tail",
        "b_LeakedSq",
        "b_LeakedDq",
        "a_JsonSec",
        "abc_RcloneSec",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: option redaction leaked `{leaked}`:\n{redacted}"
        );
    }
    for preserved in [
        r#""user":"bob""#,
        r#""ok":true"#,
        r#""n":42"#,
        "backup \"/home/user\"",
    ] {
        assert!(
            redacted.contains(preserved),
            "AC-M7-425-2: expected intact non-secret field `{preserved}`:\n{redacted}"
        );
    }
}

/// AC-M7-425-2, AC-M7-425-3: TOML dotted quoted keys, nested `[...]` array lines inside
/// `[[destinations.kind.env]]`, and multi-line triple-quoted `name = ...` values redact secrets.
#[test]
fn ac_m7_425_2_toml_dotted_quoted_key_nested_array_and_multiline_name_redacted() {
    let input = [
        "destinations.\"password\" = \"LeakedDottedQuotedSec\"",
        "destinations.'password' = 'LeakedDottedSqSec'",
        "[[destinations.kind.env]]\nvalue = [\n  [\"LeakedNestedArraySecret\"]\n]\nname = \"AWS_SECRET_ACCESS_KEY\"",
        "[[destinations.kind.env]]\nvalue = \"LeakedBeforeArray\"\ntags = [\n  [\"x\"]\n]\nname = \"AWS_SECRET_ACCESS_KEY\"",
        "[[destinations.kind.env]]\nvalue = \"LeakedMultiLineBasic\"\nname = \"\"\"\nAWS_SECRET_ACCESS_KEY\n\"\"\"",
        "[[destinations.kind.env]]\nvalue = \"LeakedMultiLineLiteral\"\nname = '''\nAWS_SECRET_ACCESS_KEY\n'''",
        "[[destinations.kind.env]]\nvalue = \"visible_public\"\nname = \"\"\"\nPUBLIC_VAR\n\"\"\"",
    ]
    .join("\n\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "LeakedDottedQuotedSec",
        "LeakedDottedSqSec",
        "LeakedNestedArraySecret",
        "LeakedBeforeArray",
        "LeakedMultiLineBasic",
        "LeakedMultiLineLiteral",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: TOML redaction leaked `{leaked}`:\n{redacted}"
        );
    }
    assert!(
        redacted.contains("visible_public"),
        "AC-M7-425-2: non-secret multiline env value must stay intact:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: braced JSON prefixes before quoted TOML `EnvVar` logs and multiple
/// inline `[[destinations.kind.env]]` entries on one line redact secret entries without erasing
/// neighboring non-secret entries.
#[test]
fn ac_m7_425_2_braced_prefix_and_multi_entry_escaped_toml_redacted() {
    let input = [
        r#"{"ts":"2026-12-09"} msg="[[destinations.kind.env]]\nvalue = \"LeakedBracePrefix\"\nname = \"AWS_SECRET_ACCESS_KEY\"""#,
        r#"err="[[destinations.kind.env]]\nvalue = \"LeakedMultiEntry\"\nname = \"AWS_SECRET_ACCESS_KEY\"\n[[destinations.kind.env]]\nname = \"PUBLIC_VAR\"\nvalue = \"visible_multi_ok\"""#,
        r#"err="[[destinations.kind.env]]\nname = \"PUBLIC_VAR\"\nvalue = \"visible_first_ok\"\n[[destinations.kind.env]]\nvalue = \"LeakedSecond\"\nname = \"AWS_SECRET_ACCESS_KEY\"""#,
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in ["LeakedBracePrefix", "LeakedMultiEntry", "LeakedSecond"] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: braced/multi-entry TOML log leaked `{leaked}`:\n{redacted}"
        );
    }
    for preserved in ["2026-12-09", "visible_multi_ok", "visible_first_ok"] {
        assert!(
            redacted.contains(preserved),
            "AC-M7-425-2: expected intact non-secret token `{preserved}`:\n{redacted}"
        );
    }
}

/// AC-M7-425-2: markerless recovery passphrases after JSON/TOML escape sequences are redacted.
#[test]
fn ac_m7_425_2_recovery_passphrase_after_escaped_delimiters_redacted() {
    let phrase = "2345-abcd-efgh-jkmn-pqrs-tuvw-xyz2";
    let input = [
        format!(r#"{{"msg":"failed:\n{phrase}\n"}}"#),
        format!(r#"{{"msg":"tab:\t{phrase}\t"}}"#),
        format!(r#"{{"msg":"cr:\r{phrase}\r"}}"#),
        format!(r#"{{"msg":"uni:\u0020{phrase}\u0020"}}"#),
        format!(r#"{{"msg":"hex:\x20{phrase}\x20"}}"#),
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    assert!(
        !redacted.contains(phrase),
        "AC-M7-425-2: recovery passphrase leaked after escaped delimiter:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: escaped delimiters before `secret = true` strip to `secret` so
/// non-keyword `[[destinations.kind.env]]` values redact cleanly.
#[test]
fn ac_m7_425_2_escaped_newline_before_secret_flag_redacts_env_value() {
    for esc in ["\\n", "\\r", "\\t", "\\b", "\\f", "\\x0a", "\\0"] {
        let input = format!(
            "{{\"err\":\"[[destinations.kind.env]]{esc}name = \\\"CUSTOM_FIELD\\\"{esc}secret = true{esc}value = \\\"LeakedNonKeyword99\\\"\"}}"
        );
        let redacted = redact_diagnostic_text(&input, &[]);
        assert!(
            !redacted.contains("LeakedNonKeyword99"),
            "AC-M7-425-2: non-keyword env value leaked after `{esc}secret = true`:\n{redacted}"
        );
        assert!(
            redacted.contains("secret = true"),
            "AC-M7-425-2: expected intact `secret = true` flag after `{esc}`:\n{redacted}"
        );
    }
}

/// AC-M7-425-2, AC-M7-425-3: multi-segment `quote_shell` values redact completely without splitting
/// at intermediate shell quote transitions, while nested outer quotes and JSON remain intact.
#[test]
fn ac_m7_425_2_shlex_multisegment_option_and_assignment_redacts_completely() {
    let deterministic_samples = [
        "pw1'$b\":mid\"SecretTail99\"y",
        "a\"'SecretTail99",
        "'\"'SecretTail99",
        "a' ,b\"SecretTail99'd",
        "abc'\"d'e:SecretTail99'g\"",
        "a'b\"c:d,e;f$g\\hSecretTail99",
    ];
    for pw in deterministic_samples {
        let sq = quote_shell(pw);
        for line in [
            format!("cmd: -o sftp.pass={sq}"),
            format!("rclone::sftp,pass={sq}:/srv"),
            format!("password = {sq}"),
        ] {
            let redacted = redact_diagnostic_text(&line, &[]);
            assert!(
                !redacted.contains("SecretTail99"),
                "AC-M7-425-2: multi-segment shell quote leaked tail for `{line}`:\n{redacted}"
            );
        }
    }

    for _ in 0..200 {
        let pw = strong_password();
        let sq = quote_shell(&pw);
        for line in [
            format!("cmd: -o sftp.pass={sq}"),
            format!("rclone::sftp,pass={sq}:/srv"),
            format!("password = {sq}"),
        ] {
            let redacted = redact_diagnostic_text(&line, &[]);
            assert_no_markerless_secret(&redacted, &pw, "multi-segment quote_shell probe");
        }
    }

    let preserved = redact_diagnostic_text(
        concat!(
            "{\"msg\": \"pass='abc_JsonSq'\", \"user\": \"bob\"}\n",
            "sh -c \"pass='abc_ShSq'\"\n",
            "sh -c 'pass=\"abc_ShDq\"'"
        ),
        &[],
    );
    for secret in ["abc_JsonSq", "abc_ShSq", "abc_ShDq"] {
        assert!(
            !preserved.contains(secret),
            "AC-M7-425-2: embedded secret leaked:\n{preserved}"
        );
    }
    assert!(
        preserved.contains(r#""user": "bob""#),
        "AC-M7-425-2: neighboring JSON field damaged:\n{preserved}"
    );
}

/// AC-M7-425-2, AC-M7-425-1: passwordless `host:port` URLs do not swallow subsequent `@` paths or
/// email addresses on the same line, while real passwords before `@host:port` still redact.
#[test]
fn ac_m7_425_2_passwordless_port_url_preserves_later_at_path() {
    for safe in [
        "cmd: /usr/bin/restic -r rest:https://nas.local:8000/repo backup /home/alice/backup@2026",
        "cmd: /usr/bin/restic -r rest:https://nas.local:8000 backup /home/alice/backup@2026",
        "[\"https://nas.local:8000/repo\",\"/home/alice/backup@2026\"]",
    ] {
        let redacted = redact_diagnostic_text(safe, &[]);
        assert_eq!(
            redacted, safe,
            "AC-M7-425-2: passwordless port URL must not corrupt trailing `@` path"
        );
    }

    let with_pw = "cmd: /usr/bin/restic -r rest:https://alice:SecretPw99@nas.local:8000/repo backup /home/alice/backup@2026";
    let redacted = redact_diagnostic_text(with_pw, &[]);
    assert!(
        !redacted.contains("SecretPw99"),
        "AC-M7-425-2: URL password must be redacted:\n{redacted}"
    );
    assert!(
        redacted.contains(
            "https://alice:***REDACTED***@nas.local:8000/repo backup /home/alice/backup@2026"
        ),
        "AC-M7-425-2: expected intact repo host and backup path:\n{redacted}"
    );
}

/// AC-M7-425-2: numeric-prefix URL passwords followed by quote-comma, space-slash, or multi-word
/// space segments fail closed and redact instead of colliding with `host:port`.
#[test]
fn ac_m7_425_2_numeric_prefix_url_passwords_with_arg_gap_chars_redact() {
    for raw in [
        "err https://alice:1234\"a,b\"@nas.local/repo",
        "err https://alice:1234\",b\"@nas.local/repo",
        "err https://alice:1234 /Secret99@nas.local/repo",
        "err https://alice:1234 foo Secret99@nas.local/repo",
    ] {
        let redacted = redact_diagnostic_text(raw, &[]);
        assert!(
            !redacted.contains("1234") && !redacted.contains("Secret99"),
            "AC-M7-425-2: numeric-prefix URL password leaked in: {redacted}"
        );
    }
}

/// AC-M7-425-2, AC-M7-425-3: unquoted secret assignments and whole-quoted `-o 'key=val'` options
/// redact full tails (including `strong_password()` probes and unreadable config) while leaving
/// trailing delimiters and neighboring JSON fields intact.
#[test]
fn ac_m7_425_2_and_3_unquoted_assignment_and_quoted_whole_option_redact_tails() {
    for _ in 0..200 {
        let pw = strong_password();
        let line = format!("password = {pw}");
        let out = redact_diagnostic_text(&line, &[]);
        assert_no_secret(&out, &pw, "unquoted strong_password assignment");
        assert_no_markerless_secret(&out, &pw, "unquoted strong_password assignment");
    }

    for (raw, leaked, preserved) in [
        (
            "password = bare'SecretTail99",
            "SecretTail99",
            "password = ",
        ),
        (
            "password = bare,SecretTail99",
            "SecretTail99",
            "password = ",
        ),
        ("token: bare'SecretTail99", "SecretTail99", "token:"),
        (
            r#"{"err":"password = bare'SecretTail99","ok":true}"#,
            "SecretTail99",
            r#""ok":true"#,
        ),
        (
            "cmd -o 'sftp.pass=My SecretTail99' done",
            "SecretTail99",
            "' done",
        ),
        (
            "cmd -o \"sftp.pass=My SecretTail99\" done",
            "SecretTail99",
            "\" done",
        ),
        (&quote_shell("pass=a'SecretTail99"), "SecretTail99", "pass="),
        (
            &quote_shell("pass=a'b$SecretTail99"),
            "SecretTail99",
            "pass=",
        ),
        (
            &quote_shell("pass='a'SecretTail99"),
            "SecretTail99",
            "pass=",
        ),
    ] {
        let out = redact_diagnostic_text(raw, &[]);
        assert!(
            !out.contains(leaked),
            "AC-M7-425-2: assignment/whole-option tail leaked `{leaked}` for `{raw}`:\n{out}"
        );
        assert!(
            out.contains(preserved),
            "AC-M7-425-2: expected preserved context `{preserved}` for `{raw}`:\n{out}"
        );
    }

    let report = regression_report(
        Vec::new(),
        DiagnosticConfigSource::Unreadable {
            error: "parse error at password = bare'SecretTail99".to_string(),
            raw_content: Some(
                "password = bare'SecretTail99\nurl = \"https://alice:1234 /Secret99@nas.local/repo\"\n"
                    .to_string(),
            ),
        },
        &[],
    );
    assert!(
        !report.contains("SecretTail99") && !report.contains("Secret99"),
        "AC-M7-425-3: unreadable config report leaked secret:\n{report}"
    );
}

/// AC-M7-425-2: JSON-escaped POSIX single-quote escapes (`\"'\"` and `\\''`) and mixed quote
/// transitions stay inside the quoted value when an odd apostrophe follows later on the line.
#[test]
fn ac_m7_425_2_json_escaped_posix_single_quote_escapes_redact_full_value() {
    for raw in [
        r#"{"cmd":"-o sftp.pass='a'\"'\"'SecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass='a'\\''SecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass='pw1'\"b'c\"'SecretTail99'","msg":"don't"}"#,
    ] {
        let out = redact_diagnostic_text(raw, &[]);
        assert!(
            !out.contains("SecretTail99"),
            "AC-M7-425-2: JSON-escaped shell quote leaked tail:\n{out}"
        );
        assert!(
            out.contains(r#""msg":"don't""#),
            "AC-M7-425-2: sibling JSON field with apostrophe corrupted:\n{out}"
        );
    }
}

/// Issue #548 / AC-M7-425-2: ANSI-C `$'...'` values emitted by `quote_shell` for `\n`/`\r` redact
/// completely without leaking tails after spaces, commas, or `\'` escapes.
#[test]
fn issue_548_ansi_c_quoted_secrets_redact_completely() {
    for pw in [
        "my pass\nSecretTail99",
        "a,b\rSecretTail99",
        "a'b\\c\nSecretTail99",
    ] {
        let sq = quote_shell(pw);
        let sftp_line = format!("cmd: -o sftp.pass={sq}");
        let sftp_out = redact_diagnostic_text(&sftp_line, &[]);
        assert!(
            !sftp_out.contains("SecretTail99"),
            "AC-M7-425-2: ANSI-C sftp.pass leaked tail for {pw:?}:\n{sftp_out}"
        );

        let rclone_line = format!("rclone::sftp,pass={sq}:/srv");
        let rclone_out = redact_diagnostic_text(&rclone_line, &[]);
        assert!(
            !rclone_out.contains("SecretTail99") && rclone_out.ends_with(":/srv"),
            "AC-M7-425-2: ANSI-C rclone pass leaked or corrupted suffix for {pw:?}:\n{rclone_out}"
        );
    }

    for json_raw in [
        r#"{"cmd":"-o sftp.pass=$'a\\'b\\nSecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\\' b\\nSecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\\' b\\'c\\nSecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o $'sftp.pass=a\\' b\\'c\\nSecretTail99' --json","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\\' b\\nSecretTail99' /home/bob's","msg":"don't"}"#,
        r#"{"cmd":"rclone::sftp,pass=$'a\\'b\\nSecretTail99':/srv","msg":"don't"}"#,
        r#"{"cmd":"rclone::sftp,pass=$'a\\' b\\nSecretTail99':/srv/bob's","msg":"don't"}"#,
        r#"{"cmd":"env AWS_SECRET_ACCESS_KEY=$'a\\'b\\nSecretTail99' restic","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\\'\\nSecretTail99' --host \"alice's-pc\"","msg":"don't"}"#,
    ] {
        let out = redact_diagnostic_text(json_raw, &[]);
        assert!(
            !out.contains("SecretTail99"),
            "AC-M7-425-2: JSON-escaped ANSI-C value leaked tail for {json_raw}:\n{out}"
        );
        assert!(
            out.contains(r#""msg":"don't""#),
            "AC-M7-425-2: JSON sibling field corrupted for {json_raw}:\n{out}"
        );
    }

    let truncated_json = r#"{"cmd":"-o sftp.pass=$'a\\' b\\nSecretTail99"#;
    let truncated_out = redact_diagnostic_text(truncated_json, &[]);
    assert!(
        !truncated_out.contains("SecretTail99"),
        "AC-M7-425-2: truncated JSON ANSI-C value leaked tail:\n{truncated_out}"
    );

    let json_quoted_pw = serde_json::json!({
        "cmd": format!("-o sftp.pass={} /home/bob's", quote_shell("a' b' c\\nSecretTail99\n")),
        "msg": "don't",
    })
    .to_string();
    let json_quoted_out = redact_diagnostic_text(&json_quoted_pw, &[]);
    assert!(
        !json_quoted_out.contains("SecretTail99")
            && json_quoted_out.contains("/home/bob's")
            && json_quoted_out.contains(r#""msg":"don't""#),
        "AC-M7-425-2: quote_shell JSON ANSI-C value leaked or corrupted context:\n{json_quoted_out}"
    );

    let trailing_bs = format!(
        "cmd -o sftp.pass={} /home/bob's --tag \"ok\"",
        quote_shell("my\nSecretTail99\\")
    );
    let trailing_out = redact_diagnostic_text(&trailing_bs, &[]);
    assert!(
        !trailing_out.contains("SecretTail99")
            && trailing_out.ends_with("/home/bob's --tag \"ok\""),
        "AC-M7-425-2: ANSI-C secret ending in backslash corrupted trailing path:\n{trailing_out}"
    );

    let handwritten_trailing_bs =
        r#"cmd -o sftp.pass=$'my\nSecretTail99\\' /home/bob's --tag "ok""#;
    let handwritten_out = redact_diagnostic_text(handwritten_trailing_bs, &[]);
    assert!(
        !handwritten_out.contains("SecretTail99")
            && handwritten_out.ends_with("/home/bob's --tag \"ok\""),
        "AC-M7-425-2: handwritten ANSI-C secret ending in backslash corrupted path:\n{handwritten_out}"
    );

    let whole_opt = format!(
        "cmd -o {} --json backup /ok",
        quote_shell("sftp.pass=My SecretTail99\nline2")
    );
    let whole_out = redact_diagnostic_text(&whole_opt, &[]);
    assert!(
        !whole_out.contains("SecretTail99") && whole_out.ends_with("' --json backup /ok"),
        "AC-M7-425-2: whole-quoted ANSI-C option leaked or dropped trailing args:\n{whole_out}"
    );

    let json_arr_opt = r#"["-o", "$'sftp.pass=My SecretTail99\\nline2'", "--json"]"#;
    let json_arr_out = redact_diagnostic_text(json_arr_opt, &[]);
    assert!(
        !json_arr_out.contains("SecretTail99") && json_arr_out.ends_with(r#"'", "--json"]"#),
        "AC-M7-425-2: JSON array whole-quoted ANSI-C option corrupted suffix:\n{json_arr_out}"
    );

    let empty_whole_opt = "cmd -o $'sftp.pass=' --json backup /ok";
    let empty_whole_out = redact_diagnostic_text(empty_whole_opt, &[]);
    assert_eq!(
        empty_whole_out, empty_whole_opt,
        "AC-M7-425-2: empty whole-quoted ANSI-C option must preserve trailing args"
    );
}

/// Issue #548 / AC-M7-425-2: JSON single-backslash escapes before `\\'`, truncated JSON ANSI-C
/// lines, plain ANSI-C values ending in `\\'` without earlier escapes, JSON-array whole-quoted
/// options, and concatenated empty whole-quoted options.
#[test]
fn issue_548_ansi_c_json_and_whole_quoted_option_edge_cases() {
    for json_raw in [
        r#"{"cmd":"-o sftp.pass=$'a\"b\\' SecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\u0026b\\' SecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\tb\\' SecretTail99'","msg":"don't"}"#,
        r#"{"cmd":"-o sftp.pass=$'a\nb\\' SecretTail99'","msg":"don't"}"#,
        r#"["-o", "$'sftp.pass=My\\\"Secret\\'Tail99'", "--json"]"#,
    ] {
        let out = redact_diagnostic_text(json_raw, &[]);
        assert!(
            !out.contains("SecretTail99") && !out.contains("Tail99"),
            "AC-M7-425-2: JSON ANSI-C with single-backslash escape leaked tail for {json_raw}:\n{out}"
        );
        if json_raw.contains(r#""msg":"don't""#) {
            assert!(
                out.contains(r#""msg":"don't""#),
                "AC-M7-425-2: sibling JSON field corrupted for {json_raw}:\n{out}"
            );
        }
    }

    for truncated in [
        r#"{"cmd":"-o sftp.pass=$'a\\' SecretTail99"#,
        r#"{"cmd":"-o sftp.pass=$'a\\' SecretTail99'"#,
    ] {
        let out = redact_diagnostic_text(truncated, &[]);
        assert!(
            !out.contains("SecretTail99"),
            "AC-M7-425-2: truncated JSON ANSI-C leaked tail for {truncated}:\n{out}"
        );
    }

    for (raw, suffix) in [
        (
            r#"cmd -o sftp.pass=$'SecretTail99\\' /home/bob's --tag "ok""#,
            r#"/home/bob's --tag "ok""#,
        ),
        (
            r#"cmd -o sftp.pass=$'SecretTail99\\' /srv/bob\\share"#,
            r#"/srv/bob\\share"#,
        ),
    ] {
        let out = redact_diagnostic_text(raw, &[]);
        assert!(
            !out.contains("SecretTail99") && out.ends_with(suffix),
            "AC-M7-425-2: plain ANSI-C ending in backslash corrupted path for {raw}:\n{out}"
        );
    }

    for (raw, suffix) in [
        (
            r#"["-o", "'sftp.pass=My SecretTail99'", "/home/bob/my-docs"]"#,
            r#"'", "/home/bob/my-docs"]"#,
        ),
        (
            r#"["-o", "\"sftp.pass=My SecretTail99\"", "--json"]"#,
            r#"\"", "--json"]"#,
        ),
    ] {
        let out = redact_diagnostic_text(raw, &[]);
        assert!(
            !out.contains("SecretTail99") && out.ends_with(suffix),
            "AC-M7-425-2: JSON array whole-quoted option corrupted suffix for {raw}:\n{out}"
        );
    }

    let empty_arr = r#"["-o", "'sftp.pass='", "/home/bob/docs"]"#;
    assert_eq!(
        redact_diagnostic_text(empty_arr, &[]),
        empty_arr,
        "AC-M7-425-2: empty JSON array whole-quoted option must preserve trailing path"
    );

    for concat in [
        "cmd -o $'sftp.pass='SecretTail99 --json",
        "cmd -o $'sftp.pass='\"SecretTail99\" --json",
        "cmd -o $'sftp.pass=''SecretTail99' --json",
        "cmd -o sftp.pass=$''SecretTail99 --json",
        "password = $''SecretTail99 --json",
        "cmd -o sftp.pass=$'a''SecretTail99' --json",
        "cmd -o $'sftp.pass=a'SecretTail99 --json",
        r#"{"err": "token: $'a'SecretTail99"}"#,
        r#"{"cmd":"-o sftp.pass=\"\"SecretTail99 --json"}"#,
        r#"["-o", "\"sftp.pass=\"\"SecretTail99\"", "--json"]"#,
        r#"{"cmd":"-o sftp.pass=\"a\"$'SecretTail99' --json"}"#,
        r#"{"cmd":"-o sftp.pass='a'\"\"SecretTail99\" --json"}"#,
        r#"{"err":"token: \"\"SecretTail99\" --json"}"#,
    ] {
        let out = redact_diagnostic_text(concat, &[]);
        assert!(
            !out.contains("SecretTail99"),
            "AC-M7-425-2: concatenated quoted option/value leaked secret for {concat}:\n{out}"
        );
    }

    // Prose apostrophes and shell-escaped single quotes before JSON/options.
    let prose_json = r#"couldn't parse: {"cmd":"-o sftp.pass=$'a\\' SecretTail99'","msg":"don't"}"#;
    let prose_out = redact_diagnostic_text(prose_json, &[]);
    assert!(
        !prose_out.contains("SecretTail99") && prose_out.contains(r#""msg":"don't""#),
        "AC-M7-425-2: pre-JSON apostrophe desynchronized JSON context:\n{prose_out}"
    );

    let shlex_prefix_leak = r#"cmd --tag 'a'\''b"' -o sftp.pass='Secret1'"SecretTail99" --json"#;
    assert!(
        !redact_diagnostic_text(shlex_prefix_leak, &[]).contains("SecretTail99"),
        "AC-M7-425-2: shlex prefix before option leaked secret"
    );

    let shlex_prefix_path = r#"cmd --tag 'a'\''b"' -o sftp.pass=$'SecretTail99\\' /home/bob's"#;
    let shlex_path_out = redact_diagnostic_text(shlex_prefix_path, &[]);
    assert!(
        !shlex_path_out.contains("SecretTail99") && shlex_path_out.ends_with("/home/bob's"),
        "AC-M7-425-2: shlex prefix corrupted trailing path:\n{shlex_path_out}"
    );

    // JSON-escaped single-quoted option with apostrophe path & unclosed single quote.
    let json_sq_path = r#"{"cmd":"-o 'sftp.pass=My SecretTail99' /home/bob's"}"#;
    let json_sq_out = redact_diagnostic_text(json_sq_path, &[]);
    assert!(
        !json_sq_out.contains("SecretTail99") && json_sq_out.contains("/home/bob's"),
        "AC-M7-425-2: JSON single-quoted option corrupted /home/bob's:\n{json_sq_out}"
    );

    let json_unclosed_sq = r#"{"cmd":"-o sftp.pass='SecretTail99","msg":"don't"}"#;
    let json_unclosed_out = redact_diagnostic_text(json_unclosed_sq, &[]);
    assert!(
        !json_unclosed_out.contains("SecretTail99")
            && json_unclosed_out.contains(r#""msg":"don't""#),
        "AC-M7-425-2: unclosed JSON single-quoted secret swallowed sibling field:\n{json_unclosed_out}"
    );

    // JSON Authorization header with ANSI-C value.
    let json_auth = r#"{"err":"\"Authorization\": $'a\\' SecretTail99'","msg":"don't"}"#;
    let json_auth_out = redact_diagnostic_text(json_auth, &[]);
    assert!(
        !json_auth_out.contains("SecretTail99") && json_auth_out.contains(r#""msg":"don't""#),
        "AC-M7-425-2: JSON Authorization ANSI-C secret leaked:\n{json_auth_out}"
    );

    // Pipe boundary after empty whole-quoted option and escaped backslash before `\"`.
    assert_eq!(
        redact_diagnostic_text("cmd -o $'sftp.pass='|echo ok", &[]),
        "cmd -o $'sftp.pass='|echo ok",
        "AC-M7-425-2: pipe after empty whole-quoted option must not over-redact"
    );
    let bs_opt = r#"cmd -o \\"sftp.pass=SecretTail99" --json"#;
    let bs_opt_out = redact_diagnostic_text(bs_opt, &[]);
    assert!(
        !bs_opt_out.contains("SecretTail99") && bs_opt_out.ends_with(" --json"),
        "AC-M7-425-2: escaped backslash before whole-quoted option corrupted trailing flag:\n{bs_opt_out}"
    );
}
