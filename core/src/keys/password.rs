// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which backup passwords Kestic accepts where a user enters one.
//!
//! restic trims whitespace at the edges of a password it reads from a password file or from the
//! output of `RESTIC_PASSWORD_COMMAND`. A password remembered with such a space would open the
//! repository in Kestic but not with restic alone, so it is refused when entered, as are control
//! characters, which nobody can type again reliably. Stored passwords are never checked.

/// Why an entered password is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProblem {
    /// It starts or ends with whitespace.
    EdgeWhitespace,
    /// It contains a control character (line break, tab, NUL or another C0 or C1 character).
    ControlCharacter,
}

/// Whether `password` begins or ends with whitespace, or starts with a UTF-8 BOM
/// (`\u{feff}`), all of which restic trims from `--password-file` / `RESTIC_PASSWORD_COMMAND` and
/// thus require `RESTIC_PASSWORD` in the environment instead.
pub fn has_edge_whitespace(password: &str) -> bool {
    password.starts_with(char::is_whitespace)
        || password.starts_with('\u{feff}')
        || password.ends_with(char::is_whitespace)
}

/// Checks an entered password; an empty one passes (whether one is needed is decided elsewhere).
pub fn check_password(password: &str) -> Result<(), PasswordProblem> {
    if has_edge_whitespace(password) {
        return Err(PasswordProblem::EdgeWhitespace);
    }
    if password.chars().any(char::is_control) {
        return Err(PasswordProblem::ControlCharacter);
    }
    Ok(())
}

/// Whether an entered password passes [`check_password`].
pub fn is_acceptable_password(password: &str) -> bool {
    check_password(password).is_ok()
}
