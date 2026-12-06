// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which backup passwords Kestic accepts where a user enters one.
//!
//! restic trims whitespace at the edges of a password it reads from a password file or from the
//! output of `RESTIC_PASSWORD_COMMAND`. A password remembered with such a space would open the
//! repository in Kestic but not with restic alone, so it is refused when entered, as are control
//! characters, which nobody can type again reliably. Stored passwords are never checked.

/// Longest password Kestic hands to restic.
pub const MAX_PASSWORD_BYTES: usize = 1024;

/// Why an entered password is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProblem {
    /// It starts or ends with whitespace.
    EdgeWhitespace,
    /// It contains a control character (line break, tab, NUL or another C0 or C1 character).
    ControlCharacter,
    /// It is longer than `MAX_PASSWORD_BYTES`.
    TooLong,
}

/// Whether `password` begins or ends with whitespace (which restic trims from `--password-file`
/// and `RESTIC_PASSWORD_COMMAND`), or starts with a UTF-8 BOM (`\u{feff}`), which restic
/// additionally strips from `--password-file`.
pub fn has_edge_whitespace(password: &str) -> bool {
    password.trim() != password || password.starts_with('\u{feff}')
}

/// Checks an entered password; an empty one passes (whether one is needed is decided elsewhere).
pub fn check_password(password: &str) -> Result<(), PasswordProblem> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(PasswordProblem::TooLong);
    }
    // Check control characters before edge whitespace so `\nfoo` or `\tfoo` is reported as
    // `ControlCharacter`; leading/trailing U+0085 (NEL) still counts as `EdgeWhitespace`.
    if password.chars().any(|c| c.is_control() && c != '\u{85}') {
        return Err(PasswordProblem::ControlCharacter);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_password_enforces_limit_control_before_whitespace_and_bom() {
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
        assert_eq!(
            check_password("\nleading"),
            Err(PasswordProblem::ControlCharacter),
            "leading newline is ControlCharacter, not EdgeWhitespace"
        );
        assert_eq!(
            check_password("trailing\t"),
            Err(PasswordProblem::ControlCharacter),
            "trailing tab is ControlCharacter, not EdgeWhitespace"
        );
        assert_eq!(
            check_password("\u{feff}abc"),
            Err(PasswordProblem::EdgeWhitespace),
            "leading BOM is EdgeWhitespace"
        );
        assert_eq!(
            check_password("a\u{85}b"),
            Err(PasswordProblem::ControlCharacter),
            "interior NEL is ControlCharacter"
        );
        assert_eq!(
            check_password("\u{85}abc"),
            Err(PasswordProblem::EdgeWhitespace),
            "leading NEL stays EdgeWhitespace"
        );
    }
}
