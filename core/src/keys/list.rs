// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The output of `restic key list --json` and the checks on it before a key is removed. The
//! parser fails closed: anything that is not exactly a list of well-formed keys with one
//! `current` entry is refused, so a removal never acts on a list it does not understand.

use crate::model::ModelError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Borrow;
use std::fmt;
use std::str::FromStr;
use time::{
    Duration, PrimitiveDateTime, format_description::FormatItem, macros::format_description,
};

/// Validated 64-character lowercase hexadecimal restic key identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyId(String);

impl KeyId {
    /// Parses a full 64-character lowercase hex restic key ID.
    pub fn parse(raw: impl Into<String>) -> Result<Self, ModelError> {
        let raw = raw.into();
        if is_full_key_id(&raw) {
            Ok(Self(raw))
        } else {
            Err(ModelError::InvalidDestination(format!(
                "invalid key ID '{raw}': expected 64 lowercase hex characters"
            )))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Short display form: first 8 characters followed by an ellipsis (`…`).
    pub fn short(&self) -> String {
        format!("{}…", &self.0[..8])
    }
}

impl AsRef<str> for KeyId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for KeyId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for KeyId {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for KeyId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for KeyId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(raw).map_err(serde::de::Error::custom)
    }
}

/// Structured owner (`user` and `host`) of a restic repository key.
///
/// Serializes as `"user@host"` for TOML and D-Bus wire compatibility. Because `host` cannot
/// contain `@`, parsing at the last `@` round-trips losslessly even when `user` contains `@`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyOwner {
    user: String,
    host: String,
}

impl KeyOwner {
    /// Creates a structured key owner; rejects `@` inside `host` and empty/blank `user`+`host`.
    pub fn new(user: impl Into<String>, host: impl Into<String>) -> Result<Self, ModelError> {
        let user = user.into();
        let host = host.into();
        if host.contains('@') {
            return Err(ModelError::InvalidDestination(format!(
                "invalid key owner host '{host}': host must not contain '@'"
            )));
        }
        if user.trim().is_empty() && host.trim().is_empty() {
            return Err(ModelError::InvalidDestination(
                "invalid key owner: user and host must not both be empty".to_string(),
            ));
        }
        Ok(Self { user, host })
    }

    /// Parses a serialized `"user@host"` string at its last `@`.
    pub fn parse(raw: &str) -> Result<Self, ModelError> {
        let Some((user, host)) = raw.rsplit_once('@') else {
            return Err(ModelError::InvalidDestination(format!(
                "invalid key owner '{raw}': expected 'user@host'"
            )));
        };
        Self::new(user, host)
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn host(&self) -> &str {
        &self.host
    }
}

impl fmt::Display for KeyOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.user, self.host)
    }
}

impl FromStr for KeyOwner {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for KeyOwner {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for KeyOwner {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// One key of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEntry {
    /// 64 lower-case hex characters.
    pub id: KeyId,
    /// Structured `{ user, host }` owner of the key.
    pub owner: KeyOwner,
    /// As restic prints it: `YYYY-MM-DD HH:MM:SS` in the local time of the reading computer.
    pub created: String,
    /// The key that opened the repository for this listing.
    pub current: bool,
}

impl KeyEntry {
    /// `user@host`, for display and for recording with a recovery key.
    pub fn user_host(&self) -> String {
        self.owner.to_string()
    }
}

/// A key list with exactly one `current` entry and distinct, well-formed IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyList(Vec<KeyEntry>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    current: bool,
    id: String,
    #[serde(rename = "userName")]
    user_name: String,
    #[serde(rename = "hostName")]
    host_name: String,
    created: String,
}

/// Why a key list was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyListError {
    #[error("the key list is no JSON list of keys")]
    NotAList,
    #[error("the key list has {0} keys marked current")]
    CurrentCount(usize),
    #[error("the key list has a malformed key ID")]
    MalformedId,
    #[error("the key list names a key ID twice")]
    DuplicateId,
    #[error("the key list has a malformed key owner")]
    MalformedOwner,
}

/// Whether `id` is a full key ID: exactly 64 lower-case hex characters.
pub(super) fn is_full_key_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl KeyList {
    /// Parses the standard output of `restic key list --json`. The whole output must be the
    /// list; trailing text, an object (restic's error message), a missing field, an unknown
    /// field, a malformed or repeated ID and any count of `current` entries but one are refused.
    pub fn parse(stdout: &str) -> Result<Self, KeyListError> {
        let raw: Vec<RawEntry> =
            serde_json::from_str(stdout.trim_end()).map_err(|_| KeyListError::NotAList)?;
        let mut ids = std::collections::BTreeSet::new();
        let mut parsed = Vec::with_capacity(raw.len());
        let mut current = 0usize;
        for entry in raw {
            let id = KeyId::parse(entry.id).map_err(|_| KeyListError::MalformedId)?;
            if !ids.insert(id.clone()) {
                return Err(KeyListError::DuplicateId);
            }
            let owner = KeyOwner::new(entry.user_name, entry.host_name)
                .map_err(|_| KeyListError::MalformedOwner)?;
            if entry.current {
                current += 1;
            }
            parsed.push(KeyEntry {
                id,
                owner,
                created: entry.created,
                current: entry.current,
            });
        }
        if current != 1 {
            return Err(KeyListError::CurrentCount(current));
        }
        Ok(Self(parsed))
    }

    /// All keys.
    pub fn entries(&self) -> &[KeyEntry] {
        &self.0
    }

    /// The key that opened the repository.
    pub fn current(&self) -> &KeyEntry {
        self.0
            .iter()
            .find(|e| e.current)
            .expect("parse guarantees one current key")
    }

    /// The key with exactly this ID.
    pub fn get(&self, id: &str) -> Option<&KeyEntry> {
        self.0.iter().find(|e| e.id.as_str() == id)
    }

    /// IDs of keys that are in this list but not in `before`.
    pub fn new_since(&self, before: &KeyList) -> Vec<&KeyEntry> {
        self.0
            .iter()
            .filter(|e| before.get(e.id.as_str()).is_none())
            .collect()
    }
}

const CREATED_FORMAT: &[FormatItem<'static>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");

/// Whether two `created` strings of `key list` can be the same moment read in two time zones:
/// both parse as `YYYY-MM-DD HH:MM:SS`, and they differ by a multiple of 15 minutes of at most
/// 14 hours (zones with :30 and :45 offsets included). Anything else is refused.
pub fn created_plausible(recorded: &str, listed: &str) -> bool {
    let (Ok(a), Ok(b)) = (
        PrimitiveDateTime::parse(recorded, CREATED_FORMAT),
        PrimitiveDateTime::parse(listed, CREATED_FORMAT),
    ) else {
        return false;
    };
    let difference = (a - b).abs();
    difference <= Duration::hours(14) && difference.whole_seconds() % (15 * 60) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn entry(id: &str, current: bool) -> String {
        format!(
            r#"{{"current":{current},"id":"{id}","userName":"u","hostName":"h","created":"2026-11-27 20:50:14"}}"#
        )
    }

    fn list(entries: &[String]) -> String {
        format!("[{}]", entries.join(","))
    }

    #[test]
    fn parses_a_well_formed_list() {
        let parsed = KeyList::parse(&list(&[entry(A, true), entry(B, false)])).expect("list");
        assert_eq!(parsed.current().id.as_str(), A);
        assert_eq!(
            parsed.get(B).map(KeyEntry::user_host).as_deref(),
            Some("u@h")
        );
    }

    /// AC-M6-02-13: the parser fails closed on every malformed list.
    #[test]
    fn ac_m6_02_13_list_parser_fails_closed() {
        let cases = [
            ("no current", list(&[entry(A, false), entry(B, false)])),
            ("two current", list(&[entry(A, true), entry(B, true)])),
            (
                "missing field",
                format!(r#"[{{"current":true,"id":"{A}","userName":"u","created":"x"}}]"#),
            ),
            (
                "restic error object",
                r#"{"message_type":"exit_error","code":12,"message":"wrong password"}"#.to_owned(),
            ),
            (
                "trailing text",
                format!("{} extra", list(&[entry(A, true)])),
            ),
            ("63 characters", list(&[entry(&A[1..], true)])),
            ("65 characters", list(&[entry(&format!("{A}a"), true)])),
            ("upper case", list(&[entry(&A.to_uppercase(), true)])),
            ("duplicate", list(&[entry(A, true), entry(A, false)])),
        ];
        for (what, text) in cases {
            assert!(KeyList::parse(&text).is_err(), "{what} must be refused");
        }
    }

    /// AC-M6-02-13 (b): `created` is plausible only for a whole number of 15-minute steps within
    /// ±14 hours; any other form fails closed.
    #[test]
    fn ac_m6_02_13_created_plausibility() {
        let base = "2026-11-27 12:00:00";
        for ok in [
            base,
            "2026-11-27 17:30:00",
            "2026-11-27 17:45:00",
            "2026-11-27 02:30:00",
            "2026-11-28 02:00:00",
        ] {
            assert!(created_plausible(base, ok), "{ok} plausible");
        }
        for refused in [
            "2026-11-27 12:07:00",
            "2026-11-28 02:15:00",
            "2026-11-26 21:45:00",
            "2026-11-29 12:00:00",
            "not a date",
            "2026-11-27 12:00:00.5",
            "2026-11-27T12:00:00Z",
        ] {
            assert!(!created_plausible(base, refused), "{refused} refused");
        }
    }
}
