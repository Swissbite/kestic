// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The output of `restic key list --json` and the checks on it before a key is removed. The
//! parser fails closed: anything that is not exactly a list of well-formed keys with one
//! `current` entry is refused, so a removal never acts on a list it does not understand.

use serde::Deserialize;
use time::{
    Duration, PrimitiveDateTime, format_description::FormatItem, macros::format_description,
};

/// One key of the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEntry {
    /// 64 lower-case hex characters.
    pub id: String,
    pub user_name: String,
    pub host_name: String,
    /// As restic prints it: `YYYY-MM-DD HH:MM:SS` in the local time of the reading computer.
    pub created: String,
    /// The key that opened the repository for this listing.
    pub current: bool,
}

impl KeyEntry {
    /// `user@host`, for display and for recording with a recovery key.
    pub fn user_host(&self) -> String {
        format!("{}@{}", self.user_name, self.host_name)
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
        for entry in &raw {
            if !is_full_key_id(&entry.id) {
                return Err(KeyListError::MalformedId);
            }
            if !ids.insert(entry.id.as_str()) {
                return Err(KeyListError::DuplicateId);
            }
        }
        let current = raw.iter().filter(|e| e.current).count();
        if current != 1 {
            return Err(KeyListError::CurrentCount(current));
        }
        Ok(Self(
            raw.into_iter()
                .map(|e| KeyEntry {
                    id: e.id,
                    user_name: e.user_name,
                    host_name: e.host_name,
                    created: e.created,
                    current: e.current,
                })
                .collect(),
        ))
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
        self.0.iter().find(|e| e.id == id)
    }

    /// IDs of keys that are in this list but not in `before`.
    pub fn new_since(&self, before: &KeyList) -> Vec<&KeyEntry> {
        self.0
            .iter()
            .filter(|e| before.get(&e.id).is_none())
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
        assert_eq!(parsed.current().id, A);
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
