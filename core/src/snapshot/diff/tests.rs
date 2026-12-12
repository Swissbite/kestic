// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::snapshot::query_list::PageFilter;

#[test]
fn modifiers_map_to_change_kinds() {
    assert_eq!(change_of_modifier("+"), Some(SnapshotChange::Added));
    assert_eq!(change_of_modifier("-"), Some(SnapshotChange::Removed));
    assert_eq!(change_of_modifier("M"), Some(SnapshotChange::Modified));
    assert_eq!(change_of_modifier("U"), None);
    assert_eq!(change_of_modifier("T"), Some(SnapshotChange::TypeChanged));
    assert_eq!(change_of_modifier("?"), Some(SnapshotChange::Bitrot));
    assert_eq!(change_of_modifier("M?"), Some(SnapshotChange::Bitrot));
    assert_eq!(change_of_modifier("TU"), Some(SnapshotChange::TypeChanged));
    assert_eq!(change_of_modifier("MU"), Some(SnapshotChange::Modified));
    assert_eq!(change_of_modifier(""), None);
    assert_eq!(change_of_modifier("X"), None);
}

#[test]
fn diff_args_compare_the_two_snapshots_without_lock() {
    assert_eq!(diff_args("aaa", "bbb"), ["diff", "--no-lock", "aaa", "bbb"]);
}

const STATS: &str = r#"{"message_type":"statistics","source_snapshot":"a","target_snapshot":"b","changed_files":1,"added":{"files":1,"dirs":1,"others":0,"data_blobs":1,"tree_blobs":11,"bytes":4770},"removed":{"files":1,"dirs":0,"others":0,"data_blobs":2,"tree_blobs":10,"bytes":4358}}"#;

/// AC-M4-02-2: `diff` JSON with an unknown field, an unknown message type and an unknown
/// modifier (a) gives the changes without error, and (b) ignores what it does not know.
#[test]
fn ac_m4_02_2_unknown_fields_and_message_types_are_ignored() {
    let mut c = DiffCollector::new(u64::MAX);
    c.push_line(
        r#"{"message_type":"change","path":"/s/docs/c.txt","modifier":"-","future":{"x":1}}"#,
    );
    c.push_line(r#"{"message_type":"change","path":"/s/docs/a.txt","modifier":"M"}"#);
    c.push_line(r#"{"message_type":"progress","percent_done":0.5}"#);
    c.push_line(r#"{"message_type":"change","path":"/s/docs/z.txt","modifier":"Z"}"#);
    c.push_line(r#"{"message_type":"change","path":"/s/new/","modifier":"+","size":3}"#);
    c.push_line("not json at all");
    c.push_line(STATS);
    let mut result = c.finish();
    let page = result.page(&PageRequest::default());
    let changes: Vec<(&str, SnapshotChange)> = page
        .items
        .iter()
        .map(|c| (c.path.as_str(), c.change))
        .collect();
    assert_eq!(
        changes,
        [
            ("/s/docs/a.txt", SnapshotChange::Modified),
            ("/s/docs/c.txt", SnapshotChange::Removed),
            ("/s/new/", SnapshotChange::Added),
        ],
        "(a) the known changes, sorted by path"
    );
    assert_eq!(
        page.total, 3,
        "(b) the unknown modifier and lines are left out"
    );
    assert_eq!(
        result.counts,
        DiffCounts {
            added_files: 1,
            removed_files: 1,
            changed_files: 1,
            bytes_added: 4770,
            bytes_removed: 4358,
        },
        "(a) the counts of the statistics line, its unknown fields ignored"
    );
    assert!(!result.identical());
}

/// restic reports a file whose content changed while its metadata stayed the same as
/// `M?`; it is listed, so the snapshots are not identical.
#[test]
fn bitrot_is_listed_and_not_identical() {
    let mut c = DiffCollector::new(u64::MAX);
    c.push_line(r#"{"message_type":"change","path":"/f","modifier":"M?"}"#);
    c.push_line(
        r#"{"message_type":"statistics","changed_files":1,"added":{"files":0,"bytes":0},"removed":{"files":0,"bytes":0}}"#,
    );
    let mut result = c.finish();
    let page = result.page(&PageRequest::default());
    assert_eq!(
        page.items,
        [DiffChange {
            path: "/f".to_string(),
            change: SnapshotChange::Bitrot,
        }]
    );
    assert!(!result.identical());
}

/// A change restic counts but Kestic cannot list never reads as «no differences».
#[test]
fn counted_changes_without_lines_are_not_identical() {
    let mut c = DiffCollector::new(u64::MAX);
    c.push_line(r#"{"message_type":"change","path":"/f","modifier":"Z"}"#);
    c.push_line(
        r#"{"message_type":"statistics","changed_files":1,"added":{"files":0,"bytes":0},"removed":{"files":0,"bytes":0}}"#,
    );
    let result = c.finish();
    assert_eq!(result.total(), 0);
    assert!(!result.identical());
}

#[test]
fn only_statistics_means_identical() {
    let mut c = DiffCollector::new(u64::MAX);
    c.push_line(
        r#"{"message_type":"statistics","changed_files":0,"added":{"files":0,"bytes":0},"removed":{"files":0,"bytes":0}}"#,
    );
    let result = c.finish();
    assert!(result.identical());
    assert_eq!(result.counts, DiffCounts::default());
}

#[test]
fn kinds_filter_picks_the_changes_of_one_kind() {
    let mut c = DiffCollector::new(u64::MAX);
    for (path, m) in [("/a", "+"), ("/b", "-"), ("/c", "+"), ("/d", "M")] {
        c.push_line(&format!(
            r#"{{"message_type":"change","path":"{path}","modifier":"{m}"}}"#
        ));
    }
    let mut result = c.finish();
    let page = result.page(&PageRequest {
        filter: PageFilter {
            text: String::new(),
            kinds: vec!["added".to_string()],
        },
        ..PageRequest::default()
    });
    let paths: Vec<&str> = page.items.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["/a", "/c"]);
    assert_eq!(page.matched, 2);
    assert_eq!(page.total, 4);
}
