// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// Pre-0.17 snapshot JSON without `summary` fixture parses cleanly.
#[test]
fn ac_m0_02_5_parses_snapshot_fixture_without_summary() {
    let raw = include_str!("../../../tests/fixtures/snapshot_pre_0_17_no_summary.json");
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
    let raw =
        format!(r#"{{"id":"a1b2c3d4","time":"2026-11-21T16:56:25+01:00","summary":{summary}}}"#);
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
    let reversed =
        r#"{"backup_start":"2026-11-21T16:57:00+01:00","backup_end":"2026-11-21T16:56:00+01:00"}"#;
    assert_eq!(duration_of(reversed), None, "(c) end before start");
    let zero = r#"{"backup_start":"0001-01-01T00:00:00Z","backup_end":"0001-01-01T00:00:00Z","total_files_processed":3}"#;
    assert_eq!(duration_of(zero), None, "(c) restic's zero time is missing");
    let garbage = r#"{"backup_start":"yesterday","backup_end":"2026-11-21T16:56:00+01:00"}"#;
    assert_eq!(duration_of(garbage), None, "(c) unparseable start");
    let raw = include_str!("../../../tests/fixtures/snapshot_pre_0_17_no_summary.json");
    let old: Vec<ResticSnapshot> = serde_json::from_str(raw).expect("fixture");
    assert!(old[0].summary.is_none(), "(c) pre-0.17 has no summary");
}

#[test]
fn short_id_truncates_safely_on_char_boundaries() {
    assert_eq!(short_id(""), "");
    assert_eq!(short_id("abc123"), "abc123");
    assert_eq!(short_id("12345678"), "12345678");
    assert_eq!(
        short_id("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"),
        "abcdef01"
    );
    // Multi-byte UTF-8 characters must not panic on byte boundaries.
    assert_eq!(short_id("äöüÄÖÜßéxyz"), "äöüÄÖÜßé");
}
