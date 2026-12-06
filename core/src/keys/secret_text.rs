// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! A password that changes restic keys: the recovery passphrase, a new Alltags password, a
//! password typed in a request. It cannot be printed, serialised or copied, and its bytes are
//! overwritten when it is dropped, so it does not end up in logs, error texts or a core dump.

use crate::secrets::SecretValue;
use zeroize::Zeroizing;

/// A secret text. Deliberately without `Debug`, `Display`, `Serialize` and `Clone`.
pub struct SecretText(Zeroizing<Vec<u8>>);

impl SecretText {
    /// Takes ownership of `text`; the `String` is not copied.
    pub fn from_string(text: String) -> Self {
        Self(Zeroizing::new(text.into_bytes()))
    }

    /// Takes ownership of `bytes`.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The bytes, for writing a password file or comparing. Only the key flow reads them.
    pub(crate) fn expose(&self) -> &[u8] {
        &self.0
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether both texts are the same bytes.
    pub fn same_as(&self, other: &SecretText) -> bool {
        self.0.as_slice() == other.0.as_slice()
    }

    /// Whether a stored secret holds exactly these bytes (no trimming).
    pub(super) fn matches_stored(&self, stored: &SecretValue) -> bool {
        self.0.as_slice() == stored.as_bytes()
    }

    /// Runs `f` on the text when it is valid UTF-8, without cloning or exposing raw bytes.
    pub fn with_str<T>(&self, f: impl FnOnce(&str) -> T) -> Result<T, std::str::Utf8Error> {
        std::str::from_utf8(&self.0).map(f)
    }

    /// A copy for the password store, which keeps its own zeroed buffer.
    pub fn to_secret_value(&self) -> SecretValue {
        SecretValue::from_bytes(self.0.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The type offers no way to print, serialise or copy the secret: no derive and no such
    /// trait implementation in this file.
    #[test]
    fn secret_text_cannot_be_printed_serialised_or_copied() {
        let source = include_str!("secret_text.rs");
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
}
