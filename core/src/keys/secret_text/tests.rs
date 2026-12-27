// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// The type offers no way to print, serialise or copy the secret: no derive and no such
/// trait implementation in this file.
#[test]
fn secret_text_cannot_be_printed_serialised_or_copied() {
    let source = include_str!("../secret_text.rs");
    let code = source.split("#[cfg(test)]").next().expect("code part");
    for forbidden in [
        "#[derive",
        "impl std::fmt::Debug",
        "impl fmt::Debug",
        "impl std::fmt::Display",
        "impl fmt::Display",
        "impl Serialize",
        "impl serde::Serialize",
        "impl Clone",
    ] {
        assert!(!code.contains(forbidden), "{forbidden} on SecretText");
    }
}

#[test]
fn compares_bytes_exactly() {
    let word = kestic_test_support::password::strong_password();
    let a = SecretText::from_string(word.clone());
    assert!(a.same_as(&SecretText::from_string(word.clone())));
    assert!(!a.same_as(&SecretText::from_string(format!("{word}\n"))));
    assert!(a.matches_stored(&SecretValue::from_str_secret(word.as_str())));
    assert!(!a.matches_stored(&SecretValue::from_str_secret(format!("{word} "))));
}
