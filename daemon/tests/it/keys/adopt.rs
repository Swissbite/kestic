// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Adopting backups of another computer (`M6-S05`: `AC-M6-05-1`, `-2`, `-5`, `-6`, `-7`,
//! `#485-2`, `AC-M9-706-2`).

use crate::common;

use common::VersionDependent;
use common::daemon_rig::{DaemonRig, daemon_paths};
use common::fakes::StdFakes;
use common::fixtures::write_incompressible_dataset;
use common::isolation::{ResticVariant, latest_variant, restic_variants_all, run_isolated_test};
use common::restic_spy::{hold_repo_lock, restic_repo_cmd};
use common::state_wait::{
    assert_dbus_error_name, backup_summary, dest_summary, wait_for_run_finished, wait_for_state,
};
use kestic_core::maintenance::current_local_hostname;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys, parse_meta_document};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, KeepCount,
    MaintenanceEntrySchedule, MaintenanceSchedule, RetentionPolicy, Run, RunKind, RunStatus,
    Schedule, Source, TimeOfDay,
};
use kestic_daemon::dbus_api::{BackendSecrets, DaemonStateDto, KesticClient, KesticDbusError};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::find_lock_file;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);
const FOREIGN: &str = "xxxx2222";

fn rig(root: &Path, variant: &ResticVariant, base: &str) -> DaemonRig {
    DaemonRig::start(root, variant, base, START, |opts| {
        opts.enable_meta_snapshots = true;
    })
}

fn state(client: &KesticClient) -> DaemonStateDto {
    client.get_state().expect("GetState")
}

struct Repo {
    bin: PathBuf,
    dir: PathBuf,
    password: String,
    cache: PathBuf,
}

impl Repo {
    fn seed(root: &Path, sub: &str, bin: &Path) -> Self {
        let dir = root.join(sub).join("seed-repo");
        let cache = root.join(sub).join("reader-cache");
        let password = strong_password();
        copy_template_repo_with_passwords(bin, &dir, &password, None);
        Self {
            bin: bin.to_path_buf(),
            dir,
            password,
            cache,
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

    fn backup(&self, dir: &Path, host: &str, tags: &[&str]) -> String {
        self.backup_at(dir, host, tags, None)
    }

    fn backup_at(&self, dir: &Path, host: &str, tags: &[&str], time: Option<&str>) -> String {
        let mut args = vec!["backup", "--json", "--host", host];
        for tag in tags {
            args.extend(["--tag", tag]);
        }
        if let Some(t) = time {
            args.extend(["--time", t]);
        }
        let dir_s = dir.to_string_lossy().into_owned();
        args.push(&dir_s);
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

fn connect(b: &DaemonRig, repo: &Repo) -> Destination {
    let dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: repo.dir.clone(),
        },
    )
    .expect("dest");
    b.daemon
        .client
        .add_destination(&dest, "connect", &repo.password, &BackendSecrets::default())
        .expect("connect the destination");
    dest
}

fn wait_run(client: &KesticClient, run_id: &str) -> RunStatus {
    wait_for_run_finished(client, run_id, TIMEOUT).status()
}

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
    assert_eq!(
        backup_summary(&ended, id)
            .last_run
            .as_ref()
            .map(Run::status),
        Some(RunStatus::Ok),
    );
}

fn adopt(b: &DaemonRig, dest: &Destination, ids: &[&str]) -> Vec<Backup> {
    let run_id = b
        .daemon
        .client
        .adopt_backups(dest.id.as_str(), ids)
        .expect("AdoptBackups");
    assert_eq!(wait_run(&b.daemon.client, &run_id), RunStatus::Ok);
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

fn seed_foreign_backup(
    root: &Path,
    sub: &str,
    bin: &Path,
    id: &str,
    keep: u32,
    write_meta: bool,
) -> (Repo, Backup, PathBuf, String) {
    let repo = Repo::seed(root, sub, bin);
    let src = root.join(sub).join("src");
    fs::create_dir_all(&src).expect("mkdir src");
    fs::write(src.join("data.txt"), b"adopt-payload").expect("write src");
    let mut b = Backup::with_id(
        BackupId::parse(id).expect("id"),
        "Fotos",
        Source::folder(&src),
        DestinationId::generate().expect("dest id"),
    )
    .expect("backup");
    b.excludes.lines = vec!["**/*.tmp".to_string()];
    b.excludes.exclude_caches = true;
    b.schedule = Schedule::Daily {
        time: TimeOfDay::new(21, 30).expect("valid time"),
    };
    b.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(keep)),
        ..RetentionPolicy::empty()
    };
    let snap = repo.backup_at(&src, "alt", &[&b.tag()], Some("2026-11-30 09:00:00"));
    if write_meta {
        repo.write_meta(&b);
    }
    (repo, b, src, snap)
}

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

fn adoptable_ids(b: &DaemonRig, dest: &Destination) -> Vec<String> {
    b.daemon
        .client
        .list_adoptable_backups(dest.id.as_str())
        .expect("ListAdoptableBackups")
        .backups
        .into_iter()
        .map(|x| x.backup_id)
        .collect()
}

fn configured_from(b: &DaemonRig, from: &str) -> Vec<BackupId> {
    state(&b.daemon.client)
        .backups
        .into_iter()
        .filter(|s| s.backup.adopted_from.as_ref().map(BackupId::as_str) == Some(from))
        .map(|s| s.backup.id)
        .collect()
}

fn maintenance(client: &KesticClient, dest: &Destination) -> MaintenanceSchedule {
    state(client)
        .config
        .destinations
        .into_iter()
        .find(|d| d.id == dest.id)
        .expect("the destination")
        .maintenance
}

/// AC-M6-05-1: daemon B connects A's repository and takes `b1` over: new backup `b2 != b1`
/// with `b1`'s definition, `kestic-meta:b2`, and B's own key.
#[test]
fn ac_m6_05_1_adopt_creates_a_new_backup_with_the_same_definition() {
    run_isolated_test(
        "ac_m6_05_1_adopt_creates_a_new_backup_with_the_same_definition",
        "KESTIC_M6_05_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, b1, _, _) =
                seed_foreign_backup(root, "M6051A", &variant.bin, "aaaa2222", 3, true);
            let b = rig(root, &variant, "M6051B");
            let dest = connect(&b, &repo);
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
                vec![b1.id.as_str()],
            );

            let adopted = adopt(&b, &dest, &[b1.id.as_str()]);
            assert_eq!(adopted.len(), 1);
            let b2 = &adopted[0];
            assert_ne!(b2.id, b1.id);
            assert_eq!(b2.adopted_from.as_ref(), Some(&b1.id));
            assert!(
                b.daemon
                    .client
                    .list_adoptable_backups(dest.id.as_str())
                    .expect("ListAdoptableBackups")
                    .backups
                    .is_empty()
            );
            assert_eq!(b2.destination_id, dest.id);
            let document = repo.document(&b2.id);
            assert_eq!(document.backup.adopted_from.as_ref(), Some(&b1.id));
            assert_eq!(b2.name, b1.name);
            assert_eq!(b2.source, b1.source);
            assert_eq!(b2.excludes, b1.excludes);
            assert_eq!(b2.schedule, b1.schedule);
            assert_eq!(b2.retention, b1.retention);
            assert!(!backup_summary(&state(&b.daemon.client), &b2.id).meta_pending);
            assert!(repo.document(&b1.id).backup.adopted_from.is_none());
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-2: B's first backup of `b2` after taking over `b1` has one of A's snapshots as
/// parent and groups A's and B's snapshots in one retention group.
#[test]
fn ac_m6_05_2_first_backup_finds_a_parent_and_one_retention_group() {
    run_isolated_test(
        "ac_m6_05_2_first_backup_finds_a_parent_and_one_retention_group",
        "KESTIC_M6_05_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, b1, _, from_a) =
                seed_foreign_backup(root, "M6052A", &variant.bin, "aaaa2222", 10, true);
            let b = rig(root, &variant, "M6052B");
            let dest = connect(&b, &repo);
            let b2 = &adopt(&b, &dest, &[b1.id.as_str()])[0];
            run_backup(&b.daemon.client, &b2.id);

            let snapshots = repo.snapshots(&b2.tag());
            let own: Vec<&serde_json::Value> = snapshots
                .iter()
                .filter(|s| s["hostname"] != "alt")
                .collect();
            assert_eq!(own.len(), 1);
            let parent: Vec<&serde_json::Value> = snapshots
                .iter()
                .filter(|s| s["id"] == own[0]["parent"])
                .collect();
            assert_eq!(
                parent.first().and_then(|p| p["original"].as_str()),
                Some(from_a.as_str()),
            );
            assert_eq!(repo.forget_groups(&b2.tag()).len(), 1);
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-2 (b): A keeps backing up `b1` after B took it over as `b2`; `b2`'s retention
/// never removes A's new snapshot, and does remove the older `b2` snapshot.
#[test]
fn ac_m6_05_2_retention_of_b2_never_removes_new_b1_snapshots() {
    run_isolated_test(
        "ac_m6_05_2_retention_of_b2_never_removes_new_b1_snapshots",
        "KESTIC_M6_05_R_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, b1, src, _) =
                seed_foreign_backup(root, "M605RA", &variant.bin, "aaaa3333", 1, true);
            let b = rig(root, &variant, "M605RB");
            let dest = connect(&b, &repo);
            let b2 = adopt(&b, &dest, &[b1.id.as_str()])[0].clone();
            let retagged: Vec<String> = repo
                .snapshots(&b2.tag())
                .iter()
                .map(|s| s["id"].as_str().expect("id").to_string())
                .collect();

            let new_b1_id = repo.backup(&src, "alt", &[&b1.tag()]);
            run_backup(&b.daemon.client, &b2.id);

            let left: Vec<String> = repo
                .all_snapshots()
                .iter()
                .map(|s| s["id"].as_str().expect("id").to_string())
                .collect();
            assert!(left.contains(&new_b1_id));
            assert!(retagged.iter().all(|id| !left.contains(id)));
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-5: snapshots of an unknown backup ID are orphaned without metadata, and described +
/// adoptable with metadata.
#[test]
fn ac_m6_05_5_orphaned_and_adoptable() {
    run_isolated_test(
        "ac_m6_05_5_orphaned_and_adoptable",
        "KESTIC_M6_05_5_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, foreign_bk, src, snap) =
                seed_foreign_backup(root, "M6055A", &variant.bin, FOREIGN, 3, false);
            let b = rig(root, &variant, "M6055B");
            let dest = connect(&b, &repo);
            let client = &b.daemon.client;

            let listing = client
                .list_destination_snapshots(dest.id.as_str())
                .expect("ListDestinationSnapshots");
            assert!(listing.orphaned.iter().any(|o| o.backup_id == FOREIGN));
            assert!(!listing.unassigned.iter().any(|s| s.id == snap));
            assert!(
                !client
                    .list_adoptable_backups(dest.id.as_str())
                    .expect("ListAdoptableBackups")
                    .backups
                    .iter()
                    .any(|x| x.backup_id == FOREIGN)
            );

            repo.write_meta(&foreign_bk);
            let listing = client
                .list_destination_snapshots(dest.id.as_str())
                .expect("ListDestinationSnapshots");
            assert!(listing.described.iter().any(|o| o.backup_id == FOREIGN));
            let adoptable = client
                .list_adoptable_backups(dest.id.as_str())
                .expect("ListAdoptableBackups");
            let entry = adoptable
                .backups
                .iter()
                .find(|x| x.backup_id == FOREIGN)
                .expect("adoptable");
            assert_eq!(entry.name.as_deref(), Some("Fotos"));
            assert_eq!(
                entry.source.as_deref(),
                Some(src.to_string_lossy().as_ref())
            );
            assert_eq!(entry.snapshot_count, 1);
            assert_eq!(entry.latest_hostname.as_deref(), Some("alt"));
            assert!(entry.latest_time.is_some() && entry.unreadable.is_none());
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-6: taking `FOREIGN` over as `b2` replaces the backup tag in one `restic tag` call,
/// keeps other tags and prefix-colliding tags untouched, and lists under `b2`.
#[test]
fn ac_m6_05_6_adopt_replaces_the_backup_tag() {
    run_isolated_test(
        "ac_m6_05_6_adopt_replaces_the_backup_tag",
        "KESTIC_M6_05_6_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let repo = Repo::seed(root, "M6056A", &variant.bin);
            let src = root.join("M6056A").join("src");
            fs::create_dir_all(&src).expect("mkdir src");
            fs::write(src.join("data.txt"), b"adopt-payload").expect("write src");
            let snap = repo.backup_at(
                &src,
                "alt",
                &[&format!("kestic:{FOREIGN}"), "fotos"],
                Some("2026-11-30 09:00:00"),
            );
            let foreign_bk = Backup::with_id(
                BackupId::parse(FOREIGN).expect("id"),
                "Fotos",
                Source::folder(&src),
                DestinationId::generate().expect("dest id"),
            )
            .expect("backup");
            repo.write_meta(&foreign_bk);
            let longer = repo.backup(&src, "alt", &["kestic:xxxx22220"]);
            let b = rig(root, &variant, "M6056B");
            let dest = connect(&b, &repo);
            let b2 = &adopt(&b, &dest, &[FOREIGN])[0];

            let affected: Vec<serde_json::Value> = repo
                .all_snapshots()
                .into_iter()
                .filter(|s| s["original"] == snap.as_str())
                .collect();
            assert_eq!(affected.len(), 1);
            assert_eq!(backup_tags(&affected[0]), vec![b2.tag()]);
            assert!(tags(&affected[0]).contains(&"fotos".to_string()));
            let calls = b.wrapper.of('S', "tag");
            assert_eq!(calls.len(), 1);
            let args: Vec<&str> = calls[0].detail.split_whitespace().collect();
            let removed = format!("kestic:{FOREIGN}");
            assert!(args.windows(2).any(|w| w == ["--remove", removed.as_str()]));
            assert!(args.windows(2).any(|w| w == ["--add", b2.tag().as_str()]));
            let listing = b
                .daemon
                .client
                .list_destination_snapshots(dest.id.as_str())
                .expect("ListDestinationSnapshots");
            assert_eq!(
                listing
                    .backups
                    .iter()
                    .find(|x| x.backup_id == b2.id.as_str())
                    .map(|x| x.count),
                Some(1)
            );
            let retagged = affected[0]["id"].as_str().expect("id");
            assert!(!listing.unassigned.iter().any(|s| s.id == retagged));
            assert!(repo.forget_groups(&removed).is_empty());
            let untouched: Vec<Vec<String>> = repo
                .all_snapshots()
                .iter()
                .filter(|s| s["id"] == longer.as_str())
                .map(tags)
                .collect();
            assert_eq!(untouched, vec![vec!["kestic:xxxx22220".to_string()]]);
            let _ = foreign_bk;
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-1: `AdoptBackups` refuses empty/duplicate/configured/already-adopted lists before
/// any run, and `UpdateBackup`/`AddBackup` preserve/ignore `adopted_from`.
#[test]
fn ac_m6_05_1_adopt_refuses_invalid_requests() {
    run_isolated_test(
        "ac_m6_05_1_adopt_refuses_invalid_requests",
        "KESTIC_M6_05_1R_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, b1, _, _) =
                seed_foreign_backup(root, "M6051RA", &variant.bin, "aaaa4444", 3, true);
            let b = rig(root, &variant, "M6051RB");
            let dest = connect(&b, &repo);
            let client = &b.daemon.client;
            let refused = |ids: &[&str]| {
                matches!(
                    client.adopt_backups(dest.id.as_str(), ids),
                    Err(KesticDbusError::InvalidInput(_))
                )
            };
            assert!(refused(&[]));
            assert!(refused(&[b1.id.as_str(), b1.id.as_str()]));
            let own = b.add_backup_to(&dest, "Eigen", |_| {});
            wait_for_state(client, TIMEOUT, "meta written", |s| {
                !backup_summary(s, &own.id).meta_pending
            });
            assert!(refused(&[own.id.as_str()]));
            let b2 = adopt(&b, &dest, &[b1.id.as_str()]);
            assert_eq!(b2.len(), 1);
            assert!(refused(&[b1.id.as_str()]));
            let adoption_runs = state(client)
                .recent_runs
                .iter()
                .filter(|r| matches!(r.kind(), RunKind::Meta { backup_id: None }))
                .count();
            assert_eq!(adoption_runs, 1);

            let current = state(client);
            let summary = backup_summary(&current, &b2[0].id);
            let mut changed = summary.backup.clone();
            changed.name = "Umbenannt".to_string();
            changed.adopted_from = None;
            client
                .update_backup(&changed, &summary.revision)
                .expect("UpdateBackup");
            assert_eq!(
                backup_summary(&state(client), &b2[0].id)
                    .backup
                    .adopted_from,
                Some(b1.id.clone())
            );
            let mut added = own;
            added.id = BackupId::generate().expect("id");
            added.name = "Neu".to_string();
            added.adopted_from = Some(b1.id);
            let added_id = client.add_backup(&added).expect("AddBackup");
            assert_eq!(
                backup_summary(&state(client), &BackupId::parse(&added_id).expect("id"))
                    .backup
                    .adopted_from,
                None
            );
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-1, AC-M6-05-6: interrupted adoption resumes to the same backup `b2` without creating
/// a third ID.
#[test]
fn ac_m6_05_1_interrupted_adoption_resumes_to_the_same_backup() {
    run_isolated_test(
        "ac_m6_05_1_interrupted_adoption_resumes_to_the_same_backup",
        "KESTIC_M6_05_1I_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, foreign_bk, src, _) =
                seed_foreign_backup(root, "M6051IA", &variant.bin, FOREIGN, 3, true);
            let second = repo.backup(&src, "alt", &["kestic:xxxx2222"]);
            let before = meta_ids(&repo);
            let b = rig(root, &variant, "M6051IB");
            let dest = connect(&b, &repo);

            b.wrapper.fail("tag", 1, "Fatal: interrupted");
            let run_id = b
                .daemon
                .client
                .adopt_backups(dest.id.as_str(), &[FOREIGN])
                .expect("AdoptBackups");
            assert_eq!(wait_run(&b.daemon.client, &run_id), RunStatus::Error);
            assert!(configured_from(&b, FOREIGN).is_empty());
            let started: Vec<String> = meta_ids(&repo)
                .into_iter()
                .filter(|id| !before.contains(id))
                .collect();
            assert_eq!(started.len(), 1);
            let b2 = started[0].clone();
            repo.output(&[
                "tag",
                "--remove",
                "kestic:xxxx2222",
                "--add",
                &format!("kestic:{b2}"),
                &second,
            ]);
            let offered = adoptable_ids(&b, &dest);
            assert!(offered.contains(&FOREIGN.to_string()) && !offered.contains(&b2));

            b.wrapper.clear_fail("tag");
            let adopted = adopt(&b, &dest, &[FOREIGN]);
            assert_eq!(
                adopted.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
                vec![b2.as_str()]
            );
            assert!(repo.snapshots("kestic:xxxx2222").is_empty());
            assert_eq!(repo.snapshots(&format!("kestic:{b2}")).len(), 2);
            assert_eq!(meta_ids(&repo).len(), before.len() + 1);
            let _ = foreign_bk;
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-6: a snapshot removed after listing and right before `tag` is skipped cleanly
/// (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_05_6_snapshot_removed_before_tag_is_skipped() {
    run_isolated_test(
        "ac_m6_05_6_snapshot_removed_before_tag_is_skipped",
        "KESTIC_M6_05_6S_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::Tag) {
                let sub = variant.sub("M6056S");
                let (repo, _, src, snap) =
                    seed_foreign_backup(root, &format!("{sub}A"), &variant.bin, FOREIGN, 3, true);
                let second = repo.backup(&src, "alt", &["kestic:xxxx2222"]);
                let b = rig(root, &variant, &format!("{sub}B"));
                let dest = connect(&b, &repo);

                b.wrapper.hold("tag");
                let run_id = b
                    .daemon
                    .client
                    .adopt_backups(dest.id.as_str(), &[FOREIGN])
                    .expect("AdoptBackups");
                b.wrapper.wait_for('S', "tag", 1, TIMEOUT);
                repo.output(&["forget", &second]);
                b.wrapper.release("tag");
                assert_eq!(wait_run(&b.daemon.client, &run_id), RunStatus::Ok);
                let saved = configured_from(&b, FOREIGN);
                assert_eq!(saved.len(), 1);
                let moved = repo.snapshots(&format!("kestic:{}", saved[0].as_str()));
                assert_eq!(
                    moved
                        .iter()
                        .map(|s| s["original"].as_str().unwrap_or_default())
                        .collect::<Vec<_>>(),
                    vec![snap.as_str()]
                );
                b.daemon.stop();
            }
        },
    );
}

/// AC-M6-05-1, AC-M6-05-6: adopting `b1` twice on B and C never touches `b2`'s snapshots.
#[test]
fn ac_m6_05_1_adopting_b1_twice_never_touches_b2() {
    run_isolated_test(
        "ac_m6_05_1_adopting_b1_twice_never_touches_b2",
        "KESTIC_M6_05_1T_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, b1, src, _) =
                seed_foreign_backup(root, "M6051TA", &variant.bin, "aaaa5555", 10, true);
            let b = rig(root, &variant, "M6051TB");
            let dest_b = connect(&b, &repo);
            let b2 = adopt(&b, &dest_b, &[b1.id.as_str()])[0].clone();
            let b2_snapshots = repo.snapshots(&b2.tag());
            let new_b1 = repo.backup(&src, "alt", &[&b1.tag()]);
            b.daemon.stop();

            let c = rig(root, &variant, "M6051TC");
            let dest_c = connect(&c, &repo);
            let mut offered = adoptable_ids(&c, &dest_c);
            offered.sort();
            let mut expected = vec![b1.id.as_str().to_string(), b2.id.as_str().to_string()];
            expected.sort();
            assert_eq!(offered, expected);
            let b3 = adopt(&c, &dest_c, &[b1.id.as_str()])[0].clone();
            assert_ne!(b3.id, b2.id);
            assert_ne!(b3.id, b1.id);
            let moved = repo.snapshots(&b3.tag());
            assert_eq!(
                moved
                    .iter()
                    .map(|s| s["original"].as_str().unwrap_or_default())
                    .collect::<Vec<_>>(),
                vec![new_b1.as_str()]
            );
            assert_eq!(repo.snapshots(&b2.tag()), b2_snapshots);
            c.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (a), (c): `GetRepositorySummary` counts snapshots, hosts, and untagged snapshots;
/// connecting a shared repo sets prune and check to `ManualOnly` across restarts.
#[test]
fn ac_m6_05_7_repository_summary_and_manual_only() {
    run_isolated_test(
        "ac_m6_05_7_repository_summary_and_manual_only",
        "KESTIC_M6_05_7_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let this = current_local_hostname();
            let variant = latest_variant();
            let (repo, _, src, _) =
                seed_foreign_backup(root, "M6057A", &variant.bin, "aaaa6666", 3, true);
            repo.backup(&src, "alt", &["kestic:xxxx3333"]);
            repo.backup(&src, "alt", &["kestic:xxxx3333"]);
            repo.backup(&src, "alt", &["kestic:xxxx4444", "fotos"]);
            repo.backup(&src, "alt", &["script"]);
            repo.backup(&src, &this, &[]);
            let b = rig(root, &variant, "M6057B");
            let dest = connect(&b, &repo);

            let summary = b
                .daemon
                .client
                .get_repository_summary(dest.id.as_str())
                .expect("GetRepositorySummary");
            assert_eq!(summary.error_kind, None);
            let config: serde_json::Value =
                serde_json::from_slice(&repo.output(&["cat", "config", "--no-lock"]))
                    .expect("config json");
            assert_eq!(summary.repository_id.as_deref(), config["id"].as_str());
            assert_eq!(summary.snapshot_count, 6);
            let mut hosts: Vec<(String, u64, bool)> = summary
                .hosts
                .iter()
                .map(|h| (h.hostname.clone(), h.backup_count, h.this_computer))
                .collect();
            hosts.sort();
            let mut expected = vec![("alt".to_string(), 3, false)];
            expected.sort();
            assert_eq!(hosts, expected);
            assert_eq!(summary.untagged_count, 2);

            let manual = MaintenanceSchedule {
                prune: MaintenanceEntrySchedule::ManualOnly,
                check: MaintenanceEntrySchedule::ManualOnly,
            };
            assert_eq!(maintenance(&b.daemon.client, &dest), manual);
            b.daemon.stop();
            let b = rig(root, &variant, "M6057B");
            assert_eq!(maintenance(&b.daemon.client, &dest), manual);
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (c): own snapshots, empty repo, or new repo keep default maintenance.
#[test]
fn ac_m6_05_7_connect_own_snapshots_keeps_default() {
    run_isolated_test(
        "ac_m6_05_7_connect_own_snapshots_keeps_default",
        "KESTIC_M6_05_7_OWN_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let repo = Repo::seed(root, "M6057C", &variant.bin);
            let src = root.join("M6057C-src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("a.txt"), b"a").expect("write");
            repo.backup(&src, &current_local_hostname(), &["script"]);
            let b = rig(root, &variant, "M6057D");
            let dest = connect(&b, &repo);
            assert_eq!(
                maintenance(&b.daemon.client, &dest),
                MaintenanceSchedule::default()
            );
            let empty = b.add_destination("Leer", |_| {});
            assert_eq!(
                maintenance(&b.daemon.client, &empty),
                MaintenanceSchedule::default()
            );
            let new_repo_dir = root.join("M6057D-new-repo");
            fs::create_dir_all(&new_repo_dir).expect("folder");
            let new_repo = Destination::new("Neu", DestinationKind::Local { path: new_repo_dir })
                .expect("dest");
            b.daemon
                .client
                .add_destination(
                    &new_repo,
                    "init",
                    &strong_password(),
                    &BackendSecrets::default(),
                )
                .expect("init");
            assert_eq!(
                maintenance(&b.daemon.client, &new_repo),
                MaintenanceSchedule::default()
            );
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (c): a password that is also a word of restic's snapshot JSON keeps default
/// maintenance when only own snapshots exist.
#[test]
fn ac_m6_05_7_connect_short_password_keeps_default() {
    run_isolated_test(
        "ac_m6_05_7_connect_short_password_keeps_default",
        "KESTIC_M6_05_7_SHORT_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let b = rig(root, &variant, "M6057G");
            let mut repo = Repo::seed(root, "M6057G", &variant.bin);
            let src = root.join("M6057G-src");
            fs::create_dir_all(&src).expect("source folder");
            fs::write(src.join("a.txt"), b"a").expect("source file");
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
            fs::write(&new_password_file, &word).expect("new password file");
            repo.output(&[
                "key",
                "passwd",
                "--new-password-file",
                &new_password_file.to_string_lossy(),
            ]);
            repo.password = word;

            let dest =
                Destination::new("Kurz", DestinationKind::Local { path: repo.dir }).expect("dest");
            b.daemon
                .client
                .add_destination(&dest, "connect", &repo.password, &BackendSecrets::default())
                .expect("connect");
            assert_eq!(
                maintenance(&b.daemon.client, &dest),
                MaintenanceSchedule::default()
            );
            b.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (c): failing or hanging snapshot listing defaults to `ManualOnly` within timeout.
#[test]
fn ac_m6_05_7_connect_listing_fails_is_manual_only() {
    run_isolated_test(
        "ac_m6_05_7_connect_listing_fails_is_manual_only",
        "KESTIC_M6_05_7_FAIL_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, _, _, _) =
                seed_foreign_backup(root, "M6057E", &variant.bin, "aaaa7777", 3, true);
            let b = rig(root, &variant, "M6057F");
            let manual = MaintenanceSchedule {
                prune: MaintenanceEntrySchedule::ManualOnly,
                check: MaintenanceEntrySchedule::ManualOnly,
            };

            b.wrapper
                .fail("snapshots", 1, "Fatal: unable to list snapshots");
            let failed = connect(&b, &repo);
            assert_eq!(maintenance(&b.daemon.client, &failed), manual);
            b.wrapper.clear_fail("snapshots");
            b.daemon
                .client
                .remove_destination(failed.id.as_str())
                .expect("RemoveDestination");

            b.wrapper.hold("snapshots");
            let started = std::time::Instant::now();
            let hung = connect(&b, &repo);
            assert!(started.elapsed() < Duration::from_secs(40));
            assert_eq!(maintenance(&b.daemon.client, &hung), manual);
            b.daemon.stop();
        },
    );
}

/// Regression: `RemoveDestination` refuses with `AlreadyRunning` while `AdoptBackups` is active.
#[test]
fn remove_destination_refused_while_adopt_backups_active() {
    run_isolated_test(
        "remove_destination_refused_while_adopt_backups_active",
        "KESTIC_M6_05_REMOVE_WHILE_ADOPT_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, _, _, _) =
                seed_foreign_backup(root, "M605RMA", &variant.bin, FOREIGN, 3, true);
            let b = rig(root, &variant, "M605RMB");
            let dest = connect(&b, &repo);

            b.wrapper.hold("tag");
            let run_id = b
                .daemon
                .client
                .adopt_backups(dest.id.as_str(), &[FOREIGN])
                .expect("AdoptBackups");
            b.wrapper.wait_for('S', "tag", 1, TIMEOUT);

            let refused = b
                .daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect_err("RemoveDestination must be refused while AdoptBackups runs");
            assert_dbus_error_name(&refused, "net.daester.Kestic.Error.AlreadyRunning");

            b.wrapper.release("tag");
            assert_eq!(wait_run(&b.daemon.client, &run_id), RunStatus::Ok);
            b.daemon.stop();
        },
    );
}

/// #485-2: stale lock during `AdoptBackups` sets `has_stale_lock = true`; `UnlockDestination`
/// and succeeding adoption clear it.
#[test]
fn adopt_locked_by_stale_lock_sets_has_stale_lock_and_ok_clears_it() {
    run_isolated_test(
        "adopt_locked_by_stale_lock_sets_has_stale_lock_and_ok_clears_it",
        "KESTIC_M6_485_ADOPT_STALE_LOCK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let (repo, _, _, _) =
                seed_foreign_backup(root, "M6485LKA", &variant.bin, FOREIGN, 3, true);
            let b = rig(root, &variant, "M6485LKB");
            let dest = connect(&b, &repo);

            let lock_src = root.join("M6485LK_lock_src");
            write_incompressible_dataset(&lock_src, 16, 1024 * 1024);
            let leave_stale_non_exclusive_lock = || {
                let mut cmd = repo.cmd();
                cmd.args(["backup", "--tag", "kestic:tmp99999"]);
                cmd.arg(&lock_src);
                let mut child = hold_repo_lock(cmd, &repo.dir);
                child.kill().expect("SIGKILL");
                child.wait().expect("reap");
                assert!(find_lock_file(&repo.dir.join("locks")).is_some());
            };

            let client = &b.daemon.client;
            leave_stale_non_exclusive_lock();

            let locked_run_id = client
                .adopt_backups(dest.id.as_str(), &[FOREIGN])
                .expect("AdoptBackups with stale lock");
            assert_eq!(wait_run(client, &locked_run_id), RunStatus::Error);
            let locked_state = state(client);
            let locked_run = locked_state
                .recent_runs
                .iter()
                .find(|r| r.id().as_str() == locked_run_id)
                .expect("failed adopt run");
            assert_eq!(locked_run.error_kind(), Some(ErrorKind::Locked));
            let dest_after_locked = dest_summary(&locked_state, &dest.id);
            assert!(dest_after_locked.has_stale_lock && dest_after_locked.stale_lock_count >= 1);

            let removed = client.unlock_destination(dest.id.as_str()).expect("Unlock");
            assert!(removed >= 1);
            let after_unlock_st = state(client);
            let after_unlock = dest_summary(&after_unlock_st, &dest.id);
            assert!(!after_unlock.has_stale_lock && after_unlock.stale_lock_count == 0);

            leave_stale_non_exclusive_lock();
            let locked_again = client
                .adopt_backups(dest.id.as_str(), &[FOREIGN])
                .expect("second AdoptBackups");
            assert_eq!(wait_run(client, &locked_again), RunStatus::Error);
            assert!(dest_summary(&state(client), &dest.id).has_stale_lock);
            for entry in fs::read_dir(repo.dir.join("locks"))
                .expect("read locks")
                .map_while(Result::ok)
            {
                fs::remove_file(entry.path()).expect("remove lock externally");
            }
            let ok_run_id = client
                .adopt_backups(dest.id.as_str(), &[FOREIGN])
                .expect("AdoptBackups after external lock removal");
            assert_eq!(wait_run(client, &ok_run_id), RunStatus::Ok);
            let after_ok_st = state(client);
            let after_ok = dest_summary(&after_ok_st, &dest.id);
            assert!(!after_ok.has_stale_lock && after_ok.stale_lock_count == 0);
            b.daemon.stop();
        },
    );
}

/// AC-M9-706-2: adopting a backup with `Schedule::OnConnect` onto a non-removable destination
/// downgrades its schedule to `Schedule::ManualOnly`.
#[test]
fn ac_m9_706_2_adopt_on_connect_onto_non_removable_succeeds_without_orphans() {
    run_isolated_test(
        "ac_m9_706_2_adopt_on_connect_onto_non_removable_succeeds_without_orphans",
        "KESTIC_M9_706_2_ADOPT_INNER",
        |root| {
            let variant = latest_variant();
            let _fakes = StdFakes::start();
            let repo = Repo::seed(root, "M97062A", &variant.bin);
            let src = root.join("M97062A").join("foreign-src");
            fs::create_dir_all(&src).expect("mkdir src");
            fs::write(src.join("file.txt"), b"adopt-on-connect").expect("write file");

            let old_id = BackupId::parse(FOREIGN).expect("foreign id");
            let mut foreign_backup = Backup::with_id(
                old_id.clone(),
                "PlugBackup",
                Source::folder(&src),
                DestinationId::generate().expect("dest id"),
            )
            .expect("foreign backup");
            foreign_backup.schedule = Schedule::OnConnect {
                min_interval_hours: 12,
            };
            repo.backup(&src, "alt", &[&foreign_backup.tag()]);
            repo.write_meta(&foreign_backup);

            let b = rig(root, &variant, "M97062B");
            let non_rem_dest = Destination::new(
                "LocalFixed",
                DestinationKind::Local {
                    path: repo.dir.clone(),
                },
            )
            .expect("non-removable dest");
            assert!(!non_rem_dest.is_removable_or_legacy_media());
            b.daemon
                .client
                .add_destination(
                    &non_rem_dest,
                    "connect",
                    &repo.password,
                    &BackendSecrets::default(),
                )
                .expect("connect non-removable dest");

            let run_id = b
                .daemon
                .client
                .adopt_backups(non_rem_dest.id.as_str(), &[FOREIGN])
                .expect("AdoptBackups");
            assert_eq!(wait_run(&b.daemon.client, &run_id), RunStatus::Ok);

            let st = state(&b.daemon.client);
            let adopted = st
                .backups
                .iter()
                .find(|s| s.backup.adopted_from.as_ref() == Some(&old_id))
                .expect("adopted backup");
            assert_eq!(adopted.backup.schedule, Schedule::ManualOnly);

            let cfg_text = fs::read_to_string(daemon_paths(root, &b.sub).0).expect("read config");
            let cfg = kestic_core::config::parse_config_str(&cfg_text).expect("parse config");
            assert_eq!(
                cfg.backups
                    .iter()
                    .find(|bk| bk.id == adopted.backup.id)
                    .expect("cfg backup")
                    .schedule,
                Schedule::ManualOnly
            );
            assert_eq!(
                repo.document(&adopted.backup.id).backup.schedule,
                Schedule::ManualOnly
            );

            let old_tag = format!("kestic:{FOREIGN}");
            let new_tag = format!("kestic:{}", adopted.backup.id);
            let all_snaps = repo.all_snapshots();
            assert!(!all_snaps.iter().any(|s| {
                let ts = backup_tags(s);
                ts.len() == 1 && ts[0] == old_tag
            }));
            assert!(all_snaps.iter().any(|s| backup_tags(s).contains(&new_tag)));
            b.daemon.stop();
        },
    );
}
