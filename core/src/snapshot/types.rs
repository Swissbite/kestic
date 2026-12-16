// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Core restic snapshot JSON types, tag helpers, size calculation, and sorting.

use crate::model::ModelError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Borrow;
use std::fmt;
use std::str::FromStr;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Minimum length of an abbreviated restic snapshot ID (8-char short ID).
const MIN_SNAPSHOT_ID_LEN: usize = 8;
/// Full length of a SHA-256 restic snapshot ID.
const FULL_SNAPSHOT_ID_LEN: usize = 64;

/// Returns at most the first 8 Unicode scalar values of an identifier (snapshot, key, or
/// repository ID) without allocating.
pub fn short_id(id: &str) -> &str {
    match id.char_indices().nth(MIN_SNAPSHOT_ID_LEN) {
        Some((end, _)) => &id[..end],
        None => id,
    }
}

fn is_lowercase_hex(raw: &str) -> bool {
    raw.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Validated restic snapshot identifier (8..=64 lowercase hexadecimal characters; full IDs are 64).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnapshotId(String);

impl SnapshotId {
    /// Parses a full or abbreviated restic snapshot ID (8..=64 lowercase hex characters).
    pub fn parse(raw: impl Into<String>) -> Result<Self, ModelError> {
        let raw = raw.into();
        if (MIN_SNAPSHOT_ID_LEN..=FULL_SNAPSHOT_ID_LEN).contains(&raw.len())
            && is_lowercase_hex(&raw)
        {
            Ok(Self(raw))
        } else {
            Err(ModelError::InvalidBackup(format!(
                "invalid snapshot ID '{raw}': expected 8..=64 lowercase hex characters"
            )))
        }
    }

    /// Parses a full 64-character lowercase hex restic snapshot ID.
    pub fn parse_full(raw: impl Into<String>) -> Result<Self, ModelError> {
        let raw = raw.into();
        if raw.len() == FULL_SNAPSHOT_ID_LEN && is_lowercase_hex(&raw) {
            Ok(Self(raw))
        } else {
            Err(ModelError::InvalidBackup(format!(
                "invalid full snapshot ID '{raw}': expected 64 lowercase hex characters"
            )))
        }
    }

    /// Returns the identifier as `&str`.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the 8-character short prefix of this snapshot ID.
    pub fn short(&self) -> &str {
        &self.0[..MIN_SNAPSHOT_ID_LEN]
    }

    /// Whether this snapshot ID is a full 64-character hex ID.
    pub fn is_full(&self) -> bool {
        self.0.len() == FULL_SNAPSHOT_ID_LEN
    }

    /// Whether this snapshot ID starts with `prefix`.
    pub fn starts_with(&self, prefix: &Self) -> bool {
        self.0.starts_with(prefix.as_str())
    }
}

impl AsRef<str> for SnapshotId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for SnapshotId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for SnapshotId {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for SnapshotId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SnapshotId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(raw).map_err(serde::de::Error::custom)
    }
}

/// Tag prefix of the snapshots of a backup (`kestic:<backup-id>`).
pub const BACKUP_TAG_PREFIX: &str = "kestic:";
/// Tag prefix of metadata snapshots (`kestic-meta:<backup-id>`).
pub(crate) const META_TAG_PREFIX: &str = "kestic-meta:";

pub(crate) fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Optional snapshot summary introduced in restic 0.17+.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SnapshotSummary {
    pub total_bytes_processed: Option<u64>,
    pub total_files_processed: Option<u64>,
    /// Data newly written to the repository by this snapshot.
    #[serde(default)]
    pub data_added: Option<u64>,
    /// When restic started reading the sources (RFC 3339).
    #[serde(default)]
    pub(crate) backup_start: Option<String>,
    /// When restic finished the snapshot (RFC 3339).
    #[serde(default)]
    pub(crate) backup_end: Option<String>,
}

impl SnapshotSummary {
    /// A time restic wrote, or `None` when it does not parse or is restic's zero time
    /// (`0001-01-01T00:00:00Z`, which `rewrite --snapshot-summary` leaves in the summary).
    fn recorded_time(text: &str) -> Option<OffsetDateTime> {
        let time = OffsetDateTime::parse(text, &Rfc3339).ok()?;
        (time.year() > 1).then_some(time)
    }

    /// Seconds between `backup_start` and `backup_end`, rounded to whole seconds. `None` when a
    /// time is missing or unparseable or the end lies before the start.
    pub fn duration_seconds(&self) -> Option<u64> {
        let start = Self::recorded_time(self.backup_start.as_deref()?)?;
        let end = Self::recorded_time(self.backup_end.as_deref()?)?;
        let nanos = u64::try_from((end - start).whole_nanoseconds()).ok()?;
        Some(nanos.saturating_add(500_000_000) / 1_000_000_000)
    }
}

/// Tolerant representation of a restic snapshot JSON entry.
/// Unknown fields are ignored and `summary` is optional.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ResticSnapshot {
    pub id: SnapshotId,
    pub short_id: Option<String>,
    pub time: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub paths: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tags: Vec<String>,
    pub hostname: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub uid: Option<u32>,
    pub(crate) program_version: Option<String>,
    pub original: Option<String>,
    pub summary: Option<SnapshotSummary>,
}

/// Size shown for a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotSize {
    /// Data newly written to the repository (`data_added`).
    NewData(u64),
    /// Data read for the snapshot (`total_bytes_processed`), when the summary lacks
    /// `data_added`.
    Processed(u64),
    /// No summary (older restic versions, foreign snapshots); never computed with `stats`.
    Unknown,
}

impl SnapshotSize {
    /// The size from the summary fields `data_added` and `total_bytes_processed`.
    pub fn from_summary(data_added: Option<u64>, total_bytes_processed: Option<u64>) -> Self {
        match (data_added, total_bytes_processed) {
            (Some(bytes), _) => Self::NewData(bytes),
            (None, Some(bytes)) => Self::Processed(bytes),
            (None, None) => Self::Unknown,
        }
    }
}

impl ResticSnapshot {
    /// Size shown for the snapshot.
    pub fn size(&self) -> SnapshotSize {
        let summary = self.summary.as_ref();
        SnapshotSize::from_summary(
            summary.and_then(|s| s.data_added),
            summary.and_then(|s| s.total_bytes_processed),
        )
    }

    /// Backup IDs named by `kestic:<id>` tags, in tag order. A tag without an ID names none.
    pub(crate) fn backup_ids(&self) -> impl Iterator<Item = &str> {
        self.tags
            .iter()
            .filter_map(|t| t.strip_prefix(BACKUP_TAG_PREFIX))
            .filter(|id| !id.is_empty())
    }

    /// Backup IDs named by `kestic-meta:<id>` tags. A tag without an ID names none.
    pub(crate) fn meta_backup_ids(&self) -> impl Iterator<Item = &str> {
        self.tags
            .iter()
            .filter_map(|t| t.strip_prefix(META_TAG_PREFIX))
            .filter(|id| !id.is_empty())
    }

    /// The configured backup this snapshot belongs to: its one `kestic:<id>` ID, when that
    /// backup is configured. A metadata snapshot, and one tagged with more than one backup ID,
    /// belongs to none.
    pub fn assigned_backup(&self, configured: &[&str]) -> Option<&str> {
        if self.is_meta() {
            return None;
        }
        self.unique_backup_id().filter(|id| configured.contains(id))
    }

    /// The one backup ID the `kestic:<id>` tags name; `None` without one or with several.
    pub(crate) fn unique_backup_id(&self) -> Option<&str> {
        let mut ids = self.backup_ids();
        let first = ids.next()?;
        ids.all(|id| id == first).then_some(first)
    }

    /// Whether this is a metadata snapshot (`kestic-meta:<id>`).
    pub(crate) fn is_meta(&self) -> bool {
        self.meta_backup_ids().next().is_some()
    }

    pub(super) fn parsed_time(&self) -> Option<OffsetDateTime> {
        OffsetDateTime::parse(&self.time, &Rfc3339).ok()
    }
}

/// Sorts snapshots newest first. restic lists them oldest first, so snapshots whose time does
/// not parse keep that order reversed and go to the end.
pub fn sort_newest_first(snapshots: &mut [ResticSnapshot]) {
    snapshots.reverse();
    snapshots.sort_by(|a, b| match (a.parsed_time(), b.parsed_time()) {
        (Some(ta), Some(tb)) => tb.cmp(&ta),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

#[cfg(test)]
mod tests;
