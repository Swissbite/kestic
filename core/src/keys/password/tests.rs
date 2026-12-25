// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for repository password checks and recovery-kit passphrase acceptance.

use super::*;
use crate::keys::recovery_kit::{
    PasswordProblem as KitPasswordProblem, generate_passphrase, password_problem,
};
use crate::keys::secret_text::SecretText;

fn text(s: &str) -> SecretText {
    SecretText::from_string(s.to_owned())
}

/// AC-M6-38-1: the passphrase of the kit generator always passes the check of entered
/// passwords, so the GUI never blocks a passphrase Kestic made itself.
#[test]
fn ac_m6_38_1_generated_passphrases_pass_the_password_check() {
    for i in 0..1000 {
        let p = generate_passphrase().expect("passphrase");
        let s = std::str::from_utf8(p.expose()).expect("ASCII");
        assert_eq!(
            check_password(s),
            Ok(()),
            "AC-M6-38-1: passphrase {i} passes the check"
        );
    }
}

/// A password with an edge blank, a control character, too many bytes or none at all never
/// reaches restic.
#[test]
fn unusable_passwords_are_named() {
    assert_eq!(password_problem(&text("")), Some(KitPasswordProblem::Empty));
    assert_eq!(
        password_problem(&text(" x")),
        Some(KitPasswordProblem::BlankAtEdge)
    );
    assert_eq!(
        password_problem(&text("x ")),
        Some(KitPasswordProblem::BlankAtEdge)
    );
    assert_eq!(
        password_problem(&text("x\u{3000}")),
        Some(KitPasswordProblem::BlankAtEdge)
    );
    assert_eq!(
        password_problem(&text("\u{feff}abc def")),
        Some(KitPasswordProblem::BlankAtEdge),
        "restic strips a leading byte order mark from a password file"
    );
    assert_eq!(
        password_problem(&text("a\nb")),
        Some(KitPasswordProblem::ControlCharacter)
    );
    assert_eq!(
        password_problem(&text("a\0b")),
        Some(KitPasswordProblem::ControlCharacter)
    );
    assert_eq!(
        password_problem(&text("a\tb")),
        Some(KitPasswordProblem::ControlCharacter)
    );
    assert_eq!(
        password_problem(&text("a\u{85}b")),
        Some(KitPasswordProblem::ControlCharacter)
    );
    assert_eq!(
        password_problem(&text(&"x".repeat(MAX_PASSWORD_BYTES + 1))),
        Some(KitPasswordProblem::TooLong)
    );
    assert_eq!(
        password_problem(&SecretText::from_bytes(vec![0xff, 0x41])),
        Some(KitPasswordProblem::NotUtf8)
    );
    assert_eq!(password_problem(&text("a b-ü")), None);
}
