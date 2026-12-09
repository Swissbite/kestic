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

fn split_shell_tokens_raw(cmd: &str) -> Vec<String> {
    let mut raw_tokens = Vec::new();
    let mut cur = String::new();
    let (mut in_single, mut in_double, mut escaped) = (false, false, false);
    for ch in cmd.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
        } else if in_single {
            cur.push(ch);
            if ch == '\'' {
                in_single = false;
            }
        } else if in_double {
            cur.push(ch);
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if ch == '\\' {
            cur.push(ch);
            escaped = true;
        } else if ch == '\'' {
            cur.push(ch);
            in_single = true;
        } else if ch == '"' {
            cur.push(ch);
            in_double = true;
        } else if ch == ' ' {
            if !cur.is_empty() {
                raw_tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        raw_tokens.push(cur);
    }
    raw_tokens
}

/// Issue #548 (#548-2 (b)): `ResticCommandSpec::to_transparent_shell_command()` for an SFTP
/// destination (including spaces in `known_hosts` paths, `ssh_config`, and source path) produces
/// valid `sh`/`bash` syntax with no unescaped newlines or broken nested quotes, round-tripping
/// via `shlex::split`, direct `sh`/`bash` execution, and POSIX `\` line-continuation wrapping.
#[test]
fn issue_548_sftp_transparent_command_round_trips_in_shell() {
    use super::ResticCommandSpec;
    use crate::destination::sftp::{KnownHostsPaths, restic_options_for};
    use crate::model::{Destination, DestinationKind};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::Command;

    let tmp = tempfile::TempDir::new().expect("tempdir");
    let fake_restic = tmp.path().join("my restic");
    std::fs::write(
        &fake_restic,
        "#!/bin/sh\nprintf '%s\\0' \"$RESTIC_PASSWORD_COMMAND\" \"$@\"\n",
    )
    .expect("write fake restic");
    std::fs::set_permissions(&fake_restic, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake restic");

    let dest = Destination::new(
        "NAS SFTP",
        DestinationKind::Sftp {
            host: "nas.example.test".to_string(),
            port: 2222,
            user: "alice".to_string(),
            path: "/srv/my backup repo".to_string(),
        },
    )
    .expect("sftp destination");

    let kh_no_cfg = KnownHostsPaths {
        kestic: PathBuf::from("/home/alice bob/.local/share/kestic/known_hosts"),
        user: PathBuf::from("/home/alice bob/.ssh/known_hosts"),
        system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
        ssh_config: None,
    };
    let kh_with_cfg = kh_no_cfg
        .clone()
        .with_ssh_config(Some(&PathBuf::from("/tmp/my ssh/config")));

    for kh in [kh_no_cfg, kh_with_cfg] {
        let mut spec = ResticCommandSpec::for_destination(
            &fake_restic,
            "kestic",
            &dest,
            vec![
                "backup".to_string(),
                "--tag".to_string(),
                "a'b \"c\"".to_string(),
                "/home/alice bob/My Docs".to_string(),
            ],
        );
        spec.backend_options = restic_options_for(&kh).expect("sftp options");
        spec.low_priority = false;
        spec.json_output = true;

        let cmd = spec.to_transparent_shell_command();
        assert!(
            !cmd.contains('\n'),
            "(b) SFTP transparent command must have no unescaped newlines: {cmd}"
        );

        let expected_pw_cmd = format!("kestic secret get {}", dest.id);
        let expected_argv = spec.restic_argv();

        // 1. shlex::split round-trip.
        let tokens = shlex::split(&cmd).expect("shlex::split must parse SFTP command cleanly");
        assert_eq!(
            tokens[0],
            format!("RESTIC_PASSWORD_COMMAND={expected_pw_cmd}"),
            "(b) shlex assignment token"
        );
        assert_eq!(
            tokens[1],
            fake_restic.to_string_lossy(),
            "(b) shlex executable token"
        );
        assert_eq!(
            &tokens[2..],
            expected_argv.as_slice(),
            "(b) shlex argv must match restic_argv exactly"
        );

        // 2. Real sh and bash execution (both single-line and wrapped with ` \\\n` continuations).
        let wrapped_cmd = split_shell_tokens_raw(&cmd).join(" \\\n");

        let mut expected_out = Vec::with_capacity(1 + expected_argv.len());
        expected_out.push(expected_pw_cmd);
        expected_out.extend(expected_argv);

        for shell in ["sh", "bash"] {
            for (label, snippet) in [("unwrapped", &cmd), ("wrapped", &wrapped_cmd)] {
                let out = Command::new(shell)
                    .args(["-c", snippet])
                    .output()
                    .expect("spawn shell");
                assert!(
                    out.status.success(),
                    "(b) {shell} failed on {label} SFTP command `{snippet}`: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                let bytes = out.stdout.strip_suffix(b"\0").unwrap_or(&out.stdout);
                let actual: Vec<String> = bytes
                    .split(|&b| b == 0)
                    .map(|s| String::from_utf8(s.to_vec()).expect("utf8"))
                    .collect();
                assert_eq!(
                    actual, expected_out,
                    "(b) {shell} {label} SFTP command must deliver exact env + argv"
                );
            }
        }
    }
}

/// Issue #548 (#548-2 (b), (c)): `quote_shell` and `to_transparent_shell_command()` escape `\n`
/// and `\r` with ANSI-C `$'...'` so commands stay single-line (no mid-command newlines or `\r` ->
/// `\n` corruption in Qt text areas) while `bash` reconstructs the exact original `argv`.
#[test]
fn issue_548_quote_shell_escapes_newlines_and_carriage_returns() {
    use super::ResticCommandSpec;
    use crate::model::{Destination, DestinationKind};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let tmp = tempfile::TempDir::new().expect("tempdir");
    let fake_restic = tmp.path().join("restic");
    std::fs::write(
        &fake_restic,
        "#!/bin/sh\nprintf '%s\\0' \"$RESTIC_PASSWORD_COMMAND\" \"$@\"\n",
    )
    .expect("write fake restic");
    std::fs::set_permissions(&fake_restic, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake restic");

    let dest = Destination::new(
        "CR Repo",
        DestinationKind::Local {
            path: std::path::PathBuf::from("/tmp/my\rrepo"),
        },
    )
    .expect("local destination");

    let mut spec = ResticCommandSpec::for_destination(
        &fake_restic,
        "kestic",
        &dest,
        vec![
            "backup".to_string(),
            "/tmp/dir\nname".to_string(),
            "/tmp/a'b\\c\n0\r\n".to_string(),
            "/tmp/sep\u{2028}para\u{2029}end".to_string(),
        ],
    );
    spec.low_priority = false;
    spec.json_output = true;

    let cmd = spec.to_transparent_shell_command();
    assert!(
        !cmd.contains(['\n', '\r', '\u{2028}', '\u{2029}']),
        "(c) transparent command must contain no literal line/paragraph separators: {cmd:?}"
    );

    let mut expected_out = vec![format!("kestic secret get {}", dest.id)];
    expected_out.extend(spec.restic_argv());

    let out = Command::new("bash")
        .args(["-c", &cmd])
        .output()
        .expect("spawn bash");
    assert!(
        out.status.success(),
        "(c) bash failed on CR/LF command `{cmd}`: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = out.stdout.strip_suffix(b"\0").unwrap_or(&out.stdout);
    let actual: Vec<String> = bytes
        .split(|&b| b == 0)
        .map(|s| String::from_utf8(s.to_vec()).expect("utf8"))
        .collect();
    assert_eq!(
        actual, expected_out,
        "(c) bash must reconstruct exact env + argv for paths containing LF, CR, U+2028 and U+2029"
    );

    // Secrets containing LF/CR (or embedded inside an ANSI-C quoted argument) stay redacted.
    for pw in ["a'b\ncSecretTail99", "a'b\rcSecretTail99"] {
        let embedded = quote_shell(&format!("--arg={pw}"));
        let redacted = redact_secrets(&embedded, &[pw]);
        assert!(
            !redacted.contains("SecretTail99"),
            "ANSI-C quoted secret leaked in redact_secrets: {redacted}"
        );
    }
    let plain_pw = "a'bSecretTail99";
    let embedded_in_ansi = quote_shell(&format!("--arg={plain_pw}\nfoo"));
    let redacted_plain = redact_secrets(&embedded_in_ansi, &[plain_pw]);
    assert!(
        !redacted_plain.contains("SecretTail99"),
        "plain secret inside ANSI-C quoted argument leaked in redact_secrets: {redacted_plain}"
    );

    // Bash `set -x` / `printf %q` ANSI-C forms (`\'`, `\\`, `\n`, `\t`, `\b`, `\f`) also redact.
    for (line, secret) in [
        (r#"{"cmd":"$'a\\'b\\nSecretTail99'"}"#, "a'b\nSecretTail99"),
        ("+ true $'a\\'b\\tSecretTail99'", "a'b\tSecretTail99"),
        (r#"{"cmd":"$'a\\'b\\tSecretTail99'"}"#, "a'b\tSecretTail99"),
        ("+ true $'a\\bb\\fSecretTail99'", "a\x08b\x0cSecretTail99"),
    ] {
        let redacted = redact_secrets(line, &[secret]);
        assert!(
            !redacted.contains("SecretTail99"),
            "bash ANSI-C form leaked secret in redact_secrets for {line}: {redacted}"
        );
    }
}
