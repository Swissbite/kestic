// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S38: the check of entered passwords in `core` (AC-M6-38-1), and a password stored
//! with an edge space before the check existed still opens its repository (AC-M6-38-4).

use crate::common;

use common::execute_backup;
use kestic_core::keys::password::{MAX_PASSWORD_BYTES, PasswordProblem, check_password};
use kestic_core::model::{Backup, RunStatus, Source};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use std::fs;
use tempfile::TempDir;
use time::macros::datetime;

/// AC-M6-38-1: (a) a password with whitespace at its start or end is refused, (b) one with a
/// control character (line break, tab, NUL, the other C0 and the C1 characters) is refused, and
/// (c) umlauts, special characters, emoji and spaces inside are accepted.
#[test]
fn ac_m6_38_1_password_check_table() {
    let edge: &[&str] = &[
        " abc",
        "abc ",
        " abc ",
        "\u{a0}abc",
        "abc\u{3000}",
        "abc\u{2003}",
        "\u{85}abc",
    ];
    for (i, candidate) in edge.iter().enumerate() {
        assert_eq!(
            check_password(candidate),
            Err(PasswordProblem::EdgeWhitespace),
            "AC-M6-38-1 (a): case {i}"
        );
    }

    let control: &[&str] = &[
        "ab\ncd",
        "ab\r\ncd",
        "ab\tcd",
        "ab\0cd",
        "ab\u{1}cd",
        "ab\u{1b}cd",
        "ab\u{1f}cd",
        "ab\u{7f}cd",
        "ab\u{80}cd",
        "ab\u{9b}cd",
        "ab\u{9f}cd",
    ];
    for (i, candidate) in control.iter().enumerate() {
        assert_eq!(
            check_password(candidate),
            Err(PasswordProblem::ControlCharacter),
            "AC-M6-38-1 (b): case {i}"
        );
    }

    let accepted: &[&str] = &[
        "abc",
        "Grüezi Müesli",
        "Straße à Genève",
        "p@$$w0rd!#%&*()[]{}<>?/\\|~^`'\"",
        "🔐 backup 🦀",
        "correct horse battery staple",
        "a  b",
        "",
    ];
    for (i, candidate) in accepted.iter().enumerate() {
        assert_eq!(
            check_password(candidate),
            Ok(()),
            "AC-M6-38-1 (c): case {i}"
        );
    }
}

/// AC-M6-38-1: length limit (`MAX_PASSWORD_BYTES`), control-before-whitespace precedence, BOM,
/// and interior vs. leading NEL handling.
#[test]
fn ac_m6_38_1_password_check_limit_control_and_bom() {
    assert_eq!(
        check_password(&"x".repeat(MAX_PASSWORD_BYTES)),
        Ok(()),
        "exact limit passes"
    );
    assert_eq!(
        check_password(&"x".repeat(MAX_PASSWORD_BYTES + 1)),
        Err(PasswordProblem::TooLong),
        "over limit is TooLong"
    );
    let sample = "a".repeat(4);
    let cases = [
        (
            format!("\n{sample}"),
            Err(PasswordProblem::ControlCharacter),
            "leading newline is ControlCharacter, not EdgeWhitespace",
        ),
        (
            format!("{sample}\t"),
            Err(PasswordProblem::ControlCharacter),
            "trailing tab is ControlCharacter, not EdgeWhitespace",
        ),
        (
            format!("\u{feff}{sample}"),
            Err(PasswordProblem::EdgeWhitespace),
            "leading BOM is EdgeWhitespace",
        ),
        (
            format!("{sample}\u{85}{sample}"),
            Err(PasswordProblem::ControlCharacter),
            "interior NEL is ControlCharacter",
        ),
        (
            format!("\u{85}{sample}"),
            Err(PasswordProblem::EdgeWhitespace),
            "leading NEL stays EdgeWhitespace",
        ),
    ];
    for (candidate, expected, label) in &cases {
        assert_eq!(check_password(candidate), *expected, "{label}");
    }
}

/// AC-M6-38-4: a destination whose stored password has a space at both edges (a) still runs its
/// backup through `kestic secret get`: nothing checks
/// or changes a stored password, and restic trims what the password command prints.
#[test]
fn ac_m6_38_4_stored_edge_space_still_backs_up() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let src = dir.path().join("src");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::write(src.join("file.txt"), b"kestic").expect("write source");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 11:00:00 UTC));
        let (dest, password) = rig.local_repo("Local", &dir.path().join("repo"));
        let padded = SecretValue::from_str_secret(format!(" {password} "));
        rig.store
            .set_secret(&dest.id, &SecretKind::Repo, &padded)
            .expect("store the padded password");
        let backup = Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");

        let result = execute_backup(
            &backup,
            &dest,
            &dir.path().join("state"),
            &rig.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup failed: {e}"));
        assert_eq!(
            result.presentation.status,
            RunStatus::Ok,
            "{label}: AC-M6-38-4 (a): the backup runs"
        );
        assert!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Repo)
                .expect("read store")
                .map(|v| v.as_bytes().to_vec())
                == Some(padded.as_bytes().to_vec()),
            "{label}: AC-M6-38-4 (a): the stored password is unchanged"
        );
    }
}
