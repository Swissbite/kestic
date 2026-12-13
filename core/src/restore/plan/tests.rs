// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn sel(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| (*p).to_string()).collect()
}

#[test]
fn includes_keep_an_exclamation_mark() {
    let plan = plan_restore(
        SnapshotId::parse("a1b2c3d4").expect("snapshot id"),
        &sel(&["/d/!x", "/d/a!b"]),
        EntryKind::Dir,
        RestoreTargetKind::NewFolder,
    )
    .expect("plan");
    assert_eq!(plan.folder, "/d");
    assert_eq!(plan.includes, [r"--include=/!x", r"--include=/a!b"]);
}

#[test]
fn a_selection_over_the_argument_limit_offers_its_folder() {
    let fits: Vec<String> = (0..1000).map(|i| format!("/home/u/d/f{i:04}")).collect();
    assert_eq!(
        folder_instead_of_large(&fits),
        None,
        "a thousand short paths fit"
    );
    let long: Vec<String> = (0..40_000).map(|i| format!("/home/u/d/f{i:05}")).collect();
    assert_eq!(
        folder_instead_of_large(&long).as_deref(),
        Some("/home/u/d"),
        "beyond the limit: their folder"
    );
}

#[test]
fn common_folder_lies_above_the_first_path() {
    assert_eq!(common_folder(&sel(&["/a/b"])), "/a");
    assert_eq!(common_folder(&sel(&["/a/b/c", "/a/b/d"])), "/a/b");
    assert_eq!(common_folder(&sel(&["/a/b", "/x"])), "/");
    assert_eq!(common_folder(&sel(&["/a"])), "/");
    assert_eq!(common_folder(&[]), "/");
}

#[test]
fn selection_drops_nested_and_duplicate_entries() {
    assert_eq!(
        normalize_selection(&sel(&["/a/b/", "/a", "/a/b/c", "/x", "/x"])).expect("ok"),
        sel(&["/a", "/x"])
    );
    assert_eq!(
        normalize_selection(&sel(&["/ab", "/a"])).expect("ok"),
        sel(&["/a", "/ab"])
    );
    assert_eq!(
        normalize_selection(&sel(&["/a", "/a b", "/a/c"])).expect("ok"),
        sel(&["/a", "/a b"])
    );
    assert!(
        normalize_selection(&sel(&["/a", "/"]))
            .expect("ok")
            .is_empty()
    );
}

#[test]
fn restore_lines_are_parsed() {
    assert_eq!(
        parse_restore_line(
            r#"{"message_type":"verbose_status","action":"restored","item":"/a","size":2}"#
        ),
        RestoreLine::Item(RestoreItem {
            action: "restored".into(),
            item: "/a".into(),
            size: 2
        })
    );
    let RestoreLine::Summary(s) = parse_restore_line(r#"{"message_type":"summary"}"#) else {
        panic!("summary");
    };
    assert!(s.is_empty());
    let RestoreLine::Status(st) = parse_restore_line(
        r#"{"message_type":"status","percent_done":0.5,"total_bytes":10,"bytes_restored":5}"#,
    ) else {
        panic!("status");
    };
    assert_eq!(st.bytes_done, Some(5));
    assert_eq!(parse_restore_line("noise"), RestoreLine::Other);
}

/// AC-M4-05-17 (a): `..`, relative, empty, and NUL-bearing paths are rejected before restic runs.
#[test]
fn ac_m4_05_17_a_invalid_paths_are_refused() {
    use crate::snapshot::ls::normalize_snapshot_path;
    for bad in ["/src/../x", "rel/x", "", "/src/a\0b"] {
        assert!(
            normalize_selection(&[bad.to_string()]).is_err(),
            "(a) selection must reject {bad:?}"
        );
        assert!(
            normalize_snapshot_path(bad).is_err(),
            "(a) target/folder must reject {bad:?}"
        );
    }
}
