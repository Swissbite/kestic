// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Tolerant restic snapshot JSON parser.

pub mod diff;
pub mod find;
pub mod list;
pub mod ls;
pub mod presence;
pub mod query_list;

use serde::{Deserialize, Deserializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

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
    pub id: String,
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

    fn parsed_time(&self) -> Option<OffsetDateTime> {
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
mod tests {
    use super::*;

    /// Pre-0.17 snapshot JSON without `summary` fixture parses cleanly.
    #[test]
    fn ac_m0_02_5_parses_snapshot_fixture_without_summary() {
        let raw = include_str!("../tests/fixtures/snapshot_pre_0_17_no_summary.json");
        let snapshots: Vec<ResticSnapshot> =
            serde_json::from_str(raw).expect("fixture JSON should parse");
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].short_id.as_deref(), Some("c3d4e5f6"));
        assert_eq!(
            snapshots[0].program_version.as_deref(),
            Some("restic 0.16.4")
        );
        assert!(
            snapshots[0].summary.is_none(),
            "pre-0.17 fixture must not contain a summary field"
        );
    }

    fn snapshot_with(summary: &str) -> ResticSnapshot {
        let raw = format!(r#"{{"id":"a","time":"2026-11-21T16:56:25+01:00","summary":{summary}}}"#);
        serde_json::from_str(&raw).expect("snapshot JSON")
    }

    fn duration_of(summary: &str) -> Option<u64> {
        snapshot_with(summary).summary?.duration_seconds()
    }

    /// AC-M6-50-2 (b): the duration comes from `backup_start` and `backup_end` of the summary.
    #[test]
    fn ac_m6_50_2_b_duration_is_the_time_between_start_and_end() {
        let both = r#"{"backup_start":"2026-11-21T16:56:00+01:00","backup_end":"2026-11-21T16:57:05.4+01:00"}"#;
        assert_eq!(duration_of(both), Some(65), "(b) rounded to seconds");
        let sub_second = r#"{"backup_start":"2026-11-21T16:56:25.0+01:00","backup_end":"2026-11-21T16:56:25.6+01:00"}"#;
        assert_eq!(duration_of(sub_second), Some(1), "(b) 0.6 s rounds up");
        let zones =
            r#"{"backup_start":"2026-11-21T16:56:00+01:00","backup_end":"2026-11-21T15:56:30Z"}"#;
        assert_eq!(duration_of(zones), Some(30), "(b) across offsets");
    }

    /// AC-M6-50-2 (c): without both usable times there is no duration.
    #[test]
    fn ac_m6_50_2_c_no_duration_without_usable_times() {
        let only_start = r#"{"backup_start":"2026-11-21T16:56:00+01:00"}"#;
        assert_eq!(duration_of(only_start), None, "(c) end missing");
        assert_eq!(duration_of("{}"), None, "(c) both missing");
        let reversed = r#"{"backup_start":"2026-11-21T16:57:00+01:00","backup_end":"2026-11-21T16:56:00+01:00"}"#;
        assert_eq!(duration_of(reversed), None, "(c) end before start");
        let zero = r#"{"backup_start":"0001-01-01T00:00:00Z","backup_end":"0001-01-01T00:00:00Z","total_files_processed":3}"#;
        assert_eq!(duration_of(zero), None, "(c) restic's zero time is missing");
        let garbage = r#"{"backup_start":"yesterday","backup_end":"2026-11-21T16:56:00+01:00"}"#;
        assert_eq!(duration_of(garbage), None, "(c) unparseable start");
        let raw = include_str!("../tests/fixtures/snapshot_pre_0_17_no_summary.json");
        let old: Vec<ResticSnapshot> = serde_json::from_str(raw).expect("fixture");
        assert!(old[0].summary.is_none(), "(c) pre-0.17 has no summary");
    }
}
