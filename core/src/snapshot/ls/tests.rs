// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// AC-M6-44-4 (b): a search hit is named relative to the backed-up folder.
#[test]
fn ac_m6_44_4_b_hit_paths_are_relative_to_the_source() {
    assert_eq!(
        path_in_source("/home/u", "/home/u/Dokumente/bericht.pdf"),
        "Dokumente/bericht.pdf"
    );
    assert_eq!(path_in_source("/home/u", "/home/u"), "u");
    assert_eq!(
        path_in_source("/home/u", "/home/u/"),
        "u",
        "a trailing slash never leaves an empty path"
    );
    assert_eq!(path_in_source("/home/u", "/home/u/docs/"), "docs");
    assert_eq!(
        path_in_source("/home/u", "/home/user2/x.txt"),
        "/home/user2/x.txt",
        "a folder that only starts like the source is outside it"
    );
    assert_eq!(path_in_source("/", "/etc/fstab"), "/etc/fstab");
    assert_eq!(path_in_source("", "/etc/fstab"), "/etc/fstab");
}

#[test]
fn snapshot_paths_are_normalised_or_refused() {
    assert_eq!(
        normalize_snapshot_path("/a//b/./c/").as_deref(),
        Ok("/a/b/c")
    );
    assert_eq!(normalize_snapshot_path("/").as_deref(), Ok("/"));
    assert_eq!(normalize_snapshot_path(""), Err(SnapshotPathError::Empty));
    assert!(matches!(
        normalize_snapshot_path("a/b"),
        Err(SnapshotPathError::Relative(_))
    ));
    assert!(matches!(
        normalize_snapshot_path("/a/../b"),
        Err(SnapshotPathError::ParentSegment(_))
    ));
    assert_eq!(
        normalize_snapshot_path("/a\0b"),
        Err(SnapshotPathError::Nul)
    );
}

#[test]
fn snapshot_ids_must_be_full() {
    assert!(validate_snapshot_id(&"ab12".repeat(16)).is_ok());
    assert!(validate_snapshot_id("ab12cd34").is_err());
    assert!(validate_snapshot_id("latest").is_err());
    assert!(validate_snapshot_id(&format!("-{}", "a".repeat(63))).is_err());
}

#[test]
fn start_dir_is_the_common_folder_of_the_paths() {
    assert_eq!(start_dir(&["/home/u/docs".into()]), "/home/u/docs");
    assert_eq!(
        start_dir(&["/home/u/docs".into(), "/home/u/pics".into()]),
        "/home/u"
    );
    assert_eq!(start_dir(&["/home/u".into(), "/media/x".into()]), "/");
    assert_eq!(start_dir(&[]), "/");
}

#[test]
fn path_segments_run_from_the_top() {
    assert_eq!(
        path_segments("/home/u"),
        vec![
            (String::new(), "/".to_string()),
            ("home".to_string(), "/home".to_string()),
            ("u".to_string(), "/home/u".to_string()),
        ]
    );
    assert_eq!(path_segments("/"), vec![(String::new(), "/".to_string())]);
}

fn node(name: &str, ty: &str, path: &str) -> String {
    format!(
        r#"{{"name":"{name}","type":"{ty}","path":"{path}","size":3,"mtime":"2026-11-03T10:00:00Z","uid":1000,"message_type":"node","struct_type":"node","future":1}}"#
    )
}

#[test]
fn collector_skips_the_folder_node_and_reads_entries() {
    let mut c = LsCollector::new("/src", u64::MAX);
    c.push_line(r#"{"id":"x","message_type":"snapshot","struct_type":"snapshot"}"#);
    c.push_line(&node("src", "dir", "/src"));
    c.push_line(&node("b.txt", "file", "/src/b.txt"));
    c.push_line(&node("a", "dir", "/src/a"));
    c.push_line("not json");
    let mut listing = c.finish();
    assert!(listing.dir_exists);
    let page = listing.entries.page(&Default::default());
    let names: Vec<&str> = page.items.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a", "b.txt"]);
    assert_eq!(page.items[1].size, Some(3));
}

#[test]
fn collector_reports_a_missing_folder_and_a_file_argument() {
    let mut missing = LsCollector::new("/nope", u64::MAX);
    missing.push_line(r#"{"id":"x","message_type":"snapshot"}"#);
    assert!(!missing.finish().dir_exists);

    let mut file = LsCollector::new("/src/a.txt", u64::MAX);
    file.push_line(&node("a.txt", "file", "/src/a.txt"));
    let listing = file.finish();
    assert!(!listing.dir_exists);
    assert_eq!(listing.entries.total(), 0);
}

#[test]
fn collector_lists_the_top_folder_without_a_folder_node() {
    let mut c = LsCollector::new("/", u64::MAX);
    c.push_line(&node("tmp", "dir", "/tmp"));
    let listing = c.finish();
    assert!(listing.dir_exists);
    assert_eq!(listing.entries.total(), 1);
}
