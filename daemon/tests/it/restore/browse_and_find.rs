// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S03 browsing a snapshot (`ls` query, paging, filtering, cancel) and M4-S04 searching the
//! snapshots of a backup (`find` query, literal handling, scope isolation) over D-Bus against
//! real restic with temp repos.

use crate::common::daemon_rig::DaemonRig;
use crate::common::fixtures::{
    BIG_TREE_MATCHES, BIG_TREE_OTHER_CASE, RawSnapshot, VariantFixture, add_local_destination,
    backup_dir, big_page, for_each_variant_with, restic_find_paths, restic_ls_nodes, small_tree,
    wait_query, write_file,
};
use crate::common::isolation::{ResticVariant, run_isolated_test};
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::snapshot::ls::path_segments;
use kestic_daemon::dbus_api::{
    BackendSecrets, FindResultDto, FindScope, LsEntryDto, LsResultDto, PageFilter,
    SnapshotQueryPage, SnapshotQueryRequest, SnapshotQueryResultDto, SnapshotQueryStatusDto,
};
use kestic_test_support::repo_template::{copy_big_tree_template_repo, set_snapshot_tags};
use kestic_test_support::wait::{try_poll_every, wait_until_within};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::macros::datetime;

/// A daemon behind the restic wrapper with one local destination holding one snapshot of a
/// folder.
struct BrowseFixture {
    rig: DaemonRig,
    dest: Destination,
    password: String,
    repo: PathBuf,
    /// The backed-up folder; also its path in the snapshot.
    src: PathBuf,
    snapshot_id: String,
}

impl BrowseFixture {
    fn start(root: &Path, variant: &ResticVariant, make_tree: fn(&Path) -> PathBuf) -> Self {
        let rig = DaemonRig::start(
            root,
            variant,
            "M4S03",
            datetime!(2026-11-15 14:32:00 UTC),
            |o| o.enable_scheduler = false,
        );
        let work = root.join(&rig.sub);
        let repo = work.join("repo");
        let (dest, password) =
            add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
        let backup = rig.add_backup_to(&dest, "Home", |_| {});
        let src = make_tree(&work);
        let tag = format!("kestic:{}", backup.id);
        let snapshot_id = backup_dir(
            &variant.bin,
            &repo,
            &password,
            &src,
            &RawSnapshot {
                tag: &tag,
                time: "2026-11-15 12:00:00",
                host: "laptop",
            },
        );
        Self {
            rig,
            dest,
            password,
            repo,
            src,
            snapshot_id,
        }
    }

    /// A fixture whose snapshot holds the folder of [`small_tree`].
    fn start_small(root: &Path, variant: &ResticVariant) -> Self {
        Self::start(root, variant, small_tree)
    }

    /// A fixture whose snapshot holds the cached folder of `big_tree`.
    fn start_big(root: &Path, variant: &ResticVariant) -> Self {
        let rig = DaemonRig::start(
            root,
            variant,
            "M4S03",
            datetime!(2026-11-15 14:32:00 UTC),
            |o| o.enable_scheduler = false,
        );
        let work = root.join(&rig.sub);
        let repo = work.join("repo");
        let big = copy_big_tree_template_repo(&variant.bin, &repo);
        let dest =
            Destination::new("NAS", DestinationKind::Local { path: repo.clone() }).expect("dest");
        rig.daemon
            .client
            .add_destination(
                &dest,
                "connect",
                &big.repo.password,
                &BackendSecrets::default(),
            )
            .expect("add big_tree destination");
        let backup = rig.add_backup_to(&dest, "Home", |_| {});
        let tag = format!("kestic:{}", backup.id);
        let snapshot_id = set_snapshot_tags(
            &variant.bin,
            &repo,
            &big.repo.password,
            &big.snapshot_id,
            &[&tag],
        );
        Self {
            rig,
            dest,
            password: big.repo.password,
            repo,
            src: big.src_path,
            snapshot_id,
        }
    }

    fn src_dir(&self) -> String {
        self.src.to_string_lossy().into_owned()
    }

    fn start_ls(&self, dir: &str) -> String {
        self.rig
            .daemon
            .client
            .start_snapshot_query(&SnapshotQueryRequest::ls(
                self.dest.id.as_str(),
                &self.snapshot_id,
                dir,
            ))
            .expect("StartSnapshotQuery")
    }

    fn status(&self, query_id: &str, page: &SnapshotQueryPage) -> SnapshotQueryStatusDto {
        self.rig
            .daemon
            .client
            .get_snapshot_query_status(query_id, page)
            .expect("GetSnapshotQueryStatus")
    }

    /// Waits until query `query_id` is done and returns the `ls` result of `page`.
    fn wait_ls(&self, query_id: &str, page: &SnapshotQueryPage) -> LsResultDto {
        let st = wait_query(&self.rig.daemon.client, query_id, page);
        assert_eq!(st.state, "done", "query ended with {st:?}");
        let Some(SnapshotQueryResultDto::Ls(ls)) = st.result else {
            panic!("ls result expected: {st:?}");
        };
        ls
    }

    /// Lists `dir` and returns its first page of up to 1000 entries.
    fn list(&self, dir: &str) -> LsResultDto {
        let id = self.start_ls(dir);
        self.wait_ls(&id, &big_page())
    }

    /// Arguments of every `restic ls` call so far, split at spaces.
    fn ls_calls(&self) -> Vec<Vec<String>> {
        self.rig
            .wrapper
            .of('S', "ls")
            .into_iter()
            .map(|e| e.detail.split(' ').map(str::to_string).collect())
            .collect()
    }
}

impl VariantFixture for BrowseFixture {
    fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// Name, type, size and modification time of an entry as `restic ls --json` prints them.
fn restic_view(node: &serde_json::Value) -> (String, String, Option<u64>, Option<String>) {
    (
        node["name"].as_str().unwrap_or_default().to_string(),
        node["type"].as_str().unwrap_or_default().to_string(),
        node["size"].as_u64(),
        node["mtime"].as_str().map(str::to_string),
    )
}

fn kestic_view(e: &LsEntryDto) -> (String, String, Option<u64>, Option<String>) {
    (
        e.name.clone(),
        e.entry_type.clone(),
        e.size,
        e.mtime.clone(),
    )
}

/// Consolidated M4-S03 big-tree browse checks (`AC-M4-03-2`, `AC-M4-03-5`, `AC-M4-03-6`) on a
/// shared `big_tree` template fixture.
#[test]
fn m4_s03_shared_browse_big_tree() {
    run_isolated_test(
        "m4_s03_shared_browse_big_tree",
        "KESTIC_M4_S03_BIG_INNER",
        |root| {
            for_each_variant_with(root, BrowseFixture::start_big, |fx, v| {
                check_ac_m4_03_2_top_folder_lists_one_level_with_one_folder_argument(fx, v);
                check_ac_m4_03_5_pages_of_200_reach_every_entry_exactly_once(fx, v);
                check_ac_m4_03_6_filter_finds_37_names_in_any_case(fx, v);
            });
        },
    );
}

/// AC-M4-03-1: browsing a snapshot of a folder with sub-folders shows (a) the folders and files
/// with name, size and modification time as `restic ls --json` reports them, on every level,
/// and (b) never uses `restic mount`.
#[test]
fn ac_m4_03_1_folder_list_matches_restic_ls_without_mount() {
    run_isolated_test(
        "ac_m4_03_1_folder_list_matches_restic_ls_without_mount",
        "KESTIC_AC_M4_03_1_INNER",
        |root| {
            for_each_variant_with(root, BrowseFixture::start_small, |fx, v| {
                let label = v.label;
                let top = fx.src_dir();
                for dir in [
                    top.clone(),
                    format!("{top}/docs"),
                    format!("{top}/docs/deep"),
                ] {
                    let ls = fx.list(&dir);
                    assert!(ls.dir_exists, "{label}: {dir} exists");
                    let mut ours: Vec<_> = ls.entries.items.iter().map(kestic_view).collect();
                    let mut theirs: Vec<_> = restic_ls_nodes(
                        &fx.rig.variant.bin,
                        &fx.repo,
                        &fx.password,
                        &fx.snapshot_id,
                        &dir,
                    )
                    .iter()
                    .map(restic_view)
                    .collect();
                    ours.sort();
                    theirs.sort();
                    assert!(!theirs.is_empty(), "{label}: {dir} has entries");
                    assert_eq!(ours, theirs, "(a) {label}: {dir} as restic ls --json");
                    assert_eq!(ls.entries.total, theirs.len() as u64);
                }
                let top_names: Vec<String> = fx
                    .list(&top)
                    .entries
                    .items
                    .iter()
                    .map(|e| format!("{}:{}", e.name, e.entry_type))
                    .collect();
                assert_eq!(
                    top_names,
                    ["a.txt:file", "b.bin:file", "docs:dir", "empty:dir"],
                    "(a) {label}: folders and files of the top folder, by path"
                );
                assert!(
                    fx.rig.wrapper.of('S', "mount").is_empty(),
                    "(b) {label}: restic mount is never used"
                );
            });
        },
    );
}

/// AC-M4-03-2: opening the top folder of a snapshot with 100 000 files in 1 000 folders
/// (a) calls `restic ls` with the snapshot ID and exactly one folder argument, without
/// recursion, and (b) loads only the 1 000 entries of that level.
fn check_ac_m4_03_2_top_folder_lists_one_level_with_one_folder_argument(
    fx: &BrowseFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let top = fx.src_dir();
    let ls = fx.list(&top);
    let calls = fx.ls_calls();
    assert_eq!(calls.len(), 1, "(a) {label}: one restic ls call");
    let args = &calls[0];
    let after_ls: Vec<&str> = args
        .iter()
        .skip_while(|a| *a != "ls")
        .skip(1)
        .map(String::as_str)
        .collect();
    let positional: Vec<&str> = after_ls
        .iter()
        .copied()
        .filter(|a| !a.starts_with('-'))
        .collect();
    assert_eq!(
        positional,
        [fx.snapshot_id.as_str(), top.as_str()],
        "(a) {label}: snapshot ID and exactly one folder: {args:?}"
    );
    assert!(
        !args.iter().any(|a| a == "--recursive" || a == "-R"),
        "(a) {label}: no recursion: {args:?}"
    );
    assert_eq!(
        ls.entries.total, 1000,
        "(b) {label}: one level, not 100 000"
    );
    assert_eq!(ls.entries.items.len(), 1000, "(b) {label}: entries loaded");
    assert!(
        ls.entries.items.iter().all(LsEntryDto::is_dir),
        "(b) {label}: the level holds the 1 000 folders"
    );
}

/// AC-M4-03-5 (integration part): the 1 000 entries of the top folder come in pages of at most
/// 200 with a rising `offset`; (b) each entry is reached exactly once, and (c) the total of
/// 1 000 is known with the first page.
fn check_ac_m4_03_5_pages_of_200_reach_every_entry_exactly_once(
    fx: &BrowseFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let calls_before = fx.ls_calls().len();
    let id = fx.start_ls(&fx.src_dir());
    let first = fx.wait_ls(&id, &SnapshotQueryPage::default());
    assert_eq!(
        first.entries.total, 1000,
        "(c) {label}: total with the first page"
    );
    assert_eq!(
        first.entries.items.len(),
        200,
        "(a) {label}: default page of 200"
    );
    let mut seen = HashSet::new();
    let mut offset = 0u64;
    let mut pages = 0;
    while offset < first.entries.total {
        let page = SnapshotQueryPage {
            offset,
            limit: 200,
            filter: PageFilter::default(),
        };
        let ls = fx.wait_ls(&id, &page);
        assert_eq!(ls.entries.offset, offset, "(a) {label}: offset echoed");
        assert!(ls.entries.items.len() <= 200, "(a) {label}: at most 200");
        for e in ls.entries.items {
            assert!(seen.insert(e.path), "(b) {label}: entry twice");
        }
        offset += 200;
        pages += 1;
    }
    assert_eq!(pages, 5, "(a) {label}: five pages");
    assert_eq!(seen.len(), 1000, "(b) {label}: every entry reached");
    assert_eq!(
        fx.ls_calls().len(),
        calls_before + 1,
        "{label}: pages come from the held list"
    );
}

/// AC-M4-03-6: filtering the top folder by a text found in 37 names (5 in another case)
/// returns (a) exactly these 37 entries, with (b) `matched` 37 and (c) `total` still 1 000.
fn check_ac_m4_03_6_filter_finds_37_names_in_any_case(fx: &BrowseFixture, v: &ResticVariant) {
    let label = v.label;
    let id = fx.start_ls(&fx.src_dir());
    let page = SnapshotQueryPage {
        offset: 0,
        limit: 1000,
        filter: PageFilter {
            text: "bericht".to_string(),
            kinds: Vec::new(),
        },
    };
    let ls = fx.wait_ls(&id, &page);
    let names: Vec<&str> = ls.entries.items.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names.len(), BIG_TREE_MATCHES, "(a) {label}: {names:?}");
    assert!(
        names.iter().all(|n| n.to_lowercase().contains("bericht")),
        "(a) {label}: only matching names"
    );
    assert_eq!(
        names.iter().filter(|n| n.contains("BeRiCHT")).count(),
        BIG_TREE_OTHER_CASE,
        "(a) {label}: names in another case included"
    );
    assert_eq!(ls.entries.matched, 37, "(b) {label}: matched");
    assert_eq!(ls.entries.total, 1000, "(c) {label}: total unchanged");
}

/// M4-S03: a folder the GUI leaves while it still loads is cancelled: `CancelSnapshotQuery`
/// stops `restic ls` and the query ends as `cancelled`.
#[test]
fn m4_s03_cancel_snapshot_query_stops_restic_ls() {
    run_isolated_test(
        "m4_s03_cancel_snapshot_query_stops_restic_ls",
        "KESTIC_M4_S03_CANCEL_INNER",
        |root| {
            for_each_variant_with(root, BrowseFixture::start_small, |fx, v| {
                let label = v.label;
                fx.rig.wrapper.hold("ls");
                let id = fx.start_ls(&fx.src_dir());
                wait_until_within(
                    Duration::from_secs(30),
                    &format!("{label}: restic ls started"),
                    || !fx.rig.wrapper.of('S', "ls").is_empty(),
                );
                fx.rig
                    .daemon
                    .client
                    .cancel_snapshot_query(&id)
                    .expect("CancelSnapshotQuery");
                // Polled until the query leaves «running», then checked below with the hold
                // released.
                let state =
                    try_poll_every(Duration::from_secs(30), Duration::from_millis(50), || {
                        let st = fx.status(&id, &SnapshotQueryPage::default());
                        (st.state != "running").then_some(st.state)
                    })
                    .unwrap_or_else(|| "running".to_string());
                fx.rig.wrapper.release("ls");
                assert_eq!(state, "cancelled", "{label}: query cancelled");
                assert_eq!(
                    fx.rig.wrapper.of('T', "ls").len(),
                    1,
                    "{label}: restic ls got SIGTERM"
                );
            });
        },
    );
}

/// A daemon behind the restic wrapper with one local destination and two backups:
/// - «Home» (`b1`): three snapshots of three folders; `bericht.pdf` is in the first two, under
///   different paths, the newest has none;
/// - two metadata snapshots `kestic-meta:<b1>` of a folder with `bericht.pdf`;
/// - «Photos» (`b2`): one snapshot of a folder with `bericht.pdf`.
struct FindFixture {
    rig: DaemonRig,
    dest: Destination,
    password: String,
    repo: PathBuf,
    b1: String,
    b2: String,
    /// The `b1` snapshots with `bericht.pdf`, oldest first, with its path there.
    b1_hits: Vec<(String, String)>,
    meta_snapshots: Vec<String>,
    b2_snapshot: String,
}

impl FindFixture {
    fn start(root: &Path, variant: &ResticVariant) -> Self {
        let rig = DaemonRig::start(
            root,
            variant,
            "M4S04",
            datetime!(2026-11-15 14:32:00 UTC),
            |o| o.enable_scheduler = false,
        );
        let work = root.join(&rig.sub);
        let repo = work.join("repo");
        let (dest, password) =
            add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
        let b1 = rig.add_backup_to(&dest, "Home", |_| {}).id.to_string();
        let b2 = rig.add_backup_to(&dest, "Photos", |_| {}).id.to_string();
        let backup = |src: &Path, tag: &str, time: &str| {
            backup_dir(
                &variant.bin,
                &repo,
                &password,
                src,
                &RawSnapshot {
                    tag,
                    time,
                    host: "laptop",
                },
            )
        };

        let tag1 = format!("kestic:{b1}");
        let first = work.join("t1/src");
        write_file(&first.join("Dokumente"), "bericht.pdf", "first");
        write_file(&first, "notes.txt", "n");
        let second = work.join("t2/src");
        write_file(&second.join("Archiv/2026"), "bericht.pdf", "second");
        let third = work.join("t3/src");
        write_file(&third, "other.txt", "o");
        let mut b1_hits = Vec::new();
        for (src, time, rel) in [
            (&first, "2026-11-13 12:00:00", Some("Dokumente/bericht.pdf")),
            (
                &second,
                "2026-11-14 12:00:00",
                Some("Archiv/2026/bericht.pdf"),
            ),
            (&third, "2026-11-15 12:00:00", None),
        ] {
            let id = backup(src, &tag1, time);
            if let Some(rel) = rel {
                b1_hits.push((id, format!("{}/{rel}", src.display())));
            }
        }

        let meta_src = work.join("meta/src");
        write_file(&meta_src, "bericht.pdf", "meta");
        let meta_tag = format!("kestic-meta:{b1}");
        let meta_snapshots = ["2026-11-14 18:00:00", "2026-11-15 18:00:00"]
            .iter()
            .map(|time| backup(&meta_src, &meta_tag, time))
            .collect();

        let b2_src = work.join("photos/src");
        write_file(&b2_src, "bericht.pdf", "photos");
        let b2_snapshot = backup(&b2_src, &format!("kestic:{b2}"), "2026-11-15 13:00:00");

        Self {
            rig,
            dest,
            password,
            repo,
            b1,
            b2,
            b1_hits,
            meta_snapshots,
            b2_snapshot,
        }
    }

    fn start_query(&self, request: &SnapshotQueryRequest) -> String {
        self.rig
            .daemon
            .client
            .start_snapshot_query(request)
            .expect("StartSnapshotQuery")
    }

    /// Waits until query `query_id` has ended and returns its last status.
    fn wait(&self, query_id: &str) -> SnapshotQueryStatusDto {
        wait_query(&self.rig.daemon.client, query_id, &big_page())
    }

    /// Searches the snapshots of backup `backup_id` for `text` and returns the finished result.
    fn search(&self, backup_id: &str, text: &str) -> FindResultDto {
        let scope = FindScope::Backup {
            backup_id: backup_id.to_string(),
        };
        let id = self.start_query(&SnapshotQueryRequest::find(
            self.dest.id.as_str(),
            scope,
            text,
        ));
        let st = self.wait(&id);
        assert_eq!(st.state, "done", "search ended with {st:?}");
        assert_eq!(st.error_kind, None, "search without error: {st:?}");
        match st.result {
            Some(SnapshotQueryResultDto::Find(found)) => found,
            other => panic!("find result expected: {other:?}"),
        }
    }

    /// Lists `dir` of snapshot `snapshot_id`.
    fn list(&self, snapshot_id: &str, dir: &str) -> LsResultDto {
        let id = self.start_query(&SnapshotQueryRequest::ls(
            self.dest.id.as_str(),
            snapshot_id,
            dir,
        ));
        let st = self.wait(&id);
        assert_eq!(st.state, "done", "ls ended with {st:?}");
        match st.result {
            Some(SnapshotQueryResultDto::Ls(ls)) => ls,
            other => panic!("ls result expected: {other:?}"),
        }
    }

    /// What restic itself finds for `bericht.pdf` in snapshot `snapshot_id`.
    fn restic_finds_bericht(&self, snapshot_id: &str) -> Vec<String> {
        restic_find_paths(
            &self.rig.variant.bin,
            &self.repo,
            &self.password,
            snapshot_id,
            "bericht.pdf",
        )
    }
}

impl VariantFixture for FindFixture {
    fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// Consolidated M4-S04 find checks (`AC-M4-04-1` to `AC-M4-04-4`, absolute path text, parent
/// segment, and literal `-`/`!`) on a shared `FindFixture`.
#[test]
fn m4_s04_shared_find_queries() {
    run_isolated_test(
        "m4_s04_shared_find_queries",
        "KESTIC_M4_S04_SHARED_INNER",
        |root| {
            for_each_variant_with(root, FindFixture::start, |fx, v| {
                // Runs first so it observes exactly one `restic find` completion.
                check_ac_m4_04_2_search_without_hits_ends_without_error(fx, v);
                check_ac_m4_04_1_two_hits_with_snapshot_and_path_open_in_the_folder_list(fx, v);
                check_ac_m4_04_3_metadata_snapshots_give_no_hits(fx, v);
                check_ac_m4_04_4_search_in_b1_gives_only_hits_of_b1(fx, v);
                check_m4_s04_absolute_path_text_finds_the_hit(fx, v);
                check_m4_s04_text_with_parent_segment_finds_nothing(fx, v);
                // Writes an extra snapshot, so it runs last.
                check_m4_s04_dash_and_exclamation_mark_are_taken_literally(root, fx, v);
            });
        },
    );
}

/// AC-M4-04-1: `bericht.pdf` is in two of the three snapshots of `b1` under different paths;
/// searching for it gives (a) exactly two hits, each with its snapshot and path (newest
/// snapshot first), and (b) a hit opens directly in the folder list: its folder lists it, and
/// the breadcrumb leads from the top down to that folder.
fn check_ac_m4_04_1_two_hits_with_snapshot_and_path_open_in_the_folder_list(
    fx: &FindFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let found = fx.search(&fx.b1, "bericht.pdf");
    let hits: Vec<(String, String)> = found
        .hits
        .items
        .iter()
        .map(|h| (h.snapshot_id.clone(), h.path.clone()))
        .collect();
    let expected: Vec<(String, String)> = fx.b1_hits.iter().rev().cloned().collect();
    assert_eq!(found.hits.total, 2, "(a) {label}: exactly two hits");
    assert_eq!(hits, expected, "(a) {label}: snapshot and path of each hit");
    assert_ne!(
        hits[0].1, hits[1].1,
        "(a) {label}: the hits are under different paths"
    );
    assert_eq!(
        found.hits.items[0].snapshot_time.get(..10),
        Some("2026-11-14"),
        "(a) {label}: the hit carries the time of its snapshot"
    );
    assert_eq!(found.snapshots_matched, 2, "(a) {label}: two snapshots");

    for hit in &found.hits.items {
        let folder = hit.folder();
        let ls = fx.list(&hit.snapshot_id, folder);
        assert!(ls.dir_exists, "(b) {label}: the folder of the hit exists");
        assert!(
            ls.entries.items.iter().any(|e| e.path == hit.path),
            "(b) {label}: the folder list shows the hit {}",
            hit.path
        );
        let crumbs = path_segments(folder);
        assert_eq!(
            crumbs.first().map(|c| c.1.as_str()),
            Some("/"),
            "(b) {label}: the breadcrumb starts at the top"
        );
        assert_eq!(
            crumbs.last().map(|c| c.1.as_str()),
            Some(folder),
            "(b) {label}: the breadcrumb ends at the folder of the hit"
        );
    }
}

/// AC-M4-04-2: a search text without hits gives (a) «no hits» (`total` 0, no hit listed), and
/// (b) no error: the search ends as `done` after `restic find` ran.
fn check_ac_m4_04_2_search_without_hits_ends_without_error(fx: &FindFixture, v: &ResticVariant) {
    let label = v.label;
    let found = fx.search(&fx.b1, "nirgends-zu-finden");
    assert_eq!(found.hits.total, 0, "(a) {label}: no hits");
    assert!(found.hits.items.is_empty(), "(a) {label}: nothing listed");
    assert_eq!(
        found.snapshots_matched, 0,
        "(a) {label}: no snapshot matched"
    );
    let ends = fx.rig.wrapper.of('E', "find");
    assert_eq!(ends.len(), 1, "(b) {label}: restic find ran once");
    assert_eq!(
        ends[0].detail, "0",
        "(b) {label}: restic find ended without error"
    );
}

/// AC-M4-04-3: the metadata snapshots `kestic-meta:<b1>` hold `bericht.pdf` too, yet (a) they
/// give no hits when the snapshots of `b1` are searched.
fn check_ac_m4_04_3_metadata_snapshots_give_no_hits(fx: &FindFixture, v: &ResticVariant) {
    let label = v.label;
    for meta in &fx.meta_snapshots {
        assert_eq!(
            fx.restic_finds_bericht(meta).len(),
            1,
            "{label}: the metadata snapshot holds bericht.pdf"
        );
    }
    let found = fx.search(&fx.b1, "bericht.pdf");
    assert!(
        found
            .hits
            .items
            .iter()
            .all(|h| !fx.meta_snapshots.contains(&h.snapshot_id)),
        "(a) {label}: no hit from a metadata snapshot: {:?}",
        found.hits.items
    );
    assert_eq!(found.hits.total, 2, "(a) {label}: only the two backup hits");
}

/// AC-M4-04-4: `bericht.pdf` is in snapshots of `b1` and `b2` of the same destination;
/// searching in `b1` gives (a) only hits from snapshots tagged `kestic:<b1>`.
fn check_ac_m4_04_4_search_in_b1_gives_only_hits_of_b1(fx: &FindFixture, v: &ResticVariant) {
    let label = v.label;
    assert_eq!(
        fx.restic_finds_bericht(&fx.b2_snapshot).len(),
        1,
        "{label}: the b2 snapshot holds bericht.pdf"
    );
    let found = fx.search(&fx.b1, "bericht.pdf");
    let b1_ids: Vec<&String> = fx.b1_hits.iter().map(|(id, _)| id).collect();
    assert!(
        found
            .hits
            .items
            .iter()
            .all(|h| b1_ids.contains(&&h.snapshot_id)),
        "(a) {label}: only snapshots of b1: {:?}",
        found.hits.items
    );
    assert!(
        found
            .hits
            .items
            .iter()
            .all(|h| h.backup_id.as_deref() == Some(fx.b1.as_str())),
        "(a) {label}: every hit belongs to b1"
    );
    assert_eq!(found.hits.total, 2, "(a) {label}: the b2 hit is left out");
    let in_b2 = fx.search(&fx.b2, "bericht.pdf");
    assert_eq!(
        in_b2
            .hits
            .items
            .iter()
            .map(|h| &h.snapshot_id)
            .collect::<Vec<_>>(),
        [&fx.b2_snapshot],
        "{label}: searching b2 finds its own snapshot"
    );
}

/// M4-S04: a text that starts with `/` starts a path segment, so a pasted absolute path and a
/// folder at the top of the snapshot are found.
fn check_m4_s04_absolute_path_text_finds_the_hit(fx: &FindFixture, v: &ResticVariant) {
    let label = v.label;
    let (snapshot, path) = &fx.b1_hits[0];
    let found = fx.search(&fx.b1, path);
    let hits: Vec<(&String, &String)> = found
        .hits
        .items
        .iter()
        .map(|h| (&h.snapshot_id, &h.path))
        .collect();
    assert_eq!(
        hits,
        [(snapshot, path)],
        "{label}: the absolute path is found"
    );

    let top = format!(
        "/{}",
        path.trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or_default()
    );
    let found = fx.search(&fx.b1, &top);
    assert!(
        found.hits.items.iter().any(|h| &h.path == path),
        "{label}: {top} finds the entries below the top folder"
    );
}

/// M4-S04: the text is taken literally; restic would clean `Dokumente/../Archiv` to `Archiv`,
/// but no snapshot path contains that text, so the search finds nothing.
fn check_m4_s04_text_with_parent_segment_finds_nothing(fx: &FindFixture, v: &ResticVariant) {
    let label = v.label;
    assert!(
        fx.search(&fx.b1, "Archiv").hits.total > 0,
        "{label}: «Archiv» alone has hits"
    );
    let found = fx.search(&fx.b1, "Dokumente/../Archiv");
    assert_eq!(found.hits.total, 0, "{label}: no path contains the text");
}

/// M4-S04: characters restic gives a meaning are taken literally: a text that starts with
/// `/-` is no flag, and one that starts with `/!` is no negated pattern.
fn check_m4_s04_dash_and_exclamation_mark_are_taken_literally(
    root: &Path,
    fx: &FindFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let src = root.join(&fx.rig.sub).join("odd/src");
    write_file(&src.join("-dash"), "f", "f");
    write_file(&src.join("!xmas"), "b", "b");
    write_file(&src.join("xray"), "a", "a");
    backup_dir(
        &fx.rig.variant.bin,
        &fx.repo,
        &fx.password,
        &src,
        &RawSnapshot {
            tag: &format!("kestic:{}", fx.b1),
            time: "2026-11-15 20:00:00",
            host: "laptop",
        },
    );
    let paths = |text: &str| -> Vec<String> {
        fx.search(&fx.b1, text)
            .hits
            .items
            .into_iter()
            .map(|h| h.path)
            .collect()
    };
    let top = src.to_string_lossy().into_owned();
    assert_eq!(
        paths("/-dash"),
        [format!("{top}/-dash"), format!("{top}/-dash/f")],
        "{label}: /-dash"
    );
    assert_eq!(
        paths("/!xmas"),
        [format!("{top}/!xmas"), format!("{top}/!xmas/b")],
        "{label}: /!xmas"
    );
}
