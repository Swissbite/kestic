// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S05 taking backups of another computer over from a destination: a new backup with the
//! same definition, the parent and the retention group of its first backup, orphaned and
//! adoptable backup IDs, the replaced backup tag, and the summary of a connected repository
//! with its maintenance (`AC-M6-05-1`, `-2`, `-5`, `-6`, `-7`).

use crate::common;
use common::VersionDependent;

use common::m3::{
    LocalBackupFixture, M3Rig, ResticVariant, StdFakes, assert_dbus_error_name, backup_summary,
    dest_summary, hold_repo_lock, latest_variant, restic_repo_cmd, restic_variants_all,
    restic_variants_latest, wait_for_run_finished, wait_for_state, write_incompressible_dataset,
};
use common::run_isolated_test;
use kestic_core::maintenance::current_local_hostname;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys, parse_meta_document};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, KeepCount, MaintenanceEntrySchedule,
    MaintenanceSchedule, RetentionPolicy, RunKind, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_daemon::dbus_api::{BackendSecrets, DaemonStateDto, KesticClient, KesticDbusError};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::tools::find_lock_file;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);
/// A backup ID no daemon of these tests ever generates by chance in a fixture.
const FOREIGN: &str = "xxxx2222";

fn rig(root: &Path, variant: &ResticVariant, base: &str) -> M3Rig {
    M3Rig::start(root, variant, base, START, |opts| {
        opts.enable_meta_snapshots = true;
    })
}

fn state(client: &KesticClient) -> DaemonStateDto {
    client.get_state().expect("GetState")
}

/// A repository on disk read and written with its password, outside the daemons.
struct Repo {
    bin: PathBuf,
    dir: PathBuf,
    password: String,
    cache: PathBuf,
}

impl Repo {
    fn of(rig: &M3Rig, fx: &LocalBackupFixture) -> Self {
        Self {
            bin: rig.variant.bin.clone(),
            dir: fx.repo_dir.clone(),
            password: fx.password.clone(),
            cache: rig.root.join(&rig.sub).join("reader-cache"),
        }
    }

    fn cmd(&self) -> Command {
        restic_repo_cmd(&self.bin, &self.dir, &self.password, &self.cache)
    }

    fn output(&self, args: &[&str]) -> Vec<u8> {
        let out = self.cmd().args(args).output().expect("spawn restic");
        assert!(
            out.status.success(),
            "restic {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn snapshots(&self, tag: &str) -> Vec<serde_json::Value> {
        let out = self.output(&["snapshots", "--json", "--no-lock", "--tag", tag]);
        serde_json::from_slice(&out).expect("snapshots json")
    }

    fn all_snapshots(&self) -> Vec<serde_json::Value> {
        let out = self.output(&["snapshots", "--json", "--no-lock"]);
        serde_json::from_slice(&out).expect("snapshots json")
    }

    /// Backs `dir` up as host `host` with `tags`, outside the daemon; returns the snapshot ID.
    fn backup(&self, dir: &Path, host: &str, tags: &[&str]) -> String {
        let mut args = vec!["backup", "--json", "--host", host];
        for tag in tags {
            args.extend(["--tag", tag]);
        }
        let dir = dir.to_string_lossy().into_owned();
        args.push(&dir);
        let out = self.output(&args);
        let summary = String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|v| v["message_type"] == "summary")
            .expect("backup summary");
        summary["snapshot_id"]
            .as_str()
            .expect("snapshot id")
            .to_string()
    }

    /// Stores the metadata document of `backup` the way another computer would.
    fn write_meta(&self, backup: &Backup) {
        let mut child = self
            .cmd()
            .args([
                "backup",
                "--stdin",
                "--stdin-filename",
                "kestic-meta.json",
                "--tag",
                &backup.meta_tag(),
                "--host",
                "alt",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn restic");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(&MetaDocument::new(backup, MetaKeys::default()).to_bytes())
            .expect("write document");
        assert!(child.wait().expect("restic").success(), "metadata written");
    }

    /// The newest metadata document of `id`.
    fn document(&self, id: &BackupId) -> MetaDocument {
        let tag = format!("kestic-meta:{id}");
        let out = self.output(&[
            "dump",
            "--no-lock",
            "--tag",
            &tag,
            "latest",
            "kestic-meta.json",
        ]);
        parse_meta_document(&out, id).expect("metadata document")
    }

    /// Groups `forget --dry-run` selects for `tag`, grouped by the full tag set.
    fn forget_groups(&self, tag: &str) -> Vec<serde_json::Value> {
        let out = self.output(&[
            "forget",
            "--tag",
            tag,
            "--group-by",
            "tags",
            "--keep-last",
            "100",
            "--dry-run",
            "--json",
        ]);
        let text = String::from_utf8_lossy(&out);
        let json = text.lines().find(|l| l.starts_with('[')).unwrap_or("[]");
        serde_json::from_str(json).expect("forget json")
    }
}

fn tags(snapshot: &serde_json::Value) -> Vec<String> {
    snapshot["tags"].as_array().map_or_default(|t| {
        t.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    })
}

fn backup_tags(snapshot: &serde_json::Value) -> Vec<String> {
    tags(snapshot)
        .into_iter()
        .filter(|t| t.starts_with("kestic:"))
        .collect()
}

/// Connects the repository of `fx` on daemon `b` as destination `USB`.
fn connect(b: &M3Rig, fx: &LocalBackupFixture) -> Destination {
    let dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: fx.repo_dir.clone(),
        },
    )
    .expect("dest");
    b.daemon
        .client
        .add_destination(&dest, "connect", &fx.password, &BackendSecrets::default())
        .expect("connect the destination");
    dest
}

/// Waits until run `run_id` ended and returns its status.
fn wait_run(client: &KesticClient, run_id: &str) -> RunStatus {
    wait_for_run_finished(client, run_id, TIMEOUT).status()
}

/// Starts backup `id` and waits until its run ended ok.
fn run_backup(client: &KesticClient, id: &BackupId) {
    let before = backup_summary(&state(client), id)
        .last_run
        .as_ref()
        .map(|r| r.id().clone());
    client.start_backup(id.as_str()).expect("StartBackup");
    let ended = wait_for_state(client, TIMEOUT, "backup run ended", |s| {
        backup_summary(s, id)
            .last_run
            .as_ref()
            .is_some_and(|r| Some(r.id()) != before.as_ref() && r.status() != RunStatus::Running)
    });
    let status = backup_summary(&ended, id)
        .last_run
        .as_ref()
        .map(kestic_core::model::Run::status);
    assert_eq!(status, Some(RunStatus::Ok), "the backup run ended ok");
}

fn wait_meta_written(client: &KesticClient, id: &BackupId) {
    wait_for_state(client, TIMEOUT, "metadata snapshot written", |s| {
        !backup_summary(s, id).meta_pending
    });
}

/// Takes `ids` over from `dest` on `b` and returns the backups that came from them.
fn adopt(b: &M3Rig, dest: &Destination, ids: &[&str]) -> Vec<Backup> {
    let run_id = b
        .daemon
        .client
        .adopt_backups(dest.id.as_str(), ids)
        .expect("AdoptBackups");
    assert_eq!(
        wait_run(&b.daemon.client, &run_id),
        RunStatus::Ok,
        "adoption ok"
    );
    state(&b.daemon.client)
        .backups
        .into_iter()
        .map(|s| s.backup)
        .filter(|backup| {
            backup
                .adopted_from
                .as_ref()
                .is_some_and(|from| ids.contains(&from.as_str()))
        })
        .collect()
}

/// Backup `Fotos` of computer A with a non-default definition that keeps the last `keep`
/// snapshots, stored with its metadata.
fn computer_a(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    keep: u32,
) -> (M3Rig, LocalBackupFixture) {
    let a = rig(root, variant, base);
    let fx = a.add_backup("Fotos", |b| {
        b.excludes.lines = vec!["**/*.tmp".to_string()];
        b.excludes.exclude_caches = true;
        b.schedule = Schedule::Daily {
            time: TimeOfDay::new(21, 30).expect("valid time"),
        };
        b.retention = RetentionPolicy {
            keep_last: Some(KeepCount::Count(keep)),
            ..RetentionPolicy::empty()
        };
    });
    wait_meta_written(&a.daemon.client, &fx.backup.id);
    (a, fx)
}

/// AC-M6-05-1: daemon B connects A's repository and takes `b1` over: (a) B has a new backup
/// `b2` ≠ `b1` that came from `b1`, also in `kestic-meta:b2`; (b) with `b1`'s name, source,
/// exclude rules, schedule and retention, and B's own key in the document.
#[test]
fn ac_m6_05_1_adopt_creates_a_new_backup_with_the_same_definition() {
    run_isolated_test(
        "ac_m6_05_1_adopt_creates_a_new_backup_with_the_same_definition",
        "KESTIC_M6_05_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let (a, fx) = computer_a(root, &variant, "M6051A", 3);
                run_backup(&a.daemon.client, &fx.backup.id);
                let b = rig(root, &variant, "M6051B");
                let dest = connect(&b, &fx);
                let listed = b
                    .daemon
                    .client
                    .list_adoptable_backups(dest.id.as_str())
                    .expect("ListAdoptableBackups");
                assert_eq!(
                    listed
                        .backups
                        .iter()
                        .map(|x| x.backup_id.as_str())
                        .collect::<Vec<_>>(),
                    vec![fx.backup.id.as_str()],
                    "{label}: b1 is adoptable on B"
                );

                let adopted = adopt(&b, &dest, &[fx.backup.id.as_str()]);
                assert_eq!(adopted.len(), 1, "{label}: one backup taken over");
                let b2 = &adopted[0];
                assert_ne!(b2.id, fx.backup.id, "{label}: (a) a new backup ID");
                assert_eq!(
                    b2.adopted_from.as_ref(),
                    Some(&fx.backup.id),
                    "{label}: (a) the config names where it came from"
                );
                let after = b
                    .daemon
                    .client
                    .list_adoptable_backups(dest.id.as_str())
                    .expect("ListAdoptableBackups");
                assert!(
                    after.backups.is_empty(),
                    "{label}: (a) neither b1 nor b2 is offered afterwards: {after:?}"
                );
                assert_eq!(
                    b2.destination_id, dest.id,
                    "{label}: (a) on B's destination"
                );
                let repo = Repo::of(&a, &fx);
                let document = repo.document(&b2.id);
                assert_eq!(
                    document.backup.adopted_from.as_ref(),
                    Some(&fx.backup.id),
                    "{label}: (a) kestic-meta:b2 names where it came from"
                );
                assert_eq!(b2.name, fx.backup.name, "{label}: (b) name");
                assert_eq!(b2.source, fx.backup.source, "{label}: (b) source");
                assert_eq!(
                    b2.excludes, fx.backup.excludes,
                    "{label}: (b) exclude rules"
                );
                assert_eq!(b2.schedule, fx.backup.schedule, "{label}: (b) schedule");
                assert_eq!(b2.retention, fx.backup.retention, "{label}: (b) retention");
                assert!(
                    !backup_summary(&state(&b.daemon.client), &b2.id).meta_pending,
                    "{label}: (b) the metadata snapshot counts as written on B"
                );
                assert!(
                    repo.document(&fx.backup.id).backup.adopted_from.is_none(),
                    "{label}: (a) kestic-meta:b1 stays"
                );
                b.daemon.stop();
                a.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-2: B's first backup of `b2` after taking over `b1`, whose snapshots were written as
/// host `alt`: (a) has one of A's snapshots as parent; (b) `b2`'s retention groups A's and B's
/// snapshots in one group.
#[test]
fn ac_m6_05_2_first_backup_finds_a_parent_and_one_retention_group() {
    run_isolated_test(
        "ac_m6_05_2_first_backup_finds_a_parent_and_one_retention_group",
        "KESTIC_M6_05_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let (a, fx) = computer_a(root, &variant, "M6052A", 10);
                let repo = Repo::of(&a, &fx);
                let from_a = repo.backup(&fx.src_dir, "alt", &[&fx.backup.tag()]);
                a.daemon.stop();
                let b = rig(root, &variant, "M6052B");
                let dest = connect(&b, &fx);
                let adopted = adopt(&b, &dest, &[fx.backup.id.as_str()]);
                let b2 = &adopted[0];
                run_backup(&b.daemon.client, &b2.id);

                let snapshots = repo.snapshots(&b2.tag());
                let own: Vec<&serde_json::Value> = snapshots
                    .iter()
                    .filter(|s| s["hostname"] != "alt")
                    .collect();
                assert_eq!(own.len(), 1, "{label}: one snapshot of B");
                // `restic tag` stores a changed snapshot under a new ID; `original` keeps A's.
                let parent: Vec<&serde_json::Value> = snapshots
                    .iter()
                    .filter(|s| s["id"] == own[0]["parent"])
                    .collect();
                assert_eq!(
                    parent.first().and_then(|p| p["original"].as_str()),
                    Some(from_a.as_str()),
                    "{label}: (a) A's retagged snapshot is the parent"
                );
                let groups = repo.forget_groups(&b2.tag());
                assert_eq!(
                    groups.len(),
                    1,
                    "{label}: (b) one retention group: {groups:?}"
                );
                b.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-2 (b): A keeps backing up `b1` after B took it over as `b2`; (a) the retention of
/// `b2` (keep the last one) never removes A's new snapshot, and (b) it does run.
#[test]
fn ac_m6_05_2_retention_of_b2_never_removes_new_b1_snapshots() {
    run_isolated_test(
        "ac_m6_05_2_retention_of_b2_never_removes_new_b1_snapshots",
        "KESTIC_M6_05_R_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let (a, fx) = computer_a(root, &variant, "M605RA", 1);
                run_backup(&a.daemon.client, &fx.backup.id);
                let b = rig(root, &variant, "M605RB");
                let dest = connect(&b, &fx);
                let adopted = adopt(&b, &dest, &[fx.backup.id.as_str()]);
                let b2 = adopted[0].clone();
                let repo = Repo::of(&a, &fx);
                let retagged: Vec<String> = repo
                    .snapshots(&b2.tag())
                    .iter()
                    .map(|s| s["id"].as_str().expect("id").to_string())
                    .collect();

                run_backup(&a.daemon.client, &fx.backup.id);
                let new_b1 = repo.snapshots(&fx.backup.tag());
                assert_eq!(new_b1.len(), 1, "{label}: A wrote a new b1 snapshot");
                run_backup(&b.daemon.client, &b2.id);

                let left: Vec<String> = repo
                    .all_snapshots()
                    .iter()
                    .map(|s| s["id"].as_str().expect("id").to_string())
                    .collect();
                assert!(
                    left.contains(&new_b1[0]["id"].as_str().expect("id").to_string()),
                    "{label}: (a) A's new snapshot of b1 stays"
                );
                assert!(
                    retagged.iter().all(|id| !left.contains(id)),
                    "{label}: (b) b2's retention ran and removed the older b2 snapshot"
                );
                b.daemon.stop();
                a.daemon.stop();
            }
        },
    );
}

/// A destination on B with snapshots of the backup ID `FOREIGN`, which B does not know.
struct Foreign {
    a: M3Rig,
    b: M3Rig,
    fx: LocalBackupFixture,
    dest: Destination,
    repo: Repo,
    snapshot: String,
}

fn foreign(root: &Path, variant: &ResticVariant, base: &str) -> Foreign {
    let a = rig(root, variant, &format!("{base}A"));
    let fx = a.add_backup("Hidden", |_| {});
    wait_meta_written(&a.daemon.client, &fx.backup.id);
    let repo = Repo::of(&a, &fx);
    let snapshot = repo.backup(&fx.src_dir, "alt", &["kestic:xxxx2222", "fotos"]);
    let b = rig(root, variant, &format!("{base}B"));
    let dest = connect(&b, &fx);
    Foreign {
        a,
        b,
        fx,
        dest,
        repo,
        snapshot,
    }
}

fn foreign_backup(fx: &LocalBackupFixture) -> Backup {
    let mut backup = Backup::with_id(
        BackupId::parse(FOREIGN).expect("id"),
        "Fremd",
        Source::folder(fx.src_dir.clone()),
        fx.dest.id.clone(),
    )
    .expect("backup");
    backup.excludes.exclude_caches = true;
    backup
}

/// AC-M6-05-5: snapshots of an unknown backup ID are (a) orphaned and not adoptable without its
/// metadata snapshot, and (b) described and adoptable with name, source, latest time and host
/// and the number of snapshots with it.
#[test]
fn ac_m6_05_5_orphaned_and_adoptable() {
    run_isolated_test(
        "ac_m6_05_5_orphaned_and_adoptable",
        "KESTIC_M6_05_5_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let f = foreign(root, &variant, "M6055");
                let client = &f.b.daemon.client;
                let listing = client
                    .list_destination_snapshots(f.dest.id.as_str())
                    .expect("ListDestinationSnapshots");
                assert!(
                    listing.orphaned.iter().any(|o| o.backup_id == FOREIGN),
                    "{label}: (a) orphaned: {listing:?}"
                );
                assert!(
                    !listing.unassigned.iter().any(|s| s.id == f.snapshot),
                    "{label}: (a) not unassigned"
                );
                let adoptable = client
                    .list_adoptable_backups(f.dest.id.as_str())
                    .expect("ListAdoptableBackups");
                assert!(
                    !adoptable.backups.iter().any(|x| x.backup_id == FOREIGN),
                    "{label}: (a) not adoptable without a metadata snapshot"
                );

                let described = foreign_backup(&f.fx);
                f.repo.write_meta(&described);
                let listing = client
                    .list_destination_snapshots(f.dest.id.as_str())
                    .expect("ListDestinationSnapshots");
                assert!(
                    listing.described.iter().any(|o| o.backup_id == FOREIGN),
                    "{label}: (b) described: {listing:?}"
                );
                let adoptable = client
                    .list_adoptable_backups(f.dest.id.as_str())
                    .expect("ListAdoptableBackups");
                let entry = adoptable
                    .backups
                    .iter()
                    .find(|x| x.backup_id == FOREIGN)
                    .expect("(b) adoptable");
                assert_eq!(entry.name.as_deref(), Some("Fremd"), "{label}: (b) name");
                assert_eq!(
                    entry.source.as_deref(),
                    Some(f.fx.src_dir.to_string_lossy().as_ref()),
                    "{label}: (b) source"
                );
                assert_eq!(entry.snapshot_count, 1, "{label}: (b) snapshot count");
                assert_eq!(
                    entry.latest_hostname.as_deref(),
                    Some("alt"),
                    "{label}: (b) latest host"
                );
                assert!(entry.latest_time.is_some(), "{label}: (b) latest time");
                assert!(entry.unreadable.is_none(), "{label}: (b) readable");
                f.b.daemon.stop();
                f.a.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-6: taking `FOREIGN` over as `b2` (a) leaves every affected snapshot with exactly the
/// backup tag `kestic:b2` and its other tags; (b) through one `restic tag --remove --add` call;
/// (c) lists the snapshots under `b2`, and no retention of `kestic:FOREIGN` selects them. A
/// snapshot tagged `kestic:<FOREIGN>0` keeps its tag and its ID.
#[test]
fn ac_m6_05_6_adopt_replaces_the_backup_tag() {
    run_isolated_test(
        "ac_m6_05_6_adopt_replaces_the_backup_tag",
        "KESTIC_M6_05_6_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let f = foreign(root, &variant, "M6056");
                let longer = f.repo.backup(&f.fx.src_dir, "alt", &["kestic:xxxx22220"]);
                f.repo.write_meta(&foreign_backup(&f.fx));
                let adopted = adopt(&f.b, &f.dest, &[FOREIGN]);
                let b2 = &adopted[0];

                let affected: Vec<serde_json::Value> = f
                    .repo
                    .all_snapshots()
                    .into_iter()
                    .filter(|s| s["original"] == f.snapshot.as_str())
                    .collect();
                assert_eq!(
                    affected.len(),
                    1,
                    "{label}: the snapshot is still there, retagged"
                );
                assert_eq!(
                    backup_tags(&affected[0]),
                    vec![b2.tag()],
                    "{label}: (a) exactly the new backup tag"
                );
                assert!(
                    tags(&affected[0]).contains(&"fotos".to_string()),
                    "{label}: (a) other tags kept"
                );
                let calls = f.b.wrapper.of('S', "tag");
                assert_eq!(calls.len(), 1, "{label}: (b) one tag call: {calls:?}");
                let args: Vec<&str> = calls[0].detail.split_whitespace().collect();
                let removed = format!("kestic:{FOREIGN}");
                assert!(
                    args.windows(2).any(|w| w == ["--remove", removed.as_str()]),
                    "{label}: (b) removes the old tag: {args:?}"
                );
                let added = b2.tag();
                assert!(
                    args.windows(2).any(|w| w == ["--add", added.as_str()]),
                    "{label}: (b) adds the new tag: {args:?}"
                );
                let listing =
                    f.b.daemon
                        .client
                        .list_destination_snapshots(f.dest.id.as_str())
                        .expect("ListDestinationSnapshots");
                let counted = listing
                    .backups
                    .iter()
                    .find(|x| x.backup_id == b2.id.as_str())
                    .map(|x| x.count);
                assert_eq!(counted, Some(1), "{label}: (c) listed under b2");
                let retagged = affected[0]["id"].as_str().expect("id");
                assert!(
                    !listing.unassigned.iter().any(|s| s.id == retagged),
                    "{label}: (c) not unassigned"
                );
                assert!(
                    f.repo.forget_groups(&removed).is_empty(),
                    "{label}: (c) the retention of the old ID selects nothing"
                );
                let untouched: Vec<Vec<String>> = f
                    .repo
                    .all_snapshots()
                    .iter()
                    .filter(|s| s["id"] == longer.as_str())
                    .map(tags)
                    .collect();
                assert_eq!(
                    untouched,
                    vec![vec!["kestic:xxxx22220".to_string()]],
                    "{label}: (a) a tag the old one is a prefix of stays untouched"
                );
                f.b.daemon.stop();
                f.a.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-1: `AdoptBackups` refuses, before any run, (a) an empty list, (b) a backup named
/// twice, (c) a backup that is configured here and (d) one a backup here was taken over from;
/// where a backup came from (e) stays through `UpdateBackup` and (f) is never set by `AddBackup`.
#[test]
fn ac_m6_05_1_adopt_refuses_invalid_requests() {
    run_isolated_test(
        "ac_m6_05_1_adopt_refuses_invalid_requests",
        "KESTIC_M6_05_1R_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let (a, fx) = computer_a(root, &variant, "M6051RA", 3);
                let b = rig(root, &variant, "M6051RB");
                let dest = connect(&b, &fx);
                let client = &b.daemon.client;
                let refused = |ids: &[&str]| {
                    matches!(
                        client.adopt_backups(dest.id.as_str(), ids),
                        Err(KesticDbusError::InvalidInput(_))
                    )
                };
                let b1 = fx.backup.id.as_str();
                assert!(refused(&[]), "{label}: (a) an empty list");
                assert!(refused(&[b1, b1]), "{label}: (b) a backup named twice");
                let own = b.add_backup_to(&dest, "Eigen", |_| {});
                wait_meta_written(client, &own.id);
                assert!(
                    refused(&[own.id.as_str()]),
                    "{label}: (c) a configured backup"
                );
                let b2 = adopt(&b, &dest, &[b1]);
                assert_eq!(b2.len(), 1, "{label}: taken over once");
                assert!(refused(&[b1]), "{label}: (d) a backup taken over already");
                let adoption_runs = state(client)
                    .recent_runs
                    .iter()
                    .filter(|r| matches!(r.kind(), RunKind::Meta { backup_id: None }))
                    .count();
                assert_eq!(
                    adoption_runs, 1,
                    "{label}: no refused request started a run"
                );

                let current = state(client);
                let summary = backup_summary(&current, &b2[0].id);
                let mut changed = summary.backup.clone();
                changed.name = "Umbenannt".to_string();
                changed.adopted_from = None;
                client
                    .update_backup(&changed, &summary.revision)
                    .expect("UpdateBackup");
                let kept = backup_summary(&state(client), &b2[0].id)
                    .backup
                    .adopted_from
                    .clone();
                assert_eq!(
                    kept.as_ref(),
                    Some(&fx.backup.id),
                    "{label}: (e) UpdateBackup keeps where it came from"
                );
                let mut added = own;
                added.id = BackupId::generate().expect("id");
                added.name = "Neu".to_string();
                added.adopted_from = Some(fx.backup.id.clone());
                let added_id = client.add_backup(&added).expect("AddBackup");
                let stored =
                    backup_summary(&state(client), &BackupId::parse(&added_id).expect("id"))
                        .backup
                        .adopted_from
                        .clone();
                assert_eq!(stored, None, "{label}: (f) AddBackup never sets it");
                b.daemon.stop();
                a.daemon.stop();
            }
        },
    );
}

/// IDs of the backups `repo` has metadata snapshots of.
fn meta_ids(repo: &Repo) -> Vec<String> {
    let mut ids: Vec<String> = repo
        .all_snapshots()
        .iter()
        .flat_map(tags)
        .filter_map(|t| t.strip_prefix("kestic-meta:").map(str::to_string))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn adoptable_ids(b: &M3Rig, dest: &Destination) -> Vec<String> {
    b.daemon
        .client
        .list_adoptable_backups(dest.id.as_str())
        .expect("ListAdoptableBackups")
        .backups
        .into_iter()
        .map(|x| x.backup_id)
        .collect()
}

fn configured_from(b: &M3Rig, from: &str) -> Vec<BackupId> {
    state(&b.daemon.client)
        .backups
        .into_iter()
        .filter(|s| s.backup.adopted_from.as_ref().map(BackupId::as_str) == Some(from))
        .map(|s| s.backup.id)
        .collect()
}

/// AC-M6-05-1, AC-M6-05-6: the move of `FOREIGN` stops after part of its snapshots, as when a
/// later `tag` chunk fails: (a) the run ends with an error and (b) the config is unchanged;
/// (c) only `FOREIGN` is offered, not the half-moved backup; taking it over again (d) finishes
/// the move to the same backup, (e) moves every snapshot and (f) writes no third backup ID.
#[test]
fn ac_m6_05_1_interrupted_adoption_resumes_to_the_same_backup() {
    run_isolated_test(
        "ac_m6_05_1_interrupted_adoption_resumes_to_the_same_backup",
        "KESTIC_M6_05_1I_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let f = foreign(root, &variant, "M6051I");
                let second = f.repo.backup(&f.fx.src_dir, "alt", &["kestic:xxxx2222"]);
                f.repo.write_meta(&foreign_backup(&f.fx));
                let before = meta_ids(&f.repo);

                f.b.wrapper.fail("tag", 1, "Fatal: interrupted");
                let run_id =
                    f.b.daemon
                        .client
                        .adopt_backups(f.dest.id.as_str(), &[FOREIGN])
                        .expect("AdoptBackups");
                assert_eq!(
                    wait_run(&f.b.daemon.client, &run_id),
                    RunStatus::Error,
                    "{label}: (a) the run ends with an error"
                );
                assert!(
                    configured_from(&f.b, FOREIGN).is_empty(),
                    "{label}: (b) no backup in the config"
                );
                let started: Vec<String> = meta_ids(&f.repo)
                    .into_iter()
                    .filter(|id| !before.contains(id))
                    .collect();
                assert_eq!(started.len(), 1, "{label}: kestic-meta:b2 was written");
                let b2 = started[0].clone();
                // The first chunk moved, the second did not.
                f.repo.output(&[
                    "tag",
                    "--remove",
                    "kestic:xxxx2222",
                    "--add",
                    &format!("kestic:{b2}"),
                    &second,
                ]);
                let offered = adoptable_ids(&f.b, &f.dest);
                assert!(
                    offered.contains(&FOREIGN.to_string()),
                    "{label}: (c) the origin is offered: {offered:?}"
                );
                assert!(
                    !offered.contains(&b2),
                    "{label}: (c) the half-moved backup is not offered: {offered:?}"
                );

                f.b.wrapper.clear_fail("tag");
                let adopted = adopt(&f.b, &f.dest, &[FOREIGN]);
                assert_eq!(
                    adopted.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
                    vec![b2.as_str()],
                    "{label}: (d) the same backup, finished"
                );
                assert!(
                    f.repo.snapshots("kestic:xxxx2222").is_empty(),
                    "{label}: (e) no snapshot left under the old ID"
                );
                assert_eq!(
                    f.repo.snapshots(&format!("kestic:{b2}")).len(),
                    2,
                    "{label}: (e) both snapshots under b2"
                );
                assert_eq!(
                    meta_ids(&f.repo).len(),
                    before.len() + 1,
                    "{label}: (f) no third backup ID"
                );
                f.b.daemon.stop();
                f.a.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-6: a snapshot another computer removes after the adoption listed it, right before
/// `tag`, (a) does not fail the run; (b) the backup is saved and (c) the other snapshots move.
#[test]
fn ac_m6_05_6_snapshot_removed_before_tag_is_skipped() {
    run_isolated_test(
        "ac_m6_05_6_snapshot_removed_before_tag_is_skipped",
        "KESTIC_M6_05_6S_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::Tag) {
                let label = variant.label;
                let f = foreign(root, &variant, "M6056S");
                let second = f.repo.backup(&f.fx.src_dir, "alt", &["kestic:xxxx2222"]);
                f.repo.write_meta(&foreign_backup(&f.fx));

                f.b.wrapper.hold("tag");
                let run_id =
                    f.b.daemon
                        .client
                        .adopt_backups(f.dest.id.as_str(), &[FOREIGN])
                        .expect("AdoptBackups");
                f.b.wrapper.wait_for('S', "tag", 1, TIMEOUT);
                f.repo.output(&["forget", &second]);
                f.b.wrapper.release("tag");
                assert_eq!(
                    wait_run(&f.b.daemon.client, &run_id),
                    RunStatus::Ok,
                    "{label}: (a) the run ends ok"
                );
                let saved = configured_from(&f.b, FOREIGN);
                assert_eq!(saved.len(), 1, "{label}: (b) the backup is saved");
                let moved = f.repo.snapshots(&format!("kestic:{}", saved[0].as_str()));
                assert_eq!(
                    moved
                        .iter()
                        .map(|s| s["original"].as_str().unwrap_or_default())
                        .collect::<Vec<_>>(),
                    vec![f.snapshot.as_str()],
                    "{label}: (c) the remaining snapshot moved"
                );
                f.b.daemon.stop();
                f.a.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-1, AC-M6-05-6: after B took `b1` over as `b2` and A wrote a new `b1` snapshot,
/// computer C takes `b1` over: (a) C offers both; (b) C's backup gets a third ID, (c) it holds
/// A's new snapshot and (d) `b2`'s snapshots stay untouched.
#[test]
fn ac_m6_05_1_adopting_b1_twice_never_touches_b2() {
    run_isolated_test(
        "ac_m6_05_1_adopting_b1_twice_never_touches_b2",
        "KESTIC_M6_05_1T_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let (a, fx) = computer_a(root, &variant, "M6051TA", 10);
                let repo = Repo::of(&a, &fx);
                repo.backup(&fx.src_dir, "alt", &[&fx.backup.tag()]);
                let b = rig(root, &variant, "M6051TB");
                let dest_b = connect(&b, &fx);
                let b2 = adopt(&b, &dest_b, &[fx.backup.id.as_str()])[0].clone();
                let b2_snapshots = repo.snapshots(&b2.tag());
                let new_b1 = repo.backup(&fx.src_dir, "alt", &[&fx.backup.tag()]);
                b.daemon.stop();

                let c = rig(root, &variant, "M6051TC");
                let dest_c = connect(&c, &fx);
                let mut offered = adoptable_ids(&c, &dest_c);
                offered.sort();
                let mut expected = vec![
                    fx.backup.id.as_str().to_string(),
                    b2.id.as_str().to_string(),
                ];
                expected.sort();
                assert_eq!(offered, expected, "{label}: (a) C offers b1 and b2");
                let b3 = adopt(&c, &dest_c, &[fx.backup.id.as_str()])[0].clone();
                assert_ne!(b3.id, b2.id, "{label}: (b) not b2's ID");
                assert_ne!(b3.id, fx.backup.id, "{label}: (b) not b1's ID");
                let moved = repo.snapshots(&b3.tag());
                assert_eq!(
                    moved
                        .iter()
                        .map(|s| s["original"].as_str().unwrap_or_default())
                        .collect::<Vec<_>>(),
                    vec![new_b1.as_str()],
                    "{label}: (c) b3 holds A's new snapshot"
                );
                assert_eq!(
                    repo.snapshots(&b2.tag()),
                    b2_snapshots,
                    "{label}: (d) b2 untouched"
                );
                c.daemon.stop();
                a.daemon.stop();
            }
        },
    );
}

/// The maintenance of destination `dest` as daemon `client` saved it.
fn maintenance(client: &KesticClient, dest: &Destination) -> MaintenanceSchedule {
    state(client)
        .config
        .destinations
        .into_iter()
        .find(|d| d.id == dest.id)
        .expect("the destination")
        .maintenance
}

/// AC-M6-05-7 (a), (c): a repository with Kestic backups of this computer and of `alt` and with
/// snapshots without a Kestic tag: (a) `GetRepositorySummary` names the repository ID, the
/// snapshots without metadata snapshots, the Kestic backups per host and the untagged
/// snapshots; (c) connecting it saves prune and check «Manual only», also after a restart.
#[test]
fn ac_m6_05_7_repository_summary_and_manual_only() {
    run_isolated_test(
        "ac_m6_05_7_repository_summary_and_manual_only",
        "KESTIC_M6_05_7_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let this = current_local_hostname();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let (a, fx) = computer_a(root, &variant, "M6057A", 3);
                run_backup(&a.daemon.client, &fx.backup.id);
                let repo = Repo::of(&a, &fx);
                repo.backup(&fx.src_dir, "alt", &["kestic:xxxx3333"]);
                repo.backup(&fx.src_dir, "alt", &["kestic:xxxx3333"]);
                repo.backup(&fx.src_dir, "alt", &["kestic:xxxx4444", "fotos"]);
                repo.backup(&fx.src_dir, "alt", &["script"]);
                repo.backup(&fx.src_dir, &this, &[]);
                let b = rig(root, &variant, "M6057B");
                let dest = connect(&b, &fx);

                let summary = b
                    .daemon
                    .client
                    .get_repository_summary(dest.id.as_str())
                    .expect("GetRepositorySummary");
                assert_eq!(summary.error_kind, None, "{label}: listed: {summary:?}");
                let config: serde_json::Value =
                    serde_json::from_slice(&repo.output(&["cat", "config", "--no-lock"]))
                        .expect("config json");
                assert_eq!(
                    summary.repository_id.as_deref(),
                    config["id"].as_str(),
                    "{label}: (a) repository ID"
                );
                assert_eq!(
                    summary.snapshot_count, 6,
                    "{label}: (a) snapshots without metadata snapshots"
                );
                let mut hosts: Vec<(String, u64, bool)> = summary
                    .hosts
                    .iter()
                    .map(|h| (h.hostname.clone(), h.backup_count, h.this_computer))
                    .collect();
                hosts.sort();
                let mut expected = vec![("alt".to_string(), 2, false), (this.clone(), 1, true)];
                expected.sort();
                assert_eq!(hosts, expected, "{label}: (a) Kestic backups per host");
                assert_eq!(
                    summary.untagged_count, 2,
                    "{label}: (a) snapshots without a Kestic tag"
                );

                let manual = MaintenanceSchedule {
                    prune: MaintenanceEntrySchedule::ManualOnly,
                    check: MaintenanceEntrySchedule::ManualOnly,
                };
                assert_eq!(
                    maintenance(&b.daemon.client, &dest),
                    manual,
                    "{label}: (c) maintenance manual only"
                );
                b.daemon.stop();
                let b = rig(root, &variant, "M6057B");
                assert_eq!(
                    maintenance(&b.daemon.client, &dest),
                    manual,
                    "{label}: (c) still manual only after a restart"
                );
                b.daemon.stop();
                a.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-7 (c): without snapshots of another host the default maintenance stays, when
/// connecting a repository with only this computer's snapshots, an empty one, or a new one.
#[test]
fn ac_m6_05_7_connect_own_snapshots_keeps_default() {
    run_isolated_test(
        "ac_m6_05_7_connect_own_snapshots_keeps_default",
        "KESTIC_M6_05_7_OWN_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (a, fx) = computer_a(root, &variant, "M6057C", 3);
            run_backup(&a.daemon.client, &fx.backup.id);
            Repo::of(&a, &fx).backup(&fx.src_dir, &current_local_hostname(), &["script"]);
            let b = rig(root, &variant, "M6057D");
            let dest = connect(&b, &fx);
            assert_eq!(
                maintenance(&b.daemon.client, &dest),
                MaintenanceSchedule::default(),
                "(c) only own snapshots: default maintenance"
            );
            let empty = b.add_destination("Leer", |_| {});
            assert_eq!(
                maintenance(&b.daemon.client, &empty),
                MaintenanceSchedule::default(),
                "(c) empty repository: default maintenance"
            );
            let new_repo_dir = root.join("M6057D-new-repo");
            std::fs::create_dir_all(&new_repo_dir).expect("folder of the new repository");
            let new_repo = Destination::new("Neu", DestinationKind::Local { path: new_repo_dir })
                .expect("dest");
            b.daemon
                .client
                .add_destination(
                    &new_repo,
                    "init",
                    &kestic_test_support::password::strong_password(),
                    &BackendSecrets::default(),
                )
                .expect("init the destination");
            assert_eq!(
                maintenance(&b.daemon.client, &new_repo),
                MaintenanceSchedule::default(),
                "(c) new repository: default maintenance"
            );
            b.daemon.stop();
            a.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (c): a password that is also a word of restic's snapshot JSON does not spoil the
/// listing: a repository with only this computer's snapshots keeps the default. The word is the
/// key that holds this computer's host name in restic's own output, read at runtime.
#[test]
fn ac_m6_05_7_connect_short_password_keeps_default() {
    run_isolated_test(
        "ac_m6_05_7_connect_short_password_keeps_default",
        "KESTIC_M6_05_7_SHORT_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let b = rig(root, &variant, "M6057G");
            let mut repo = Repo {
                bin: variant.bin,
                dir: root.join("M6057G-short-repo"),
                password: kestic_test_support::password::strong_password(),
                cache: root.join("M6057G-reader-cache"),
            };
            repo.output(&["init"]);
            let src = root.join("M6057G-src");
            std::fs::create_dir_all(&src).expect("source folder");
            std::fs::write(src.join("a.txt"), b"a").expect("source file");
            let this_host = current_local_hostname();
            repo.backup(&src, &this_host, &["script"]);

            let snapshots = repo.all_snapshots();
            let word = snapshots[0]
                .as_object()
                .expect("snapshot object")
                .iter()
                .find(|(_, value)| value.as_str() == Some(this_host.as_str()))
                .map(|(key, _)| key.clone())
                .expect("the key of the host name");
            let new_password_file = root.join("M6057G-new-password");
            std::fs::write(&new_password_file, &word).expect("new password file");
            let new_password_path = new_password_file.to_string_lossy().into_owned();
            repo.output(&["key", "passwd", "--new-password-file", &new_password_path]);
            repo.password = word;

            let dest = Destination::new(
                "Kurz",
                DestinationKind::Local {
                    path: repo.dir.clone(),
                },
            )
            .expect("dest");
            b.daemon
                .client
                .add_destination(&dest, "connect", &repo.password, &BackendSecrets::default())
                .expect("connect the destination");
            assert_eq!(
                maintenance(&b.daemon.client, &dest),
                MaintenanceSchedule::default(),
                "(c) password that is a key of the snapshot JSON, only own snapshots: default maintenance"
            );
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (c): when the snapshots cannot be listed after `cat config`, because restic fails
/// or does not answer, the hosts are unknown: the destination is saved with prune and check
/// «Manual only», and a listing that hangs ends within the time limit of a connection test.
#[test]
fn ac_m6_05_7_connect_listing_fails_is_manual_only() {
    run_isolated_test(
        "ac_m6_05_7_connect_listing_fails_is_manual_only",
        "KESTIC_M6_05_7_FAIL_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (a, fx) = computer_a(root, &variant, "M6057E", 3);
            let b = rig(root, &variant, "M6057F");
            let manual = MaintenanceSchedule {
                prune: MaintenanceEntrySchedule::ManualOnly,
                check: MaintenanceEntrySchedule::ManualOnly,
            };

            b.wrapper
                .fail("snapshots", 1, "Fatal: unable to list snapshots");
            let failed = connect(&b, &fx);
            assert_eq!(
                maintenance(&b.daemon.client, &failed),
                manual,
                "(c) listing failed: manual only"
            );
            b.wrapper.clear_fail("snapshots");
            b.daemon
                .client
                .remove_destination(failed.id.as_str())
                .expect("RemoveDestination");

            b.wrapper.hold("snapshots");
            let started = std::time::Instant::now();
            let hung = connect(&b, &fx);
            let took = started.elapsed();
            assert!(
                took < Duration::from_secs(40),
                "(c) a hanging listing ends within the limit: {took:?}"
            );
            assert_eq!(
                maintenance(&b.daemon.client, &hung),
                manual,
                "(c) listing hung: manual only"
            );
            b.daemon.stop();
            a.daemon.stop();
        },
    );
}

/// Regression: `RemoveDestination` refuses with `AlreadyRunning` while `AdoptBackups` is active
/// on that destination (even before any adopted backup is saved in `config.toml`).
#[test]
fn remove_destination_refused_while_adopt_backups_active() {
    run_isolated_test(
        "remove_destination_refused_while_adopt_backups_active",
        "KESTIC_M6_05_REMOVE_WHILE_ADOPT_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let f = foreign(root, &variant, "M605RM");
            f.repo.write_meta(&foreign_backup(&f.fx));

            f.b.wrapper.hold("tag");
            let run_id =
                f.b.daemon
                    .client
                    .adopt_backups(f.dest.id.as_str(), &[FOREIGN])
                    .expect("AdoptBackups");
            f.b.wrapper.wait_for('S', "tag", 1, TIMEOUT);

            let refused =
                f.b.daemon
                    .client
                    .remove_destination(f.dest.id.as_str())
                    .expect_err("RemoveDestination must be refused while AdoptBackups runs");
            assert_dbus_error_name(&refused, "net.daester.Kestic.Error.AlreadyRunning");

            f.b.wrapper.release("tag");
            assert_eq!(
                wait_run(&f.b.daemon.client, &run_id),
                RunStatus::Ok,
                "adoption finishes ok after release"
            );
            f.b.daemon.stop();
            f.a.daemon.stop();
        },
    );
}

/// #485-2: when `AdoptBackups` fails with exit 11 (`Locked`) due to a local stale lock, the
/// daemon runs `detect_stale_locks` and sets `has_stale_lock = true` on the destination DTO;
/// `UnlockDestination` clears it, and a succeeding adoption (`RunStatus::Ok`) also clears
/// `dest_stale_locks` to `0`.
#[test]
fn adopt_locked_by_stale_lock_sets_has_stale_lock_and_ok_clears_it() {
    run_isolated_test(
        "adopt_locked_by_stale_lock_sets_has_stale_lock_and_ok_clears_it",
        "KESTIC_M6_485_ADOPT_STALE_LOCK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                run_adopt_stale_lock_case(root, &variant);
            }
        },
    );
}

fn run_adopt_stale_lock_case(root: &Path, variant: &ResticVariant) {
    let f = foreign(root, variant, "M6485LK");
    f.repo.write_meta(&foreign_backup(&f.fx));

    // Create a large enough source so a non-exclusive `restic backup` can be SIGKILLed
    // while holding its lock, matching the real SFTP-stale-lock scenario.
    let lock_src = root.join(variant.sub("M6485LK_lock_src"));
    write_incompressible_dataset(&lock_src, 16, 1024 * 1024);
    let leave_stale_non_exclusive_lock = || {
        let mut cmd = f.repo.cmd();
        cmd.args(["backup", "--tag", "kestic:tmp99999"]);
        cmd.arg(&lock_src);
        let mut child = hold_repo_lock(cmd, &f.fx.repo_dir);
        child.kill().expect("SIGKILL backup to leave stale lock");
        child.wait().expect("reap SIGKILLed backup");
        assert!(
            find_lock_file(&f.fx.repo_dir.join("locks")).is_some(),
            "precondition: stale lock file exists"
        );
    };

    let client = &f.b.daemon.client;
    leave_stale_non_exclusive_lock();

    // (a) Adoption fails with Locked and surfaces `has_stale_lock = true`.
    let locked_run_id = client
        .adopt_backups(f.dest.id.as_str(), &[FOREIGN])
        .expect("AdoptBackups with stale lock");
    assert_eq!(
        wait_run(client, &locked_run_id),
        RunStatus::Error,
        "#485-2 (a): adoption fails when repository has stale lock ({})",
        variant.label
    );
    let locked_state = state(client);
    let locked_run = locked_state
        .recent_runs
        .iter()
        .find(|r| r.id().as_str() == locked_run_id)
        .expect("failed adopt run in recent_runs");
    assert_eq!(
        locked_run.error_kind(),
        Some(ErrorKind::Locked),
        "#485-2 (a): run error_kind is Locked ({})",
        variant.label
    );
    let dest_after_locked = dest_summary(&locked_state, &f.dest.id);
    assert!(
        dest_after_locked.has_stale_lock,
        "#485-2 (a): destination DTO must report has_stale_lock = true ({})",
        variant.label
    );
    assert!(
        dest_after_locked.stale_lock_count >= 1,
        "#485-2 (a): destination DTO must report stale_lock_count >= 1 ({})",
        variant.label
    );

    // (b) UnlockDestination removes the stale lock and clears `has_stale_lock`.
    let removed = client
        .unlock_destination(f.dest.id.as_str())
        .expect("UnlockDestination");
    assert!(
        removed >= 1,
        "#485-2 (b): unlock removes the stale lock ({})",
        variant.label
    );
    let after_unlock_state = state(client);
    let after_unlock = dest_summary(&after_unlock_state, &f.dest.id);
    assert!(
        !after_unlock.has_stale_lock && after_unlock.stale_lock_count == 0,
        "#485-2 (b): UnlockDestination clears has_stale_lock ({})",
        variant.label
    );

    // (c) Re-trigger stale lock detection, remove lock externally (bypassing
    // UnlockDestination), then verify succeeding adoption clears `dest_stale_locks` to 0.
    leave_stale_non_exclusive_lock();
    let locked_again = client
        .adopt_backups(f.dest.id.as_str(), &[FOREIGN])
        .expect("second AdoptBackups with stale lock");
    assert_eq!(wait_run(client, &locked_again), RunStatus::Error);
    assert!(
        dest_summary(&state(client), &f.dest.id).has_stale_lock,
        "#485-2 (c): precondition has_stale_lock = true before external lock removal"
    );
    for entry in std::fs::read_dir(f.fx.repo_dir.join("locks"))
        .expect("read locks")
        .map_while(Result::ok)
    {
        std::fs::remove_file(entry.path()).expect("remove lock externally");
    }
    let ok_run_id = client
        .adopt_backups(f.dest.id.as_str(), &[FOREIGN])
        .expect("AdoptBackups after external lock removal");
    assert_eq!(
        wait_run(client, &ok_run_id),
        RunStatus::Ok,
        "#485-2 (c): adoption succeeds once lock is gone ({})",
        variant.label
    );
    let after_ok_state = state(client);
    let after_ok = dest_summary(&after_ok_state, &f.dest.id);
    assert!(
        !after_ok.has_stale_lock && after_ok.stale_lock_count == 0,
        "#485-2 (c): succeeding adoption clears has_stale_lock to false ({})",
        variant.label
    );

    f.b.daemon.stop();
    f.a.daemon.stop();
}

/// AC-M9-706-2: adopting a backup whose metadata snapshot carries `Schedule::OnConnect` onto a
/// non-removable destination downgrades its schedule to `Schedule::ManualOnly` (instead of
/// retagging snapshots before config validation rejects `OnConnect`), leaving zero orphaned
/// snapshots and recording `ManualOnly` in `GetState`, `config.toml`, and `kestic-meta:<new>`.
#[test]
fn ac_m9_706_2_adopt_on_connect_onto_non_removable_succeeds_without_orphans() {
    run_isolated_test(
        "ac_m9_706_2_adopt_on_connect_onto_non_removable_succeeds_without_orphans",
        "KESTIC_M9_706_2_ADOPT_INNER",
        |root| {
            let variant = latest_variant();
            let _fakes = StdFakes::start();
            let a = rig(root, &variant, "M97062A");
            let fx = a.add_backup("Seed", |_| {});
            let repo = Repo::of(&a, &fx);
            let src = root.join(&a.sub).join("foreign-src");
            std::fs::create_dir_all(&src).expect("mkdir src");
            std::fs::write(src.join("file.txt"), b"adopt-on-connect").expect("write file");

            let old_id = BackupId::parse(FOREIGN).expect("foreign id");
            let mut foreign_backup = Backup::with_id(
                old_id.clone(),
                "PlugBackup",
                Source::folder(&src),
                fx.dest.id.clone(),
            )
            .expect("foreign backup");
            foreign_backup.schedule = Schedule::OnConnect {
                min_interval_hours: 12,
            };
            let _snap_id = repo.backup(&src, "alt", &[&foreign_backup.tag()]);
            repo.write_meta(&foreign_backup);
            a.daemon.stop();

            // Connect on a second daemon as a non-removable local destination (/srv-style path).
            let b = rig(root, &variant, "M97062B");
            let non_rem_dest = Destination::new(
                "LocalFixed",
                DestinationKind::Local {
                    path: fx.repo_dir.clone(),
                },
            )
            .expect("non-removable dest");
            assert!(
                !non_rem_dest.is_removable_or_legacy_media(),
                "precondition: target destination must not be removable"
            );
            b.daemon
                .client
                .add_destination(
                    &non_rem_dest,
                    "connect",
                    &fx.password,
                    &BackendSecrets::default(),
                )
                .expect("connect non-removable dest");

            let run_id = b
                .daemon
                .client
                .adopt_backups(non_rem_dest.id.as_str(), &[FOREIGN])
                .expect("AdoptBackups");
            assert_eq!(
                wait_run(&b.daemon.client, &run_id),
                RunStatus::Ok,
                "AC-M9-706-2: adoption onto non-removable dest must succeed"
            );

            let st = state(&b.daemon.client);
            let adopted = st
                .backups
                .iter()
                .find(|s| s.backup.adopted_from.as_ref() == Some(&old_id))
                .expect("adopted backup present in GetState");
            assert_eq!(
                adopted.backup.schedule,
                Schedule::ManualOnly,
                "AC-M9-706-2: schedule in GetState must downgrade to ManualOnly"
            );

            let cfg_text = std::fs::read_to_string(common::m3::daemon_paths(root, &b.sub).0)
                .expect("read config.toml");
            let cfg = kestic_core::config::parse_config_str(&cfg_text).expect("parse config.toml");
            let cfg_backup = cfg
                .backups
                .iter()
                .find(|bk| bk.id == adopted.backup.id)
                .expect("adopted backup persisted in config.toml");
            assert_eq!(
                cfg_backup.schedule,
                Schedule::ManualOnly,
                "AC-M9-706-2: schedule in config.toml must be ManualOnly"
            );

            let meta_doc = repo.document(&adopted.backup.id);
            assert_eq!(
                meta_doc.backup.schedule,
                Schedule::ManualOnly,
                "AC-M9-706-2: kestic-meta:<new> must record ManualOnly"
            );

            let old_tag = format!("kestic:{FOREIGN}");
            let new_tag = format!("kestic:{}", adopted.backup.id);
            let all_snaps = repo.all_snapshots();
            assert!(
                !all_snaps.iter().any(|s| {
                    let ts = backup_tags(s);
                    ts.len() == 1 && ts[0] == old_tag
                }),
                "AC-M9-706-2: zero backup snapshots may remain solely under kestic:{FOREIGN}"
            );
            assert!(
                all_snaps.iter().any(|s| backup_tags(s).contains(&new_tag)),
                "AC-M9-706-2: retagged backup snapshot must carry {new_tag}"
            );

            b.daemon.stop();
        },
    );
}
