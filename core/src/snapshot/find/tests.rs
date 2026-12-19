// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::snapshot::query_list::PageRequest;

fn snap(id: char, time: &str, tags: &[&str]) -> ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": id.to_string().repeat(64),
        "time": time,
        "tags": tags,
    }))
    .expect("snapshot JSON")
}

fn ids(snaps: &[ResticSnapshot]) -> Vec<char> {
    snaps
        .iter()
        .map(|s| s.id.as_str().chars().next().unwrap_or(' '))
        .collect()
}

#[test]
fn pattern_takes_the_text_literally_between_wildcards() {
    let pattern = |text| find_pattern(text).unwrap_or_default();
    assert_eq!(pattern("bericht.pdf"), "*bericht.pdf*");
    assert_eq!(pattern(r"a*b?c[d]\e"), r"*a\*b\?c\[d]\\e*");
    assert_eq!(
        pattern("/!x"),
        r"\!x*",
        "a leading «!» would negate the pattern"
    );
    assert_eq!(pattern("Steuern/2026"), "*Steuern/2026*");
    assert_eq!(pattern("../x"), "*../x*");
    assert_eq!(pattern("x/.."), "*x/..*");
}

#[test]
fn a_leading_slash_starts_a_segment() {
    let pattern = |text| find_pattern(text).unwrap_or_default();
    assert_eq!(pattern("/home/u/bericht.pdf"), "home/u/bericht.pdf*");
    assert_eq!(pattern("/.."), "..*");
    assert_eq!(pattern("/-dash"), "-dash*");
    assert_eq!(pattern("/!x"), r"\!x*");
    assert_eq!(pattern("a!b"), r"*a\!b*");
    assert_eq!(pattern("/"), "*");
}

#[test]
fn a_text_no_path_can_contain_has_no_pattern() {
    for text in ["a/../b", "a/./b", "a//b", "//a", "/../b"] {
        assert_eq!(find_pattern(text), None, "{text}");
    }
}

#[test]
fn many_snapshots_are_searched_in_batches() {
    let ids: Vec<String> = (0..2500).map(|i| format!("{i:064x}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let calls = find_calls(&refs, "*x*");
    assert_eq!(calls.len(), 3);
    let searched: Vec<&String> = calls
        .iter()
        .flat_map(|args| args.iter().skip_while(|a| *a != "--snapshot"))
        .filter(|a| !matches!(a.as_str(), "--snapshot" | "--" | "*x*"))
        .collect();
    assert_eq!(searched.len(), 2500, "every snapshot once");
    for args in &calls {
        let n = args.iter().filter(|a| *a == "--snapshot").count();
        assert!(n <= FIND_BATCH_SNAPSHOTS, "{n} snapshots in one call");
        assert_eq!(args.last().map(String::as_str), Some("*x*"));
    }
}

#[test]
fn search_text_must_not_be_blank_or_hold_nul() {
    assert_eq!(validate_search_text("  "), Err(FindTextError::Empty));
    assert_eq!(validate_search_text("a\0b"), Err(FindTextError::Nul));
    assert_eq!(validate_search_text(" a "), Ok(()));
    let long = "a".repeat(MAX_SEARCH_TEXT_BYTES);
    assert_eq!(validate_search_text(&long), Ok(()));
    assert_eq!(
        validate_search_text(&format!("{long}a")),
        Err(FindTextError::TooLong)
    );
}

#[test]
fn find_args_name_every_snapshot_and_ignore_case() {
    assert_eq!(
        find_args(&["aa", "bb"], "*x*"),
        [
            "find",
            "--no-lock",
            "--ignore-case",
            "--snapshot",
            "aa",
            "--snapshot",
            "bb",
            "--",
            "*x*"
        ]
    );
}

#[test]
fn scope_takes_the_snapshots_of_the_list_it_names() {
    let all = || {
        vec![
            snap('a', "2026-11-10T12:00:00Z", &["kestic:b1"]),
            snap('b', "2026-11-12T12:00:00Z", &["kestic:b1"]),
            snap('c', "2026-11-11T12:00:00Z", &["kestic-meta:b1"]),
            snap('d', "2026-11-11T12:00:00Z", &["kestic:b2"]),
            snap('e', "2026-11-11T12:00:00Z", &["kestic:b1", "kestic:b2"]),
            snap('f', "2026-11-11T12:00:00Z", &["daily"]),
            snap('9', "2026-11-11T12:00:00Z", &["kestic:x9"]),
        ]
    };
    let configured = ["b1", "b2"];
    let backup = |id: &str| FindScope::Backup {
        backup_id: id.to_string(),
    };
    assert_eq!(
        ids(&scope_snapshots(all(), &configured, &backup("b1"))),
        ['b', 'a']
    );
    assert_eq!(
        ids(&scope_snapshots(all(), &configured, &backup("b2"))),
        ['d']
    );
    assert_eq!(
        ids(&scope_snapshots(all(), &configured, &FindScope::Unassigned)),
        ['f', 'e']
    );
    let orphaned = FindScope::Orphaned {
        backup_id: "x9".to_string(),
    };
    assert_eq!(ids(&scope_snapshots(all(), &configured, &orphaned)), ['9']);
    assert!(scope_snapshots(all(), &configured, &backup("zz")).is_empty());
}

fn collect(output: &str, limit_bytes: u64) -> FindResult {
    let snaps = vec![
        snap('b', "2026-11-12T12:00:00Z", &["kestic:b1"]),
        snap('a', "2026-11-10T12:00:00Z", &["kestic:b1"]),
    ];
    let mut c = FindCollector::new(&snaps, Some("b1"), limit_bytes);
    c.read(&mut output.as_bytes()).expect("find output parses");
    c.finish()
}

#[test]
fn collector_sorts_newest_snapshot_first_then_by_path() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let x = "x".repeat(64);
    let output = format!(
        r#"[{{"matches":[{{"path":"/s/z.pdf","type":"file","size":3,"future":1}}],"hits":1,"snapshot":"{a}"}},
           {{"matches":[{{"path":"/s/y.pdf","type":"file","size":4}},{{"path":"/s/d","type":"dir"}}],"hits":2,"snapshot":"{b}","new":[1]}},
           {{"matches":[{{"path":"/s/q.pdf","type":"file"}}],"hits":1,"snapshot":"{x}"}},
           {{"matches":null,"hits":0,"snapshot":"{a}"}}]"#
    );
    let mut result = collect(&output, u64::MAX);
    assert_eq!(result.snapshots_matched, 2);
    let page = result.page(&PageRequest::default());
    let seen: Vec<(char, &str)> = page
        .items
        .iter()
        .map(|h| (h.snapshot_id.chars().next().unwrap_or(' '), h.path.as_str()))
        .collect();
    assert_eq!(seen, [('b', "/s/d"), ('b', "/s/y.pdf"), ('a', "/s/z.pdf")]);
    assert_eq!(page.items[0].size, None);
    assert_eq!(page.items[1].size, Some(4));
    assert_eq!(page.items[2].snapshot_time, "2026-11-10T12:00:00Z");
    assert_eq!(page.items[2].backup_id.as_deref(), Some("b1"));
}

#[test]
fn collector_reads_no_hits_and_counts_a_list_over_the_limit() {
    let mut none = collect("[]\n", u64::MAX);
    assert_eq!(none.total(), 0);
    assert_eq!(none.snapshots_matched, 0);
    assert!(!none.page(&PageRequest::default()).too_large);

    let a = "a".repeat(64);
    let output = format!(
        r#"[{{"matches":[{{"path":"/1"}},{{"path":"/2"}},{{"path":"/3"}}],"snapshot":"{a}"}}]"#
    );
    let mut over = collect(&output, 2 * (ENTRY_OVERHEAD_BYTES + 2));
    assert_eq!(over.total(), 3);
    assert_eq!(over.snapshots_matched, 1);
    assert!(over.too_large());
    assert!(over.page(&PageRequest::default()).items.is_empty());
}

#[test]
fn collector_refuses_output_that_is_no_array() {
    let snaps = vec![snap('a', "2026-11-10T12:00:00Z", &["kestic:b1"])];
    let mut c = FindCollector::new(&snaps, Some("b1"), u64::MAX);
    assert!(c.read(&mut b"{\"x\":1}".as_slice()).is_err());
}

#[test]
fn hits_open_in_the_folder_that_contains_them() {
    let hit = |path: &str| FindHit {
        snapshot_id: String::new(),
        snapshot_time: String::new(),
        path: path.to_string(),
        entry_type: "file".to_string(),
        size: None,
        backup_id: None,
    };
    assert_eq!(hit("/home/u/a/bericht.pdf").folder(), "/home/u/a");
    assert_eq!(hit("/top").folder(), "/");
}
