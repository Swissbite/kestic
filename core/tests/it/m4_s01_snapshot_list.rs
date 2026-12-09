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
