// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S01 snapshot list per backup (`ListBackupSnapshots`, `ListDestinationSnapshots`) and
//! M4-S02 snapshot comparison (`diff` query, filters, paging, and cancel) over D-Bus against
//! real restic with temp repos.

use crate::common::daemon_rig::DaemonRig;
use crate::common::fixtures::{
    RawSnapshot, VariantFixture, add_local_destination, backup_dir, big_page,
    for_each_variant_with, restic_data_added, wait_query, write_file, write_snapshot,
};
use crate::common::isolation::{ResticVariant, latest_variant, run_isolated_test};
use crate::common::restic_spy::restic_cmd;
use kestic_core::model::{Backup, Destination, DestinationKind};
use kestic_daemon::dbus_api::{
    BackupSnapshotsDto, DestinationSnapshotsDto, DiffResultDto, KesticDbusError, PageFilter,
    SnapshotChange, SnapshotQueryPage, SnapshotQueryRequest, SnapshotQueryResultDto,
    SnapshotQueryStatusDto,
};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::wait::try_poll_every;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::macros::datetime;

/// A daemon with one local destination and the backups `b1` and `b2` on it.
struct SnapshotsFixture {
    rig: DaemonRig,
    dest: Destination,
    password: String,
    b1: Backup,
    b2: Backup,
}

impl SnapshotsFixture {
    fn start(root: &Path, variant: &ResticVariant) -> Self {
        let rig = DaemonRig::start(
            root,
            variant,
            "M4S01",
            datetime!(2026-11-15 14:32:00 UTC),
            |o| o.enable_scheduler = false,
        );
        let repo_dir = root.join(rig.sub.clone()).join("repo");
        let (dest, password) =
            add_local_destination(&rig.daemon.client, &variant.bin, &repo_dir, "NAS", |_| {});
        let b1 = rig.add_backup_to(&dest, "Home", |_| {});
        let b2 = rig.add_backup_to(&dest, "Photos", |_| {});
        Self {
            rig,
            dest,
            password,
            b1,
            b2,
        }
    }

    fn repo(&self) -> &Path {
        let DestinationKind::Local { path } = &self.dest.kind else {
            panic!("local destination expected");
        };
        path
    }

    /// Writes a snapshot directly with restic.
    fn snapshot(&self, tag: &str, time: &str, host: &str) {
        let work = self.rig.root.join(&self.rig.sub);
        write_snapshot(
            &self.rig.variant.bin,
            self.repo(),
            &self.password,
            &work,
            &RawSnapshot { tag, time, host },
        );
    }

    fn b1_tag(&self) -> String {
        format!("kestic:{}", self.b1.id)
    }

    /// Three snapshots of `b1`, written out of time order.
    fn three_b1_snapshots(&self) {
        let tag = self.b1_tag();
        self.snapshot(&tag, "2026-11-14 12:00:00", "laptop");
        self.snapshot(&tag, "2026-11-13 12:00:00", "desktop");
        self.snapshot(&tag, "2026-11-15 12:00:00", "laptop");
    }

    fn list_b1(&self) -> BackupSnapshotsDto {
        self.rig
            .daemon
            .client
            .list_backup_snapshots(self.b1.id.as_str())
            .expect("ListBackupSnapshots")
    }

    fn list_destination(&self) -> DestinationSnapshotsDto {
        self.rig
            .daemon
            .client
            .list_destination_snapshots(self.dest.id.as_str())
            .expect("ListDestinationSnapshots")
    }
}

impl VariantFixture for SnapshotsFixture {
    fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// Consolidated M4-S01 read-only snapshot list checks (`AC-M4-01-1`, `AC-M4-01-2`, `AC-M4-01-3`)
/// on a shared `SnapshotsFixture`.
#[test]
fn m4_s01_shared_snapshot_lists() {
    run_isolated_test(
        "m4_s01_shared_snapshot_lists",
        "KESTIC_M4_S01_SHARED_INNER",
        |root| {
            for_each_variant_with(root, SnapshotsFixture::start, |fx, v| {
                fx.three_b1_snapshots();
                check_ac_m4_01_1_lists_three_snapshots_newest_first_with_time_size_and_host(fx, v);
                check_ac_m4_01_2_metadata_snapshots_are_hidden_and_not_counted(fx, v);
                check_ac_m4_01_3_list_of_b1_has_no_snapshot_of_b2(fx, v);
            });
        },
    );
}

/// AC-M4-01-1: three snapshots of `b1` are listed newest first, each with time, size (new data)
/// and host.
fn check_ac_m4_01_1_lists_three_snapshots_newest_first_with_time_size_and_host(
    fx: &SnapshotsFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let list = fx.list_b1();
    let snaps = &list.current_snapshots;
    assert_eq!(snaps.len(), 3, "[{label}] (a) exactly the three snapshots");
    assert!(
        snaps.iter().all(|s| s.tags.contains(&fx.b1_tag())),
        "[{label}] (a) only snapshots of b1: {snaps:?}"
    );
    let days: Vec<&str> = snaps.iter().map(|s| &s.time[..10]).collect();
    assert_eq!(
        days,
        ["2026-11-15", "2026-11-14", "2026-11-13"],
        "[{label}] (b) newest first"
    );
    let hosts: Vec<&str> = snaps.iter().map(|s| s.hostname.as_str()).collect();
    assert_eq!(
        hosts,
        ["laptop", "laptop", "desktop"],
        "[{label}] (c) host per entry"
    );
    let by_restic = restic_data_added(&fx.rig.variant.bin, fx.repo(), &fx.password);
    for s in snaps {
        assert!(
            s.data_added.is_some_and(|b| b > 0),
            "[{label}] (c) size per entry: {s:?}"
        );
        let expected = by_restic.get(&s.id).copied().flatten();
        assert!(
            expected.is_some(),
            "[{label}] restic reports data_added for {}: {by_restic:?}",
            s.id
        );
        assert_eq!(
            s.data_added, expected,
            "[{label}] (d) size is summary.data_added of restic snapshots: {s:?}"
        );
    }
    assert!(
        list.current_error.is_none(),
        "[{label}] no error: {:?}",
        list.current_error
    );
}

/// AC-M4-01-2: metadata snapshots `kestic-meta:b1` are neither listed nor counted.
fn check_ac_m4_01_2_metadata_snapshots_are_hidden_and_not_counted(
    fx: &SnapshotsFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let meta_tag = format!("kestic-meta:{}", fx.b1.id);
    fx.snapshot(&meta_tag, "2026-11-15 12:05:00", "laptop");
    fx.snapshot(&meta_tag, "2026-11-15 12:06:00", "laptop");
    // restic takes comma-separated tags: a metadata snapshot with the backup tag too.
    let both = format!("{},{meta_tag}", fx.b1_tag());
    fx.snapshot(&both, "2026-11-15 12:07:00", "laptop");

    let list = fx.list_b1();
    assert!(
        list.current_snapshots
            .iter()
            .all(|s| !s.tags.contains(&meta_tag)),
        "[{label}] (a) no metadata snapshot in the list"
    );
    assert!(
        list.current_error.is_none(),
        "[{label}] {:?}",
        list.current_error
    );
    assert_eq!(
        list.current_snapshots.len(),
        3,
        "[{label}] (a) the three snapshots of b1 stay listed"
    );
    let dest = fx.list_destination();
    assert!(dest.error_kind.is_none(), "[{label}] {dest:?}");
    let count = dest
        .backups
        .iter()
        .find(|b| b.backup_id == fx.b1.id.as_str())
        .map(|b| b.count);
    assert_eq!(count, Some(3), "[{label}] (b) count without metadata");
    assert!(
        dest.unassigned
            .iter()
            .chain(dest.orphaned.iter().flat_map(|o| o.snapshots.iter()))
            .all(|s| !s.tags.contains(&meta_tag)),
        "[{label}] (a) metadata snapshots nowhere in the destination list"
    );
}

/// AC-M4-01-3: the list of `b1` holds no snapshot of `b2` in the same repository.
fn check_ac_m4_01_3_list_of_b1_has_no_snapshot_of_b2(fx: &SnapshotsFixture, v: &ResticVariant) {
    let label = v.label;
    let b2_tag = format!("kestic:{}", fx.b2.id);
    fx.snapshot(&b2_tag, "2026-11-15 13:00:00", "laptop");
    fx.snapshot(&b2_tag, "2026-11-12 13:00:00", "laptop");
    // Tags of both backups, in both orders.
    let b2_first = format!("{b2_tag},{}", fx.b1_tag());
    fx.snapshot(&b2_first, "2026-11-11 13:00:00", "laptop");
    let b1_first = format!("{},{b2_tag}", fx.b1_tag());
    fx.snapshot(&b1_first, "2026-11-10 13:00:00", "laptop");

    let list = fx.list_b1();
    assert!(
        list.current_snapshots
            .iter()
            .all(|s| !s.tags.contains(&b2_tag)),
        "[{label}] (a) no snapshot of b2 in the list of b1: {:?}",
        list.current_snapshots
    );
    assert_eq!(list.current_snapshots.len(), 3, "[{label}] (a)");
}

/// When the snapshot list of a backup fails, it carries its own error code: (a) the list has a
/// raw error and (b) an error code that names the cause, (c) the same the destination's list
/// gives for that failure.
#[test]
fn m4_s01_failed_backup_list_carries_its_error_code() {
    run_isolated_test(
        "m4_s01_failed_backup_list_carries_its_error_code",
        "KESTIC_M4_S01_LIST_ERROR_INNER",
        |root| {
            let variant = latest_variant();
            let fx = SnapshotsFixture::start(root, &variant);
            fx.three_b1_snapshots();
            let moved = fx.repo().with_extension("moved");
            std::fs::rename(fx.repo(), &moved).expect("move the repository away");
            let list = fx.list_b1();
            assert!(list.current_error.is_some(), "(a) {list:?}");
            let kind = list.current_error_kind;
            assert!(
                kind.is_some_and(|k| k != ErrorKind::Unknown),
                "(b) {kind:?}"
            );
            assert_eq!(kind, fx.list_destination().error_kind, "(c)");
            std::fs::rename(&moved, fx.repo()).expect("move it back");
            fx.stop();
        },
    );
}

struct Pair {
    from: String,
    to: String,
    /// The backed-up folder.
    src: PathBuf,
}

/// A daemon behind the restic wrapper with one local destination and the backup «Home» (`b1`)
/// with three pairs of snapshots, each of its own folder:
/// - `docs`: `docs/a.txt` and `docs/c.txt`, then `a.txt` changed, `b.txt` new, `c.txt` gone;
/// - `same`: the same folder backed up twice without a change;
/// - `many`: then 3 files added, 2 removed and 4 changed.
struct DiffFixture {
    rig: DaemonRig,
    dest: Destination,
    password: String,
    repo: PathBuf,
    docs: Pair,
    same: Pair,
    many: Pair,
}

impl DiffFixture {
    fn start(root: &Path, variant: &ResticVariant) -> Self {
        let rig = DaemonRig::start(
            root,
            variant,
            "M4S02",
            datetime!(2026-11-15 14:32:00 UTC),
            |o| o.enable_scheduler = false,
        );
        let work = root.join(&rig.sub);
        let repo = work.join("repo");
        let (dest, password) =
            add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
        let b1 = rig.add_backup_to(&dest, "Home", |_| {}).id.to_string();
        let tag = format!("kestic:{b1}");
        let mut hour = 0;
        let mut pair = |name: &str, setup: &dyn Fn(&Path), change: &dyn Fn(&Path)| {
            let src = work.join(name).join("src");
            fs::create_dir_all(&src).expect("mkdir source");
            setup(&src);
            let mut snap = |src: &Path| {
                hour += 1;
                backup_dir(
                    &variant.bin,
                    &repo,
                    &password,
                    src,
                    &RawSnapshot {
                        tag: &tag,
                        time: &format!("2026-11-14 {hour:02}:00:00"),
                        host: "laptop",
                    },
                )
            };
            let from = snap(&src);
            change(&src);
            let to = snap(&src);
            Pair { from, to, src }
        };

        let docs = pair(
            "docs",
            &|src| {
                write_file(&src.join("docs"), "a.txt", "a, first");
                write_file(&src.join("docs"), "c.txt", "c");
            },
            &|src| {
                write_file(&src.join("docs"), "a.txt", "a, second version");
                write_file(&src.join("docs"), "b.txt", "b");
                fs::remove_file(src.join("docs/c.txt")).expect("remove c.txt");
            },
        );
        let same = pair(
            "same",
            &|src| write_file(&src.join("docs"), "a.txt", "unchanged"),
            &|_| {},
        );
        let many = pair(
            "many",
            &|src| {
                for i in 0..4 {
                    write_file(src, &format!("changed{i}.txt"), "before");
                }
                for i in 0..2 {
                    write_file(src, &format!("removed{i}.txt"), "gone soon");
                }
            },
            &|src| {
                for i in 0..4 {
                    write_file(src, &format!("changed{i}.txt"), "after, longer");
                }
                for i in 0..2 {
                    fs::remove_file(src.join(format!("removed{i}.txt"))).expect("remove");
                }
                for i in 0..3 {
                    write_file(src, &format!("added{i}.txt"), "new");
                }
            },
        );
        Self {
            rig,
            dest,
            password,
            repo,
            docs,
            same,
            many,
        }
    }

    fn start_diff(&self, from: &str, to: &str) -> Result<String, KesticDbusError> {
        self.rig
            .daemon
            .client
            .start_snapshot_query(&SnapshotQueryRequest::diff(self.dest.id.as_str(), from, to))
    }

    fn status(
        &self,
        query_id: &str,
        page: &SnapshotQueryPage,
    ) -> Result<SnapshotQueryStatusDto, KesticDbusError> {
        self.rig
            .daemon
            .client
            .get_snapshot_query_status(query_id, page)
    }

    /// Waits until query `query_id` has ended and returns its last status for `page`.
    fn wait(&self, query_id: &str, page: &SnapshotQueryPage) -> SnapshotQueryStatusDto {
        wait_query(&self.rig.daemon.client, query_id, page)
    }

    /// Compares `pair` (from → to) and returns the finished result for `page`, with the
    /// query ID for further pages.
    fn diff(&self, pair: &Pair, page: &SnapshotQueryPage) -> (String, DiffResultDto) {
        let id = self
            .start_diff(&pair.from, &pair.to)
            .expect("StartSnapshotQuery");
        let st = self.wait(&id, page);
        assert_eq!(st.state, "done", "diff ended with {st:?}");
        assert_eq!(st.error_kind, None, "diff without error: {st:?}");
        match st.result {
            Some(SnapshotQueryResultDto::Diff(diff)) => (id, diff),
            other => panic!("diff result expected: {other:?}"),
        }
    }

    /// What restic itself reports for `restic diff --json from to`: the changes (path and
    /// modifier) and the statistics line.
    fn restic_diff(&self, pair: &Pair) -> (Vec<(String, String)>, serde_json::Value) {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo, &self.password)
            .args(["diff", "--no-cache", "--json", &pair.from, &pair.to])
            .output()
            .expect("run restic diff");
        assert!(out.status.success(), "restic diff");
        let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let changes = lines
            .iter()
            .filter(|v| v["message_type"] == "change")
            .map(|v| {
                (
                    v["path"].as_str().unwrap_or_default().to_string(),
                    v["modifier"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let stats = lines
            .into_iter()
            .find(|v| v["message_type"] == "statistics")
            .expect("statistics line of restic diff");
        (changes, stats)
    }
}

fn kinds_page(kinds: &[&str]) -> SnapshotQueryPage {
    SnapshotQueryPage {
        limit: 1000,
        filter: PageFilter {
            text: String::new(),
            kinds: kinds.iter().map(|k| (*k).to_string()).collect(),
        },
        ..SnapshotQueryPage::default()
    }
}

/// The modifier `restic diff` prints for `change`.
fn modifier(change: SnapshotChange) -> &'static str {
    match change {
        SnapshotChange::Added => "+",
        SnapshotChange::Removed => "-",
        SnapshotChange::Modified => "M",
        SnapshotChange::TypeChanged => "T",
        SnapshotChange::Bitrot => "?",
    }
}

impl VariantFixture for DiffFixture {
    fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// Consolidated M4-S02 read-only diff checks (`AC-M4-02-1`, `AC-M4-02-3`, `AC-M4-02-4`,
/// and request/page validation) on a shared `DiffFixture`.
#[test]
fn m4_s02_shared_diff_queries() {
    run_isolated_test(
        "m4_s02_shared_diff_queries",
        "KESTIC_M4_S02_SHARED_INNER",
        |root| {
            let latest = latest_variant();
            for_each_variant_with(root, DiffFixture::start, |fx, v| {
                check_ac_m4_02_1_changed_new_and_removed_files_match_restic_diff(fx, v);
                check_ac_m4_02_3_identical_snapshots_give_no_differences(fx, v);
                check_ac_m4_02_4_filter_by_kind_keeps_the_counts(fx, v);
                if v.label == latest.label {
                    check_m4_s02_diff_requests_and_pages_are_checked(fx);
                }
            });
        },
    );
}

/// AC-M4-02-1: snapshot A has `docs/a.txt` (and `docs/c.txt`); in B `a.txt` is changed,
/// `b.txt` new and `c.txt` removed. Comparing A → B shows (a) `a.txt` as modified, `b.txt` as
/// added and `c.txt` as removed, and (b) the same changes and counts as `restic diff --json A B`.
fn check_ac_m4_02_1_changed_new_and_removed_files_match_restic_diff(
    fx: &DiffFixture,
    v: &ResticVariant,
) {
    let label = v.label;
    let (_, diff) = fx.diff(&fx.docs, &big_page());
    let docs = fx.docs.src.join("docs");
    let path = |name: &str| docs.join(name).to_string_lossy().into_owned();
    let changes: Vec<(String, SnapshotChange)> = diff
        .changes
        .items
        .iter()
        .map(|c| (c.path.clone(), c.change))
        .collect();
    assert_eq!(
        changes,
        [
            (path("a.txt"), SnapshotChange::Modified),
            (path("b.txt"), SnapshotChange::Added),
            (path("c.txt"), SnapshotChange::Removed),
        ],
        "(a) {label}: a.txt modified, b.txt added, c.txt removed"
    );
    assert!(!diff.identical, "(a) {label}: the snapshots differ");

    // Kestic lists by path; restic prints the tree order.
    let (mut restic_changes, stats) = fx.restic_diff(&fx.docs);
    restic_changes.sort();
    let ours: Vec<(String, String)> = diff
        .changes
        .items
        .iter()
        .map(|c| (c.path.clone(), modifier(c.change).to_string()))
        .collect();
    assert_eq!(ours, restic_changes, "(b) {label}: the changes of restic");
    assert_eq!(
        diff.changes.total,
        restic_changes.len() as u64,
        "(b) {label}: as many changes as restic reports"
    );
    assert_eq!(
        Some(diff.added_files),
        stats["added"]["files"].as_u64(),
        "(b) {label}: added files of restic"
    );
    assert_eq!(
        Some(diff.removed_files),
        stats["removed"]["files"].as_u64(),
        "(b) {label}: removed files of restic"
    );
    assert_eq!(
        Some(diff.changed_files),
        stats["changed_files"].as_u64(),
        "(b) {label}: changed files of restic"
    );
    assert_eq!(
        Some(diff.bytes_added),
        stats["added"]["bytes"].as_u64(),
        "(b) {label}: added bytes of restic"
    );
    assert_eq!(
        Some(diff.bytes_removed),
        stats["removed"]["bytes"].as_u64(),
        "(b) {label}: removed bytes of restic"
    );

    let starts = fx.rig.wrapper.of('S', "diff");
    let last = starts.last().expect("restic diff ran");
    assert!(
        last.detail.contains("--no-lock"),
        "{label}: restic diff runs without lock: {}",
        last.detail
    );
    assert!(
        last.detail
            .ends_with(&format!("{} {}", fx.docs.from, fx.docs.to)),
        "{label}: restic diff compares A with B: {}",
        last.detail
    );
}

/// AC-M4-02-3: two snapshots with the same content give (a) «no differences» (`identical`)
/// rather than just an empty list.
fn check_ac_m4_02_3_identical_snapshots_give_no_differences(fx: &DiffFixture, v: &ResticVariant) {
    let label = v.label;
    assert_ne!(fx.same.from, fx.same.to, "{label}: two different snapshots");
    let (_, diff) = fx.diff(&fx.same, &big_page());
    assert!(diff.identical, "(a) {label}: «no differences»");
    assert_eq!(diff.changes.total, 0, "(a) {label}: no change listed");
    let (_, changed) = fx.diff(&fx.docs, &big_page());
    assert!(
        !changed.identical,
        "(a) {label}: snapshots with changes are not identical"
    );
}

/// AC-M4-02-4: A → B with 3 added, 2 removed and 4 changed files, filtered by the kind
/// «added»: (a) the list holds exactly the 3 added files, (b) `matched` is 3, and (c) the
/// counts `added_files`, `removed_files` and `changed_files` stay 3, 2 and 4.
fn check_ac_m4_02_4_filter_by_kind_keeps_the_counts(fx: &DiffFixture, v: &ResticVariant) {
    let label = v.label;
    let (_, diff) = fx.diff(&fx.many, &kinds_page(&["added"]));
    let src = &fx.many.src;
    let added: Vec<String> = (0..3)
        .map(|i| {
            src.join(format!("added{i}.txt"))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let listed: Vec<String> = diff.changes.items.iter().map(|c| c.path.clone()).collect();
    assert_eq!(listed, added, "(a) {label}: exactly the 3 added files");
    assert!(
        diff.changes
            .items
            .iter()
            .all(|c| c.change == SnapshotChange::Added),
        "(a) {label}: only added files"
    );
    assert_eq!(diff.changes.matched, 3, "(b) {label}: matched is 3");
    assert_eq!(diff.changes.total, 9, "{label}: 9 changes in total");
    assert_eq!(diff.added_files, 3, "(c) {label}: added_files stays 3");
    assert_eq!(diff.removed_files, 2, "(c) {label}: removed_files stays 2");
    assert_eq!(diff.changed_files, 4, "(c) {label}: changed_files stays 4");
}

/// M4-S02: the kinds filter takes the codes of the changes only; a list is filtered and paged
/// in the daemon, and invalid snapshot IDs are refused without running restic.
fn check_m4_s02_diff_requests_and_pages_are_checked(fx: &DiffFixture) {
    let (id, _) = fx.diff(&fx.many, &big_page());
    let removed_and_changed = fx
        .status(&id, &kinds_page(&["removed", "modified"]))
        .expect("two kinds");
    match removed_and_changed.result {
        Some(SnapshotQueryResultDto::Diff(diff)) => {
            assert_eq!(diff.changes.matched, 6, "removed or modified: 2 + 4");
        }
        other => panic!("diff result expected: {other:?}"),
    }
    let paged = fx
        .status(
            &id,
            &SnapshotQueryPage {
                offset: 2,
                limit: 3,
                filter: PageFilter {
                    text: "CHANGED".to_string(),
                    kinds: Vec::new(),
                },
            },
        )
        .expect("page with text filter");
    match paged.result {
        Some(SnapshotQueryResultDto::Diff(diff)) => {
            assert_eq!(diff.changes.matched, 4, "text filter, any case");
            assert_eq!(diff.changes.items.len(), 2, "the rest after offset 2");
        }
        other => panic!("diff result expected: {other:?}"),
    }
    let unknown = fx.status(&id, &kinds_page(&["new"]));
    assert!(
        matches!(unknown, Err(KesticDbusError::InvalidInput(_))),
        "an unknown kind is refused: {unknown:?}"
    );

    let diffs_before = fx.rig.wrapper.of('S', "diff").len();
    let short = fx.start_diff(&fx.many.from[..8], &fx.many.to);
    assert!(
        matches!(short, Err(KesticDbusError::InvalidInput(_))),
        "a short ID is refused: {short:?}"
    );
    let flag = fx.start_diff(&fx.many.from, &format!("-{}", &fx.many.to[1..]));
    assert!(
        matches!(flag, Err(KesticDbusError::InvalidInput(_))),
        "an ID that looks like a flag is refused: {flag:?}"
    );
    assert_eq!(
        fx.rig.wrapper.of('S', "diff").len(),
        diffs_before,
        "no restic diff for a refused request"
    );
}

/// M4-S02: cancelling a running comparison stops `restic diff`; the query ends as `cancelled`.
#[test]
fn m4_s02_cancelling_a_diff_stops_restic_diff() {
    run_isolated_test(
        "m4_s02_cancelling_a_diff_stops_restic_diff",
        "KESTIC_M4_S02_CANCEL_INNER",
        |root| {
            let variant = latest_variant();
            let fx = DiffFixture::start(root, &variant);
            fx.rig.wrapper.hold("diff");
            let id = fx
                .start_diff(&fx.docs.from, &fx.docs.to)
                .expect("StartSnapshotQuery");
            // The assertion below reports a diff that never started.
            try_poll_every(Duration::from_secs(30), Duration::from_millis(50), || {
                (!fx.rig.wrapper.of('S', "diff").is_empty()).then_some(())
            })
            .unwrap_or_default();
            assert_eq!(
                fx.rig.wrapper.of('S', "diff").len(),
                1,
                "restic diff started"
            );
            fx.rig
                .daemon
                .client
                .cancel_snapshot_query(&id)
                .expect("CancelSnapshotQuery");
            let st = fx.wait(&id, &big_page());
            fx.rig.wrapper.release("diff");
            assert_eq!(st.state, "cancelled", "the comparison ends as cancelled");
            assert!(st.result.is_none(), "a cancelled comparison has no result");
            assert_eq!(
                fx.rig.wrapper.of('T', "diff").len(),
                1,
                "restic diff got SIGTERM"
            );
            fx.rig.daemon.stop();
        },
    );
}
