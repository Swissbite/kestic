// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M4-S01 snapshot lists from fixtures: snapshots without summary and the sorting of a
//! destination's snapshots.

use kestic_core::backup::{
    SnapshotListAccess, list_destination_snapshots, list_snapshots_for_backup,
};
use kestic_core::clock::FakeClock;
use kestic_core::model::{BackupId, Destination, DestinationKind};
use kestic_core::provider::ResolvedRestic;
use kestic_core::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
use kestic_core::snapshot::list::{DestinationSnapshots, sort_destination_snapshots};
use kestic_core::snapshot::{ResticSnapshot, SnapshotSize};
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::tools::write_executable;
use semver::Version;
use std::fs;
use std::path::Path;
use tempfile::TempDir;
use time::macros::datetime;

/// A restic stand-in that logs its arguments to `calls.log` and prints `fixture` on one line,
/// like restic, for `snapshots`.
fn spy_restic(dir: &Path, fixture: &Path) -> ResolvedRestic {
    let bin = dir.join("spy-restic");
    let log = dir.join("calls.log");
    write_executable(
        &bin,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in *snapshots*) tr -d '\\n' < '{}'; echo ;; esac\nexit 0\n",
            log.display(),
            fixture.display()
        ),
    );
    ResolvedRestic {
        binary: bin,
        version: Version::new(0, 18, 0),
    }
}

fn logged_calls(dir: &Path) -> Vec<String> {
    fs::read_to_string(dir.join("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// AC-M4-01-5: a snapshot JSON without summary (restic 0.16, fixture) lists with (a) unknown
/// size, (b) no `stats` call and (c) no error.
#[test]
fn ac_m4_01_5_snapshot_without_summary_lists_without_stats_and_without_error() {
    let tmp = TempDir::new().expect("tempdir");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/snapshot_pre_0_17_no_summary.json");
    let resolved = spy_restic(tmp.path(), &fixture);
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    let dest = Destination::new("NAS", DestinationKind::Local { path: repo }).expect("dest");
    let store = InMemorySecretStore::default();
    let clock = FakeClock::new(datetime!(2026-11-15 14:32:00 UTC));
    let kestic_bin = tmp.path().join("kestic");
    let backup_id = BackupId::generate().expect("backup id");

    let result = list_snapshots_for_backup(
        &backup_id,
        &SnapshotListAccess {
            destination: &dest,
            resolved: &resolved,
            kestic_binary: &kestic_bin,
            secret_store: &store,
            clock: &clock,
            extra_env: &[],
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        },
    );
    let snaps = result.expect("(c) listing a snapshot without summary is no error");
    assert_eq!(snaps.len(), 1, "(c) the snapshot is listed");
    assert_eq!(snaps[0].size(), SnapshotSize::Unknown, "(a) size unknown");

    let access = SnapshotListAccess {
        destination: &dest,
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &store,
        clock: &clock,
        extra_env: &[],
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };
    let all = list_destination_snapshots(&access).expect("(c) no error for the destination");
    assert_eq!(all.len(), 1, "(c) destination list has the snapshot");

    let calls = logged_calls(tmp.path());
    assert!(
        calls
            .iter()
            .all(|c| !c.split_whitespace().any(|w| w == "stats")),
        "(b) no stats call: {calls:?}"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.split_whitespace().any(|w| w == "snapshots"))
            .count(),
        2,
        "(b) one snapshots call per list: {calls:?}"
    );
}

fn snap(id: &str, time: &str, tags: &[&str]) -> ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "time": time,
        "tags": tags,
        "paths": ["/home/user"],
        "hostname": "laptop",
    }))
    .expect("snapshot JSON")
}

/// AC-M4-07-7: the snapshots of a destination are sorted as metadata snapshot (left out),
/// backup, orphaned, unassigned; own tags do not change that.
#[test]
fn ac_m4_07_7_destination_snapshots_are_sorted_meta_backup_orphaned_unassigned() {
    const META: &str = "00000001";
    const META_TAGGED: &str = "00000002";
    const B1_OLD: &str = "00000003";
    const B1_NEW: &str = "00000004";
    const X9: &str = "00000005";
    const FOREIGN: &str = "00000006";
    const OWN_TAGS: &str = "00000007";

    let snapshots = vec![
        snap(META, "2026-11-15T12:05:00Z", &["kestic-meta:b1"]),
        snap(
            META_TAGGED,
            "2026-11-15T12:06:00Z",
            &["kestic:b1", "kestic-meta:b1"],
        ),
        snap(B1_OLD, "2026-11-14T12:00:00Z", &["kestic:b1"]),
        snap(B1_NEW, "2026-11-15T12:00:00Z", &["kestic:b1"]),
        snap(X9, "2026-11-10T12:00:00Z", &["kestic:x9"]),
        snap(FOREIGN, "2026-11-09T12:00:00Z", &[]),
        snap(OWN_TAGS, "2026-11-08T12:00:00Z", &["daily"]),
    ];
    let sorted = sort_destination_snapshots(snapshots, &["b1"]);
    let ids = |list: &[ResticSnapshot]| list.iter().map(|s| s.id.to_string()).collect::<Vec<_>>();

    let all_ids: Vec<String> = sorted
        .backups
        .iter()
        .chain(&sorted.orphaned)
        .chain(&sorted.described)
        .flat_map(|(_, s)| ids(s))
        .chain(ids(&sorted.unassigned))
        .collect();
    assert!(
        !all_ids.contains(&META.to_string()),
        "(a) metadata snapshot left out"
    );
    assert!(
        !all_ids.contains(&META_TAGGED.to_string()),
        "(a) a metadata snapshot with the backup tag too is left out"
    );
    assert_eq!(sorted.backups.len(), 1);
    assert_eq!(sorted.backups[0].0, "b1");
    assert_eq!(
        ids(&sorted.backups[0].1),
        [B1_NEW, B1_OLD],
        "(b) snapshots of b1, newest first"
    );
    assert_eq!(sorted.orphaned.len(), 1, "(c) one orphaned backup");
    assert_eq!(sorted.orphaned[0].0, "x9", "(c) x9 is orphaned");
    assert_eq!(ids(&sorted.orphaned[0].1), [X9], "(c)");
    assert_eq!(
        ids(&sorted.unassigned),
        [FOREIGN, OWN_TAGS],
        "AC-M4-07-7 (d)(e): the unassigned list holds exactly the two snapshots without \
         Kestic tag, newest first"
    );

    // Every shown snapshot lands in exactly one category, the expected one.
    let placements = placements(&sorted);
    for (sub, id, expected) in [
        ("(b)", B1_NEW, "backup b1"),
        ("(b)", B1_OLD, "backup b1"),
        ("(c)", X9, "orphaned x9"),
    ] {
        assert_eq!(
            placements.get(id).map(Vec::as_slice),
            Some([expected.to_string()].as_slice()),
            "AC-M4-07-7 {sub}: {id} is only in {expected}"
        );
    }
    assert_eq!(
        placements.get(FOREIGN).map(Vec::as_slice),
        Some(["unassigned".to_string()].as_slice()),
        "AC-M4-07-7 (d): the snapshot without Kestic tag is only unassigned"
    );
    assert_eq!(
        placements.get(OWN_TAGS).map(Vec::as_slice),
        Some(["unassigned".to_string()].as_slice()),
        "AC-M4-07-7 (e): the snapshot with own tags is only unassigned"
    );
    assert_eq!(
        placements.keys().map(String::as_str).collect::<Vec<_>>(),
        [B1_OLD, B1_NEW, X9, FOREIGN, OWN_TAGS],
        "AC-M4-07-7: the categories hold exactly the five non-metadata snapshots"
    );
    assert!(
        sorted.described.is_empty(),
        "AC-M4-07-7: no described backup without a metadata snapshot of an unconfigured backup"
    );
}

/// For each snapshot ID, every category it was sorted into («backup b1», «orphaned x9»,
/// «described x9», «unassigned»).
fn placements(sorted: &DestinationSnapshots) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut placements: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let groups = [
        ("backup", &sorted.backups),
        ("orphaned", &sorted.orphaned),
        ("described", &sorted.described),
    ];
    for (kind, list) in groups {
        for (backup, snaps) in list {
            for s in snaps {
                placements
                    .entry(s.id.to_string())
                    .or_default()
                    .push(format!("{kind} {backup}"));
            }
        }
    }
    for s in &sorted.unassigned {
        placements
            .entry(s.id.to_string())
            .or_default()
            .push("unassigned".to_string());
    }
    placements
}

/// A tag `kestic:` or `kestic-meta:` without an ID names no backup: such a snapshot is shown as
/// unassigned, never hidden as a metadata snapshot or listed as an orphaned backup without ID.
#[test]
fn m4_s07_kestic_tags_without_id_leave_the_snapshot_unassigned() {
    const EMPTY_META: &str = "10000001";
    const EMPTY_BACKUP: &str = "10000002";
    let snapshots = vec![
        snap(EMPTY_META, "2026-11-15T12:00:00Z", &["kestic-meta:"]),
        snap(EMPTY_BACKUP, "2026-11-14T12:00:00Z", &["kestic:"]),
    ];
    let sorted = sort_destination_snapshots(snapshots, &["b1"]);
    let unassigned: Vec<&str> = sorted.unassigned.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        unassigned,
        [EMPTY_META, EMPTY_BACKUP],
        "both shown as unassigned"
    );
    assert!(sorted.orphaned.is_empty(), "no orphaned backup without ID");
    assert!(
        sorted.described.is_empty(),
        "no described backup without ID"
    );
}

/// A snapshot with more than one `kestic:` ID has no unique Kestic tag: it is unassigned, (a)
/// for two backups not configured here, not sorted under the backup of its first tag, and (b)
/// for a configured and an unconfigured backup, not listed under the configured one; (c) one
/// tag repeated stays unique.
#[test]
fn m4_s07_two_backup_tags_leave_the_snapshot_unassigned() {
    const TWO: &str = "20000001";
    const TWICE: &str = "20000002";
    const MIXED: &str = "20000003";
    let snapshots = vec![
        snap(TWO, "2026-11-15T12:00:00Z", &["kestic:x9", "kestic:y8"]),
        snap(TWICE, "2026-11-14T12:00:00Z", &["kestic:x9", "kestic:x9"]),
        snap(MIXED, "2026-11-13T12:00:00Z", &["kestic:b1", "kestic:x9"]),
    ];
    let sorted = sort_destination_snapshots(snapshots, &["b1"]);
    let unassigned: Vec<&str> = sorted.unassigned.iter().map(|s| s.id.as_str()).collect();
    assert!(unassigned.contains(&TWO), "(a) {unassigned:?}");
    assert!(unassigned.contains(&MIXED), "(b) {unassigned:?}");
    assert!(sorted.backups[0].1.is_empty(), "(b) b1 lists none");
    let orphaned: Vec<(&str, Vec<&str>)> = sorted
        .orphaned
        .iter()
        .map(|(id, s)| (id.as_str(), s.iter().map(|s| s.id.as_str()).collect()))
        .collect();
    assert_eq!(
        orphaned,
        [("x9", vec![TWICE])],
        "(c) one tag repeated: orphaned under it"
    );
}

/// AC-M4-01-1: a repository password that also occurs inside the snapshot JSON (here the
/// backup ID in every `kestic:<id>` tag, generated at runtime) does not change the listed
/// snapshots: (a) both snapshots of the backup are listed, still under their backup.
#[test]
fn ac_m4_01_1_password_inside_the_snapshot_json_does_not_change_the_list() {
    let tmp = TempDir::new().expect("tempdir");
    let backup_id = BackupId::generate().expect("backup id");
    let tag = format!("kestic:{backup_id}");
    let snapshots = serde_json::json!([
        { "id": "a1000001", "time": "2026-11-14T12:00:00Z", "tags": [tag], "hostname": "laptop" },
        { "id": "a2000002", "time": "2026-11-15T12:00:00Z", "tags": [tag], "hostname": "laptop" },
    ]);
    let fixture = tmp.path().join("snapshots.json");
    fs::write(&fixture, snapshots.to_string()).expect("write fixture");
    let resolved = spy_restic(tmp.path(), &fixture);
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    let dest = Destination::new("NAS", DestinationKind::Local { path: repo }).expect("dest");
    let store = InMemorySecretStore::default();
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(backup_id.as_str()),
        )
        .expect("store password");
    let clock = FakeClock::new(datetime!(2026-11-15 14:32:00 UTC));
    let kestic_bin = tmp.path().join("kestic");
    let access = SnapshotListAccess {
        destination: &dest,
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &store,
        clock: &clock,
        extra_env: &[],
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };

    let all = list_destination_snapshots(&access).expect("listing succeeds");
    let sorted = sort_destination_snapshots(all, &[backup_id.as_str()]);
    assert_eq!(
        sorted.backups[0].1.len(),
        2,
        "(a) both snapshots stay with their backup"
    );
    assert!(sorted.unassigned.is_empty(), "(a) none becomes unassigned");
    assert!(sorted.orphaned.is_empty(), "(a) none becomes orphaned");
}

// --- Query list (M4-S03) ---

use kestic_core::restic::CancelHandle;
use kestic_core::restore::preview::{
    ClassifyInput, DryRunAction, DryRunActions, SnapshotTree, TreeNode, classify_preview,
};
use kestic_core::snapshot::diff::DiffCollector;
use kestic_core::snapshot::query_list::{
    ENTRY_OVERHEAD_BYTES, HeldResult, ListBuilder, ListEntry, MAX_PAGE_LIMIT, PageFilter,
    PageRequest, QueryLimits, QueryOutcome, QueryStore,
};
use kestic_i18n::codes::{RestoreOutcome, RestoreOverwrite};
use time::Duration;

#[derive(Debug, Clone, PartialEq)]
struct Entry(String);

impl ListEntry for Entry {
    fn path(&self) -> &str {
        &self.0
    }
}

struct Held(u64);

impl HeldResult for Held {
    fn held_bytes(&self) -> u64 {
        self.0
    }
}

/// AC-M4-03-7 (a), (b): a list over the limit is dropped as a whole; `too_large` is set,
/// no entry is handed out, and the total stays exact.
#[test]
fn ac_m4_03_7_a_b_list_over_the_limit_is_too_large_with_exact_total() {
    let mut builder = ListBuilder::new(10 * (100 + ENTRY_OVERHEAD_BYTES));
    for i in 0..25u32 {
        builder.push(Entry(format!("/{i:099}")));
    }
    let mut l = builder.finish();
    let page = l.page(&PageRequest::default());
    assert!(page.too_large, "(a) too_large");
    assert!(page.items.is_empty(), "(a) no items");
    assert_eq!(page.total, 25, "(b) exact total");
    assert_eq!(l.held_bytes(), 0, "a dropped list holds no memory");
}

/// AC-M4-03-7 (d): when the total limit is full, the finished query fetched longest ago is
/// freed first.
#[test]
fn ac_m4_03_7_d_full_total_limit_frees_the_query_fetched_longest_ago() {
    let t0 = datetime!(2026-11-15 12:00 UTC);
    let mut store = QueryStore::new(QueryLimits {
        per_query_bytes: 100,
        total_bytes: 250,
    });
    for (id, at) in [("a", 0), ("b", 1)] {
        store.register(id.into(), CancelHandle::new(), t0 + Duration::seconds(at));
        store.finish(
            id,
            QueryOutcome::Done(Held(100)),
            t0 + Duration::seconds(at),
        );
    }
    // «a» was finished first but fetched again later than «b».
    assert!(store.fetch("a", t0 + Duration::seconds(5)).is_some());
    store.register("c".into(), CancelHandle::new(), t0 + Duration::seconds(6));
    store.finish(
        "c",
        QueryOutcome::Done(Held(100)),
        t0 + Duration::seconds(7),
    );
    let now = t0 + Duration::seconds(8);
    assert!(store.fetch("b", now).is_none(), "(d) «b» freed first");
    assert!(store.fetch("a", now).is_some(), "(d) «a» kept");
    assert!(store.fetch("c", now).is_some(), "(d) the new query is held");
    assert_eq!(store.held_bytes(), 200);
}

/// AC-M4-03-7 (e): a list of 10⁶ paths of 100 bytes each stays below the default limit and
/// every entry can be fetched exactly once.
#[test]
fn ac_m4_03_7_e_million_paths_of_100_bytes_stay_below_the_limit() {
    let limits = QueryLimits::default();
    let mut builder = ListBuilder::new(limits.per_query_bytes);
    for i in 0..1_000_000u32 {
        builder.push(Entry(format!("/{i:099}")));
    }
    let mut l = builder.finish();
    assert!(!l.too_large(), "(e) below the per-query limit");
    assert!(l.held_bytes() <= limits.per_query_bytes);
    let mut seen = 0u64;
    let mut previous: Option<String> = None;
    loop {
        let page = l.page(&PageRequest {
            offset: seen,
            limit: MAX_PAGE_LIMIT,
            filter: PageFilter::default(),
        });
        if page.items.is_empty() {
            break;
        }
        for e in page.items {
            // Strictly ascending paths: no entry twice, none skipped between pages.
            assert!(previous.as_deref().is_none_or(|p| p < e.0.as_str()));
            previous = Some(e.0);
            seen += 1;
        }
    }
    assert_eq!(seen, 1_000_000, "(e) every entry fetched exactly once");
}

/// AC-M4-03-7 (d): freeing room drops only finished lists that hold memory; a cancelled query
/// fetched long ago holds nothing and stays readable.
#[test]
fn ac_m4_03_7_d_freeing_room_keeps_records_without_a_list() {
    let t0 = datetime!(2026-11-15 12:00 UTC);
    let mut store = QueryStore::<Held>::new(QueryLimits {
        per_query_bytes: 100,
        total_bytes: 150,
    });
    store.register("cancelled".into(), CancelHandle::new(), t0);
    store.finish("cancelled", QueryOutcome::Cancelled, t0);
    store.register("old".into(), CancelHandle::new(), t0 + Duration::seconds(1));
    store.finish(
        "old",
        QueryOutcome::Done(Held(100)),
        t0 + Duration::seconds(1),
    );
    store.register("new".into(), CancelHandle::new(), t0 + Duration::seconds(2));
    store.finish(
        "new",
        QueryOutcome::Done(Held(100)),
        t0 + Duration::seconds(2),
    );
    let now = t0 + Duration::seconds(3);
    assert!(
        store.fetch("old", now).is_none(),
        "(d) the list fetched longest ago is freed"
    );
    assert!(
        store.fetch("cancelled", now).is_some(),
        "(d) a record without a list stays"
    );
    assert!(
        store.fetch("new", now).is_some(),
        "(d) the new list is held"
    );
}

/// AC-M4-03-7 (b): the counts of a comparison stay exact when its list is too large to hold.
#[test]
fn ac_m4_03_7_b_diff_over_the_limit_keeps_exact_counts() {
    let mut collector = DiffCollector::new(1);
    for (prefix, modifier, n) in [("added", "+", 5), ("removed", "-", 3), ("changed", "M", 2)] {
        for i in 0..n {
            collector.push_line(&format!(
                r#"{{"message_type":"change","path":"/{prefix}{i}","modifier":"{modifier}"}}"#
            ));
        }
    }
    collector.push_line(
        r#"{"message_type":"statistics","changed_files":2,"added":{"files":5,"bytes":50},"removed":{"files":3,"bytes":30}}"#,
    );
    let mut diff = collector.finish();
    let page = diff.page(&PageRequest::default());
    assert!(page.too_large, "(a) too_large");
    assert_eq!(page.total, 10, "(b) exact total");
    assert_eq!(diff.counts.added_files, 5, "(b) exact added count");
    assert_eq!(diff.counts.removed_files, 3, "(b) exact removed count");
    assert_eq!(diff.counts.changed_files, 2, "(b) exact changed count");
}

/// AC-M4-03-7 (b): the counts of a restore preview, and the matches of a filter by kinds, stay
/// exact when its list is too large to hold.
#[test]
fn ac_m4_03_7_b_restore_preview_over_the_limit_keeps_exact_counts() {
    let target = tempfile::TempDir::new().expect("tempdir");
    let mut tree = SnapshotTree::default();
    let mut chosen = DryRunActions::new();
    let mut always = DryRunActions::new();
    // Name prefix, number of files, whether they exist at the target, and the action of the
    // dry run with the chosen mode and of the one with `always`.
    let groups = [
        (
            "new",
            7,
            false,
            DryRunAction::Restored,
            DryRunAction::Restored,
        ),
        (
            "over",
            3,
            true,
            DryRunAction::Updated,
            DryRunAction::Updated,
        ),
        (
            "kept",
            2,
            true,
            DryRunAction::Unchanged,
            DryRunAction::Updated,
        ),
        (
            "same",
            4,
            true,
            DryRunAction::Unchanged,
            DryRunAction::Unchanged,
        ),
    ];
    for (prefix, n, exists, chosen_action, always_action) in groups {
        for i in 0..n {
            let name = format!("{prefix}{i}");
            if exists {
                std::fs::write(target.path().join(&name), "old").expect("write existing file");
            }
            let path = format!("/{name}");
            tree.nodes.insert(
                path.clone(),
                vec![TreeNode {
                    is_dir: false,
                    size: 10,
                    inode: None,
                    above: false,
                }],
            );
            chosen.insert(path.clone(), vec![chosen_action]);
            always.insert(path, vec![always_action]);
        }
    }
    let mut preview = classify_preview(&ClassifyInput {
        tree: &tree,
        chosen: &chosen,
        always: Some(&always),
        overwrite: RestoreOverwrite::Never,
        target: target.path(),
        foreign_owner: false,
        limit_bytes: 1,
    });
    let page = preview.page(&PageRequest::default());
    assert!(page.too_large, "(a) too_large");
    assert_eq!(page.total, 16, "(b) exact total");
    assert_eq!(preview.counts.new_files, 7, "(b) exact new count");
    assert_eq!(
        preview.counts.overwritten_files, 3,
        "(b) exact overwritten count"
    );
    assert_eq!(preview.counts.kept_files, 2, "(b) exact kept count");
    assert_eq!(
        preview.counts.identical_files, 4,
        "(b) exact identical count"
    );
    let new_or_kept = preview.page(&PageRequest {
        filter: PageFilter {
            text: String::new(),
            kinds: vec![
                RestoreOutcome::New.as_str().to_string(),
                RestoreOutcome::Kept.as_str().to_string(),
            ],
        },
        ..PageRequest::default()
    });
    assert!(new_or_kept.too_large, "(a) too_large with a filter");
    assert_eq!(
        new_or_kept.matched, 9,
        "(b) exact matches of a filter by kinds"
    );
}

// --- Foreign commands (M4-S07) ---

use kestic_core::backup::build_forget_plan_command_spec;
use kestic_core::model::{Backup, KeepCount, RetentionPolicy, Source};
use kestic_core::restic::parse_recorded_invocation;
use kestic_core::restore::{
    EntryKind, RestoreCall, RestoreTargetKind, normalize_selection, plan_restore, restore_args,
};
use kestic_core::snapshot::diff::diff_args;
use kestic_core::snapshot::find::find_args;
use kestic_core::snapshot::ls::ls_args;

const FOREIGN: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const ORPHANED: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const OWN: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const ALLOWED: [&str; 5] = ["snapshots", "ls", "find", "diff", "restore"];
const FORBIDDEN: [&str; 3] = ["tag", "forget", "rewrite"];

/// A restic stand-in that logs its arguments to `calls.log` and prints `listing` for
/// `snapshots`.
fn spy_restic_with_listing(dir: &Path, listing: &str) -> ResolvedRestic {
    let bin = dir.join("spy-restic");
    let fixture = dir.join("snapshots.json");
    fs::write(&fixture, listing).expect("write listing");
    write_executable(
        &bin,
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in *snapshots*) cat '{}'; echo ;; esac\nexit 0\n",
            dir.join("calls.log").display(),
            fixture.display()
        ),
    );
    ResolvedRestic {
        binary: bin,
        version: Version::new(0, 18, 0),
    }
}

/// The restic subcommand and its arguments of each logged call, without `-r <repo> --json`.
fn logged_subcommands(dir: &Path, bin: &Path) -> Vec<Vec<String>> {
    fs::read_to_string(dir.join("calls.log"))
        .expect("calls.log")
        .lines()
        .map(|line| {
            let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            parse_recorded_invocation(&bin.to_string_lossy(), &args).subcommand_args
        })
        .collect()
}

/// AC-M4-07-6: listing, browsing, searching, comparing and restoring a foreign or orphaned
/// snapshot (a) builds only `snapshots`, `ls`, `find`, `diff` and `restore` calls, and (b) no
/// command Kestic builds reaches it with `tag`, `forget` or `rewrite`: the only `forget` Kestic
/// builds is the retention of a configured backup, filtered by that backup's tag.
#[test]
fn ac_m4_07_6_commands_on_foreign_snapshots_only_read() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    let dest = Destination::new("NAS", DestinationKind::Local { path: repo }).expect("dest");
    let mut backup =
        Backup::new("Home", Source::folder("/home/user"), dest.id.clone()).expect("backup");
    backup.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(3)),
        ..RetentionPolicy::empty()
    };
    let orphaned_id = BackupId::generate().expect("orphaned backup id");
    let listing = serde_json::json!([
        {"id": FOREIGN, "time": "2026-11-09T12:00:00Z", "tags": ["daily"],
         "paths": ["/home/user"], "hostname": "laptop"},
        {"id": ORPHANED, "time": "2026-11-10T12:00:00Z", "tags": [format!("kestic:{orphaned_id}")],
         "paths": ["/home/user"], "hostname": "laptop"},
        {"id": OWN, "time": "2026-11-11T12:00:00Z", "tags": [backup.tag()],
         "paths": ["/home/user"], "hostname": "laptop"},
    ])
    .to_string();
    let resolved = spy_restic_with_listing(tmp.path(), &listing);
    let store = InMemorySecretStore::default();
    let clock = FakeClock::new(datetime!(2026-11-15 14:32:00 UTC));
    let kestic_bin = tmp.path().join("kestic");

    // Listing: the destination's snapshots come from one `snapshots` call.
    let access = SnapshotListAccess {
        destination: &dest,
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &store,
        clock: &clock,
        extra_env: &[],
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };
    let listed = list_destination_snapshots(&access).expect("listing");
    let mut calls = logged_subcommands(tmp.path(), &resolved.binary);
    assert_eq!(
        calls.len(),
        1,
        "AC-M4-07-6 (a): one listing call: {calls:?}"
    );
    assert_eq!(
        calls[0].first().map(String::as_str),
        Some("snapshots"),
        "AC-M4-07-6 (a): the listing is a `snapshots` call: {calls:?}"
    );

    // The foreign and the orphaned snapshot as the destination sorts them.
    let sorted = sort_destination_snapshots(listed, &[backup.id.as_str()]);
    let foreign: Vec<&ResticSnapshot> = sorted.unassigned.iter().collect();
    let orphaned: Vec<&ResticSnapshot> = sorted.orphaned.iter().flat_map(|(_, s)| s).collect();
    assert_eq!(
        foreign.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        [FOREIGN],
        "the foreign snapshot is unassigned"
    );
    assert_eq!(
        orphaned.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        [ORPHANED],
        "the snapshot of the unconfigured backup is orphaned"
    );

    // Browsing, searching, comparing and restoring them, with the production builders.
    let selection = normalize_selection(&["/home/user/a.txt".to_string()]).expect("selection");
    for snap in foreign.iter().chain(&orphaned) {
        let id = snap.id.as_str();
        calls.push(ls_args(id, "/home/user"));
        calls.push(find_args(&[id], "*a.txt*"));
        let plan = plan_restore(
            snap.id.clone(),
            &selection,
            EntryKind::Other,
            RestoreTargetKind::NewFolder,
        )
        .expect("plan");
        for call in [RestoreCall::DryRun, RestoreCall::Run] {
            calls.push(restore_args(
                &plan,
                Path::new("/t"),
                RestoreOverwrite::Never,
                call,
            ));
        }
    }
    calls.push(diff_args(FOREIGN, ORPHANED));

    for args in &calls {
        let sub = args.first().map_or_default(String::as_str);
        assert!(
            ALLOWED.contains(&sub),
            "AC-M4-07-6 (a): `{sub}` is one of {ALLOWED:?}: {args:?}"
        );
        assert!(
            !FORBIDDEN.contains(&sub),
            "AC-M4-07-6 (b): never `{sub}`: {args:?}"
        );
    }
    let subcommands: Vec<&str> = calls
        .iter()
        .filter_map(|a| a.first().map(String::as_str))
        .collect();
    for expected in ALLOWED {
        assert!(
            subcommands.contains(&expected),
            "AC-M4-07-6 (a): `{expected}` is built: {subcommands:?}"
        );
    }

    // The retention plans with `forget --dry-run` for the configured backup only and selects its
    // snapshots by tag, so its remove list cannot reach the foreign or the orphaned snapshot.
    let forget = build_forget_plan_command_spec(&backup, &dest, &resolved, &kestic_bin)
        .expect("forget plan spec")
        .subcommand_args;
    let tag_filter = forget
        .iter()
        .position(|a| a == "--tag")
        .and_then(|i| forget.get(i + 1));
    assert_eq!(
        tag_filter,
        Some(&backup.tag()),
        "AC-M4-07-6 (b): `forget` selects the configured backup's tag: {forget:?}"
    );
    for snap in foreign.iter().chain(&orphaned) {
        assert!(
            !snap.tags.contains(&backup.tag()),
            "AC-M4-07-6 (b): {} does not carry the tag `forget` selects",
            snap.id
        );
        assert!(
            !forget.iter().any(|a| a.contains(snap.id.short())),
            "AC-M4-07-6 (b): `forget` does not name {}: {forget:?}",
            snap.id
        );
    }
}
