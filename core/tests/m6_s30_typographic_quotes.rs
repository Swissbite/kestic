// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Validation errors surfaced verbatim via `ConnectionTestCode::InvalidInput` quote names with
//! typographic ‘…’, never with ASCII apostrophes.

use kestic_core::destination::generic::GenericInputError;
use kestic_core::destination::s3;
use kestic_core::destination::sftp::{self, KnownHostsPaths};
use kestic_core::model::{Destination, DestinationKind};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

/// Returns spans in `text` quoted with ASCII apostrophes `'...'`.
fn ascii_quoted(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let opens = chars[i] == '\''
            && (i == 0 || !chars[i - 1].is_alphanumeric())
            && chars.get(i + 1).is_some_and(|c| !c.is_whitespace());
        if opens {
            let close = (i + 1..chars.len()).find(|&j| {
                chars[j] == '\''
                    && (chars.get(j + 1).is_none_or(|c| !c.is_alphanumeric())
                        || (chars.get(j + 1) == Some(&'s')
                            && chars.get(j + 2).is_none_or(|c| !c.is_alphanumeric())))
            });
            if let Some(j) = close {
                found.push(chars[i..=j].iter().collect());
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    found
}

fn assert_typographic_quotes(label: &str, msg: &str) {
    let ascii = ascii_quoted(msg);
    assert!(
        ascii.is_empty(),
        "{label}: expected no ASCII quotes, found {} span(s)",
        ascii.len()
    );
    assert!(
        msg.contains('‘') && msg.contains('’'),
        "{label}: expected typographic ‘…’ quotes"
    );
}

/// AC-M6-30-3 (a): destination validation errors in `core` (local, S3, SFTP, generic) surfaced
/// verbatim to the user use typographic ‘…’ quotes instead of ASCII `'...'`.
#[test]
fn ac_m6_30_3_core_destination_validation_errors_quote_typographically() {
    let relative = Destination::new(
        "local",
        DestinationKind::Local {
            path: PathBuf::from("relative/path"),
        },
    )
    .expect_err("relative path must fail")
    .to_string();
    assert_typographic_quotes("local relative path", &relative);

    let non_utf8 = Destination::new(
        "local",
        DestinationKind::Local {
            path: PathBuf::from(OsString::from_vec(b"/tmp/bad\xff".to_vec())),
        },
    )
    .expect_err("non-UTF-8 path must fail")
    .to_string();
    assert_typographic_quotes("local non-UTF-8 path", &non_utf8);

    let s3_bucket = s3::validate("https://s3.example.com", "BAD_BUCKET", None)
        .expect_err("invalid S3 bucket must fail")
        .to_string();
    assert_typographic_quotes("s3 bucket", &s3_bucket);

    let s3_dotdot = s3::check_path("a/../b")
        .expect_err("dotdot S3 path must fail")
        .to_string();
    assert_typographic_quotes("s3 dotdot", &s3_dotdot);

    let s3_hash = s3::check_path("a#b")
        .expect_err("hash in S3 path must fail")
        .to_string();
    assert_typographic_quotes("s3 hash", &s3_hash);

    let s3_region = s3::validate_region(Some("us east"))
        .expect_err("space in S3 region must fail")
        .to_string();
    assert_typographic_quotes("s3 region", &s3_region);

    let sftp_host = sftp::validate("bad host!", 22, "alice", "/srv/backup")
        .expect_err("invalid SFTP host must fail")
        .to_string();
    assert_typographic_quotes("sftp host", &sftp_host);

    let sftp_user = sftp::validate("example.com", 22, "-alice", "/srv/backup")
        .expect_err("invalid SFTP user must fail")
        .to_string();
    assert_typographic_quotes("sftp user", &sftp_user);

    let sftp_tilde = sftp::check_path("~/backup")
        .expect_err("tilde SFTP path must fail")
        .to_string();
    assert_typographic_quotes("sftp tilde", &sftp_tilde);

    let sftp_unquotable = KnownHostsPaths::from_vars(Some(OsStr::new("/tmp/a\"b")), None)
        .expect_err("quote in HOME must fail")
        .to_string();
    assert_typographic_quotes("sftp unquotable", &sftp_unquotable);

    let generic_errors = [
        (
            "generic scheme",
            GenericInputError::UnsupportedScheme("ftp:x".into()),
        ),
        (
            "generic missing address",
            GenericInputError::MissingAddress("b2:".into()),
        ),
        (
            "generic option address",
            GenericInputError::OptionLikeAddress("b2:-opt".into()),
        ),
        (
            "generic reserved var",
            GenericInputError::ReservedVariable("PATH".into()),
        ),
        (
            "generic duplicate var",
            GenericInputError::DuplicateVariable("FOO".into()),
        ),
        (
            "generic secret value",
            GenericInputError::SecretValueStored("B2_KEY".into()),
        ),
        (
            "generic secret url",
            GenericInputError::SecretInUrl("pass".into()),
        ),
        (
            "generic nul value",
            GenericInputError::NulInValue("FOO".into()),
        ),
    ];
    for (label, err) in generic_errors {
        assert_typographic_quotes(label, &err.to_string());
    }
}
