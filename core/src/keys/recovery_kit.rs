// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The passphrase of the recovery kit and the check every password must pass before it becomes
//! a restic key.
//!
//! The passphrase has 28 characters from an alphabet of 32 without look-alikes, shown in seven
//! groups of four joined by `-` (the dashes are part of it). Each character carries 5 bits, so
//! the passphrase has 140 bits. The characters come only from the operating system's random
//! generator (`getrandom`).

use crate::keys::secret_text::SecretText;
use zeroize::Zeroizing;

/// The 32 characters: digits 2–9 and lower-case letters without `l` and `o`, so none of
/// `0 O 1 l I` can be misread.
pub const PASSPHRASE_ALPHABET: &[u8; 32] = b"23456789abcdefghijkmnpqrstuvwxyz";
/// Number of groups and characters per group.
pub const PASSPHRASE_GROUPS: usize = 7;
pub const PASSPHRASE_GROUP_LEN: usize = 4;
/// Longest password Kestic hands to restic.
const MAX_PASSWORD_BYTES: usize = 1024;

/// Bits of a passphrase: characters × log2(alphabet size).
pub fn passphrase_bits() -> u32 {
    let characters =
        u32::try_from(PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN).expect("a small constant");
    characters * PASSPHRASE_ALPHABET.len().ilog2()
}

/// The alphabet character for a random byte: the low 5 bits select it, so each of the 32
/// characters belongs to exactly 8 of the 256 byte values and none is more likely.
pub fn passphrase_char(byte: u8) -> u8 {
    PASSPHRASE_ALPHABET[usize::from(byte & 0x1f)]
}

/// The operating system's random generator failed; no passphrase is made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the system random generator failed: {0}")]
pub struct RandomUnavailable(pub String);

/// A new passphrase from the operating system's random generator.
pub fn generate_passphrase() -> Result<SecretText, RandomUnavailable> {
    let count = PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN;
    let mut random = Zeroizing::new(vec![0u8; count]);
    getrandom::fill(random.as_mut_slice()).map_err(|e| RandomUnavailable(e.to_string()))?;
    let mut text = Vec::with_capacity(count + PASSPHRASE_GROUPS - 1);
    for (i, byte) in random.iter().enumerate() {
        if i > 0 && i % PASSPHRASE_GROUP_LEN == 0 {
            text.push(b'-');
        }
        text.push(passphrase_char(*byte));
    }
    Ok(SecretText::from_bytes(text))
}

/// Why a password cannot become a restic key as typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProblem {
    Empty,
    TooLong,
    /// Blank characters at the start or end, or a byte order mark at the start: restic would
    /// drop them, so the key would have another password than the one the user wrote down.
    BlankAtEdge,
    /// A control character (C0, DEL or C1).
    ControlCharacter,
    NotUtf8,
}

/// Checks a password before it reaches restic: not empty, at most `MAX_PASSWORD_BYTES`,
/// valid UTF-8, no blank at either edge (Unicode white space, as restic trims it), no leading
/// byte order mark (restic strips it from a password file), no control character.
pub fn password_problem(password: &SecretText) -> Option<PasswordProblem> {
    let bytes = password.expose();
    if bytes.is_empty() {
        return Some(PasswordProblem::Empty);
    }
    if bytes.len() > MAX_PASSWORD_BYTES {
        return Some(PasswordProblem::TooLong);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some(PasswordProblem::NotUtf8);
    };
    if text.chars().any(char::is_control) {
        return Some(PasswordProblem::ControlCharacter);
    }
    if text.trim() != text || text.starts_with('\u{feff}') {
        return Some(PasswordProblem::BlankAtEdge);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::password;
    use std::collections::BTreeSet;

    fn text(s: &str) -> SecretText {
        SecretText::from_string(s.to_owned())
    }

    /// AC-M6-02-5 (a): length × log2(alphabet) ≥ 128 bits over a real alphabet: 32 distinct
    /// characters without look-alikes, and a mapping that favours none of them.
    #[test]
    fn ac_m6_02_5_a_entropy_is_at_least_128_bits() {
        let distinct: BTreeSet<u8> = PASSPHRASE_ALPHABET.iter().copied().collect();
        assert_eq!(distinct.len(), 32, "(a) 32 distinct characters");
        for look_alike in b"0O1lI" {
            assert!(
                !distinct.contains(look_alike),
                "(a) look-alike {} in the alphabet",
                char::from(*look_alike)
            );
        }
        assert!(passphrase_bits() >= 128, "(a) at least 128 bits");
        let mut hits = std::collections::BTreeMap::new();
        for byte in 0..=u8::MAX {
            *hits.entry(passphrase_char(byte)).or_insert(0u32) += 1;
        }
        assert_eq!(hits.len(), 32, "(a) every character reachable");
        assert!(hits.values().all(|&n| n == 8), "(a) unbiased");
    }

    /// AC-M6-02-5 (b): the characters come from the operating system's random generator; its
    /// error is passed on, never replaced by a default, and no seedable generator is used.
    #[test]
    fn ac_m6_02_5_b_only_the_os_random_generator() {
        let source = include_str!("recovery_kit.rs");
        let code = source.split("#[cfg(test)]").next().expect("code part");
        assert!(
            code.contains("getrandom::fill(random.as_mut_slice()).map_err("),
            "(b) getrandom::fill with its error passed on"
        );
        for forbidden in [
            "rand::",
            "fastrand",
            "SmallRng",
            "StdRng",
            "oorandom",
            "unwrap_or(",
        ] {
            assert!(
                !code.contains(forbidden),
                "(b) {forbidden} in the generator"
            );
        }
        let manifest = include_str!("../../Cargo.toml");
        assert!(
            !manifest
                .lines()
                .any(|l| l.starts_with("rand ") || l.starts_with("rand=")),
            "(b) no seedable generator crate"
        );
    }

    /// AC-M6-02-5 (c): two passphrases differ; 1000 of them all have the format, are distinct and
    /// together use every character, and every one passes the password check.
    #[test]
    fn ac_m6_02_5_c_passphrases_differ() {
        let first = generate_passphrase().expect("passphrase");
        let second = generate_passphrase().expect("passphrase");
        assert!(!first.same_as(&second), "(c) two passphrases differ");

        let mut seen = BTreeSet::new();
        let mut used = BTreeSet::new();
        for i in 0..1000 {
            let p = generate_passphrase().expect("passphrase");
            let s = std::str::from_utf8(p.expose()).expect("ASCII").to_owned();
            let groups: Vec<&str> = s.split('-').collect();
            assert_eq!(groups.len(), PASSPHRASE_GROUPS, "passphrase {i}: groups");
            assert!(
                groups.iter().all(|g| g.len() == PASSPHRASE_GROUP_LEN),
                "passphrase {i}: group length"
            );
            assert!(
                s.bytes()
                    .filter(|b| *b != b'-')
                    .all(|b| PASSPHRASE_ALPHABET.contains(&b)),
                "passphrase {i}: alphabet"
            );
            used.extend(s.bytes().filter(|b| *b != b'-'));
            assert_eq!(
                password_problem(&p),
                None,
                "passphrase {i} passes the check"
            );
            seen.insert(s);
        }
        assert_eq!(seen.len(), 1000, "(c) all distinct");
        assert_eq!(used.len(), 32, "every character appears");
    }

    /// AC-M6-38-1: the passphrase of the kit generator always passes the check of entered
    /// passwords, so the GUI never blocks a passphrase Kestic made itself.
    #[test]
    fn ac_m6_38_1_generated_passphrases_pass_the_password_check() {
        for i in 0..1000 {
            let p = generate_passphrase().expect("passphrase");
            let s = std::str::from_utf8(p.expose()).expect("ASCII");
            assert_eq!(
                password::check_password(s),
                Ok(()),
                "AC-M6-38-1: passphrase {i} passes the check"
            );
        }
    }

    /// A password with an edge blank, a control character, too many bytes or none at all never
    /// reaches restic.
    #[test]
    fn unusable_passwords_are_named() {
        assert_eq!(password_problem(&text("")), Some(PasswordProblem::Empty));
        assert_eq!(
            password_problem(&text(" x")),
            Some(PasswordProblem::BlankAtEdge)
        );
        assert_eq!(
            password_problem(&text("x ")),
            Some(PasswordProblem::BlankAtEdge)
        );
        assert_eq!(
            password_problem(&text("x\u{3000}")),
            Some(PasswordProblem::BlankAtEdge)
        );
        assert_eq!(
            password_problem(&text("\u{feff}abc def")),
            Some(PasswordProblem::BlankAtEdge),
            "restic strips a leading byte order mark from a password file"
        );
        assert_eq!(
            password_problem(&text("a\nb")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text("a\0b")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text("a\tb")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text("a\u{85}b")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text(&"x".repeat(MAX_PASSWORD_BYTES + 1))),
            Some(PasswordProblem::TooLong)
        );
        assert_eq!(
            password_problem(&SecretText::from_bytes(vec![0xff, 0x41])),
            Some(PasswordProblem::NotUtf8)
        );
        assert_eq!(password_problem(&text("a b-ü")), None);
    }
}
