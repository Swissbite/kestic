// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S04 metadata snapshots written by the daemon's scheduler: the document, no secrets, the
//! flag «Metadaten ausstehend» with an unreachable destination, one series per backup, hidden from
//! the snapshot lists, backups from before the update, the run in the history and the queue,
//! pause, an external `forget`, a changed SFTP host key, a changed destination password, the
//! check after a backup run and a skipped `forget` (`AC-M6-04-1`, `-2`, `-5` to `-8`, `-10` to
//! `-12`).

use crate::common::daemon_rig::DaemonRig;
use crate::common::fakes::StdFakes;
use crate::common::fixtures::{
    LocalBackupFixture, connect_rest_repo, sftp_destination, small_tree, trust_sftp_host_key,
};
use crate::common::isolation::{
    ResticVariant, VersionDependent, restic_variants_all, restic_variants_latest, run_isolated_test,
};
use crate::common::restic_spy::{ResticWrapper, restic_repo_cmd};
use crate::common::restore_fixture::RestoreFixture;
use crate::common::state_wait::{
    assert_dbus_error_name, backup_summary, dest_summary, wait_for_state,
};
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::keys::list::KeyList;
use kestic_core::meta_snapshot::{MetaDocument, parse_meta_document};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, KeepCount, RetentionPolicy, RunKind, RunStatus,
    Schedule, TimeOfDay,
};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::{
    BackendSecrets, DaemonStateDto, KesticClient, KitActivation, RestoreOverwrite, RestoreTarget,
};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::wait_until_within;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// 2026-12-01 10:00 Europe/Zurich: two hours before the daily 12:00 slot of the test backups.
const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

fn meta_rig(root: &Path, variant: &ResticVariant, base: &str) -> DaemonRig {
    DaemonRig::start(root, variant, base, START, |opts| {
        opts.enable_meta_snapshots = true;
    })
}

/// A repository on disk read with its password, outside the daemon.
struct Repo {
    bin: PathBuf,
    dir: PathBuf,
    password: String,
    cache: PathBuf,
}

impl Repo {
    fn new(rig: &DaemonRig, dir: &Path, password: &str) -> Self {
        Self {
            bin: rig.variant.bin.clone(),
            dir: dir.to_path_buf(),
            password: password.to_string(),
            cache: rig.root.join(&rig.sub).join("reader-cache"),
        }
    }

    fn of(rig: &DaemonRig, fx: &LocalBackupFixture) -> Self {
        Self::new(rig, &fx.repo_dir, &fx.password)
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

    /// The snapshots carrying `tag` as JSON objects.
    fn snapshots(&self, tag: &str) -> Vec<serde_json::Value> {
        let out = self.output(&["snapshots", "--json", "--no-lock", "--tag", tag]);
        serde_json::from_slice(&out).expect("snapshots json")
    }

    /// The document of the newest metadata snapshot of `backup`, as stored.
    fn dump(&self, backup: &Backup) -> Vec<u8> {
        self.output(&[
            "dump",
            "--no-lock",
            "--tag",
            &backup.meta_tag(),
            "latest",
            "kestic-meta.json",
        ])
    }

    fn document(&self, backup: &Backup) -> MetaDocument {
        parse_meta_document(&self.dump(backup), &backup.id).expect("metadata document")
    }

    fn keys(&self) -> KeyList {
        let out = self.output(&["key", "list", "--json", "--no-lock"]);
        KeyList::parse(String::from_utf8_lossy(&out).trim()).expect("key list")
    }
}

/// The field names of a JSON object, sorted.
fn object_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("a JSON object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

fn state(client: &KesticClient) -> DaemonStateDto {
    client.get_state().expect("GetState")
}

fn meta_pending(client: &KesticClient, id: &BackupId) -> bool {
    backup_summary(&state(client), id).meta_pending
}

/// Waits until the destination of backup `id` holds its current document.
fn wait_meta_written(client: &KesticClient, id: &BackupId) {
    wait_for_state(client, WRITE_TIMEOUT, "metadata snapshot written", |s| {
        !backup_summary(s, id).meta_pending
    });
}

/// Metadata runs of backup `id` in the history.
fn meta_runs(client: &KesticClient, id: &BackupId) -> Vec<kestic_core::model::Run> {
    state(client)
        .recent_runs
        .into_iter()
        .filter(|r| matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if &b == id))
        .collect()
}

/// Saves `backup` changed by `change` through `UpdateBackup` and returns the saved version.
fn change_backup(
    client: &KesticClient,
    backup: &Backup,
    change: impl FnOnce(&mut Backup),
) -> Backup {
    let current = state(client);
    let summary = backup_summary(&current, &backup.id);
    let mut changed = summary.backup.clone();
    change(&mut changed);
    client
        .update_backup(&changed, &summary.revision)
        .expect("UpdateBackup");
    changed
}

/// Wrapper calls of `restic backup --stdin`, the metadata writes.
fn meta_backup_starts(wrapper: &ResticWrapper) -> Vec<u128> {
    wrapper
        .of('S', "backup")
        .into_iter()
        .filter(|e| e.detail.split_whitespace().any(|a| a == "--stdin"))
        .map(|e| e.at_ms)
        .collect()
}

/// Starts backup `id` and waits until its run ended well.
fn run_backup(client: &KesticClient, id: &BackupId) {
    let before = backup_summary(&state(client), id)
        .last_run
        .as_ref()
        .map(|r| r.id().clone());
    client.start_backup(id.as_str()).expect("StartBackup");
    wait_for_state(client, WRITE_TIMEOUT, "backup run ended", |s| {
        backup_summary(s, id)
            .last_run
            .as_ref()
            .is_some_and(|r| Some(r.id()) != before.as_ref() && r.status() != RunStatus::Running)
    });
    let last = backup_summary(&state(client), id).last_run.clone();
    assert_eq!(
        last.map(|r| r.status()),
        Some(RunStatus::Ok),
        "the backup run ended ok"
    );
}

/// AC-M6-04-1 (E10, FR-49): a new backup with a name full of shell characters and Unicode on a
/// reachable destination gets (a) one snapshot tagged exactly `kestic-meta:<id>`, and (b) its
/// document (`dump`) holds name, source, exclude rules, schedule and retention.
#[test]
fn ac_m6_04_1_new_backup_gets_a_metadata_snapshot() {
    run_isolated_test(
        "ac_m6_04_1_new_backup_gets_a_metadata_snapshot",
        "KESTIC_M6_04_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let label = variant.label;
                let rig = meta_rig(root, &variant, "M604A");
                let fx = rig.add_backup("'; touch X; '%s\\n$(id) Ünïcødé 🗂", |b| {
                    b.excludes.lines = vec!["**/*.tmp".to_string(), "/cache".to_string()];
                    b.excludes.exclude_caches = true;
                    b.schedule = Schedule::Daily {
                        time: TimeOfDay::new(21, 30).expect("valid time"),
                    };
                    b.retention = RetentionPolicy {
                        keep_last: Some(KeepCount::Count(4)),
                        ..RetentionPolicy::empty()
                    };
                });
                wait_meta_written(&rig.daemon.client, &fx.backup.id);
                let repo = Repo::of(&rig, &fx);
                let saved = backup_summary(&state(&rig.daemon.client), &fx.backup.id)
                    .backup
                    .clone();

                let snaps = repo.snapshots(&saved.meta_tag());
                assert_eq!(snaps.len(), 1, "{label}: (a) one metadata snapshot");
                assert_eq!(
                    snaps[0]["tags"],
                    serde_json::json!([saved.meta_tag()]),
                    "{label}: (a) tagged exactly kestic-meta:<id>"
                );

                let doc = repo.document(&saved);
                assert_eq!(doc.backup.name, saved.name, "{label}: (b) name");
                assert_eq!(doc.backup.source, saved.source, "{label}: (b) source");
                assert_eq!(
                    doc.backup.excludes, saved.excludes,
                    "{label}: (b) exclude rules"
                );
                assert_eq!(doc.backup.schedule, saved.schedule, "{label}: (b) schedule");
                assert_eq!(
                    doc.backup.retention, saved.retention,
                    "{label}: (b) retention"
                );
                assert_eq!(
                    repo.dump(&saved),
                    MetaDocument::new(&saved, doc.keys).to_bytes(),
                    "{label}: (b) the stored document is the serialised one, byte for byte"
                );
                assert!(
                    !rig.root.join(&rig.sub).join("X").exists(),
                    "{label}: the name ran nowhere as a command"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-2 (E10): on a `rest-server` with a login and a recovery kit, the metadata snapshot
/// holds (a) neither the repository password, the recovery passphrase nor the server password,
/// and names exactly the daily and the recovery key.
#[test]
fn ac_m6_04_2_metadata_snapshot_holds_no_secrets() {
    run_isolated_test(
        "ac_m6_04_2_metadata_snapshot_holds_no_secrets",
        "KESTIC_M6_04_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let rig = meta_rig(root, &variant, "M604B");
                let rest = RestServerGuard::start_with_auth(&rig.root.join(&rig.sub).join("rest"));
                let (user, _) = rest.auth().expect("server login");
                let dest = Destination::new(
                    "Rest",
                    DestinationKind::Rest {
                        url: rest.url.clone(),
                        username: Some(user.to_string()),
                    },
                )
                .expect("rest destination");
                let password = connect_rest_repo(&rig.daemon.client, &variant.bin, &rest, &dest);
                let passphrase = strong_password();
                let outcome = rig
                    .daemon
                    .client
                    .activate_kit(dest.id.as_str(), &passphrase, "");
                assert!(
                    matches!(outcome, KitActivation::Active),
                    "{label}: kit active: {outcome:?}"
                );
                let backup = rig.add_backup_to(&dest, "Docs", |_| {});
                wait_meta_written(&rig.daemon.client, &backup.id);

                let repo = Repo::new(&rig, &rest.repo_dir(), &password);
                let bytes = repo.dump(&backup);
                let text = String::from_utf8_lossy(&bytes);
                assert_no_secret(
                    &text,
                    &password,
                    &format!("{label}: (a) the repository password"),
                );
                assert_no_secret(
                    &text,
                    &passphrase,
                    &format!("{label}: (a) the recovery passphrase"),
                );
                assert_no_secret(
                    &text,
                    rest.password(),
                    &format!("{label}: (a) the server password"),
                );

                let json: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
                assert_eq!(
                    object_keys(&json),
                    ["backup", "format", "keys"],
                    "{label}: (a) only the documented fields"
                );
                assert_eq!(
                    object_keys(&json["backup"]),
                    ["excludes", "id", "name", "retention", "schedule", "source"],
                    "{label}: (a) only the documented backup fields"
                );
                assert_eq!(
                    object_keys(&json["keys"]),
                    ["daily_key_id", "recovery_key_id"],
                    "{label}: (a) only key IDs"
                );
                let keys = repo.keys();
                let kit_id = state(&rig.daemon.client)
                    .config
                    .destination(&dest.id)
                    .and_then(|d| d.recovery_kit_key().map(str::to_owned));
                let doc = repo.document(&backup);
                assert_eq!(
                    doc.keys
                        .daily_key_id
                        .as_ref()
                        .map(kestic_core::model::KeyId::as_str),
                    Some(keys.current().id.as_str()),
                    "{label}: the daily key"
                );
                assert_eq!(
                    doc.keys
                        .recovery_key_id
                        .as_ref()
                        .map(kestic_core::model::KeyId::as_str),
                    kit_id.as_deref(),
                    "{label}: the recovery key"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-5 (E10, FR-49): with the `rest-server` stopped, a change of `b1` (a) sets «Metadaten
/// ausstehend»; (b) after the next successful contact the metadata snapshot is written and the
/// flag cleared.
#[test]
fn ac_m6_04_5_unreachable_destination_keeps_the_flag_until_contact() {
    run_isolated_test(
        "ac_m6_04_5_unreachable_destination_keeps_the_flag_until_contact",
        "KESTIC_M6_04_5_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604E");
                let mut rest =
                    RestServerGuard::start_no_auth(&rig.root.join(&rig.sub).join("rest"));
                let dest = Destination::new(
                    "Rest",
                    DestinationKind::Rest {
                        url: rest.url.clone(),
                        username: None,
                    },
                )
                .expect("rest destination");
                let password = connect_rest_repo(&rig.daemon.client, &variant.bin, &rest, &dest);
                let backup = rig.add_backup_to(&dest, "b1", |_| {});
                let client = &rig.daemon.client;
                wait_meta_written(client, &backup.id);

                rest.stop();
                let changed = change_backup(client, &backup, |b| b.name = "b1 renamed".to_string());
                assert!(
                    meta_pending(client, &backup.id),
                    "(a) flag set after the change"
                );
                wait_until_within(WRITE_TIMEOUT, "the failed metadata run", || {
                    meta_runs(client, &backup.id)
                        .iter()
                        .any(|r| r.status() == RunStatus::Error)
                });
                rig.clock.wait_ticks(3);
                assert!(
                    meta_pending(client, &backup.id),
                    "(a) the flag stays while the destination is unreachable"
                );

                rest = rest.restart();
                client.check_availability(true).expect("CheckAvailability");
                wait_meta_written(client, &backup.id);
                let repo = Repo::new(&rig, &rest.repo_dir(), &password);
                assert_eq!(
                    repo.document(&backup).backup.name,
                    changed.name,
                    "(b) the changed document is written"
                );
                assert!(!meta_pending(client, &backup.id), "(b) the flag is cleared");
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-6 (E10): `b1` and `b2` on the same destination, both changed, (a) form the separate
/// series `kestic-meta:b1` and `kestic-meta:b2`.
#[test]
fn ac_m6_04_6_each_backup_has_its_own_series() {
    run_isolated_test(
        "ac_m6_04_6_each_backup_has_its_own_series",
        "KESTIC_M6_04_6_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604F");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |_| {});
                let b2 = rig.add_backup_to(&fx.dest, "b2", |_| {});
                wait_meta_written(client, &fx.backup.id);
                wait_meta_written(client, &b2.id);
                let b1_new = change_backup(client, &fx.backup, |b| b.name = "b1 new".to_string());
                let b2_new = change_backup(client, &b2, |b| b.name = "b2 new".to_string());
                wait_meta_written(client, &fx.backup.id);
                wait_meta_written(client, &b2.id);

                let repo = Repo::of(&rig, &fx);
                let series_b1 = repo.snapshots(&fx.backup.meta_tag());
                let series_b2 = repo.snapshots(&b2.meta_tag());
                assert_eq!(series_b1.len(), 2, "(a) two snapshots in series b1");
                assert_eq!(series_b2.len(), 2, "(a) two snapshots in series b2");
                assert_eq!(
                    repo.document(&fx.backup).backup.name,
                    b1_new.name,
                    "(a) series b1 holds b1"
                );
                assert_eq!(
                    repo.document(&b2).backup.name,
                    b2_new.name,
                    "(a) series b2 holds b2"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-7 (E10): metadata snapshots (a) appear neither in the snapshot list of the backup
/// (FR-06) nor among the unassigned snapshots of the destination (FR-36).
#[test]
fn ac_m6_04_7_metadata_snapshots_stay_out_of_the_lists() {
    run_isolated_test(
        "ac_m6_04_7_metadata_snapshots_stay_out_of_the_lists",
        "KESTIC_M6_04_7_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604G");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |_| {});
                wait_meta_written(client, &fx.backup.id);
                run_backup(client, &fx.backup.id);
                let meta_tag = fx.backup.meta_tag();
                assert_eq!(
                    Repo::of(&rig, &fx).snapshots(&meta_tag).len(),
                    1,
                    "the destination holds the metadata snapshot"
                );

                let listed = client
                    .list_backup_snapshots(fx.backup.id.as_str())
                    .expect("ListBackupSnapshots");
                assert_eq!(
                    listed.current_snapshots.len(),
                    1,
                    "the backup snapshot is listed"
                );
                assert!(
                    listed
                        .current_snapshots
                        .iter()
                        .all(|s| !s.tags.contains(&meta_tag)),
                    "(a) not in the snapshot list of the backup"
                );
                let dest = client
                    .list_destination_snapshots(fx.dest.id.as_str())
                    .expect("ListDestinationSnapshots");
                assert!(
                    dest.unassigned.iter().all(|s| !s.tags.contains(&meta_tag)),
                    "(a) not among the unassigned snapshots"
                );
                assert!(dest.orphaned.is_empty(), "(a) no orphaned backup");
                assert!(
                    dest.described.is_empty(),
                    "(a) no backup described elsewhere"
                );
                assert_eq!(
                    dest.backups.iter().map(|b| b.count).sum::<u64>(),
                    1,
                    "(a) the destination counts the backup snapshot only"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-8 (E10): two backups saved by a daemon without metadata snapshots; at the first
/// start with them the daemon (a) flags both, (b) writes both at the next contact, and (c)
/// neither counts as orphaned afterwards.
#[test]
fn ac_m6_04_8_backups_from_before_the_update_get_their_snapshots() {
    run_isolated_test(
        "ac_m6_04_8_backups_from_before_the_update_get_their_snapshots",
        "KESTIC_M6_04_8_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let old = DaemonRig::start(root, &variant, "M604H", START, |_| {});
                let fx = old.add_backup("b1", |_| {});
                let b2 = old.add_backup_to(&fx.dest, "b2", |_| {});
                run_backup(&old.daemon.client, &fx.backup.id);
                run_backup(&old.daemon.client, &b2.id);
                let (sub, bus) = (old.sub.clone(), variant.bus_name("M604H"));
                old.daemon.stop();

                let wrapper = ResticWrapper::create(&root.join(&sub).join("wrapper"), &variant.bin);
                wrapper.hold("backup");
                let rig = DaemonRig::start_on(root, &variant, &sub, &bus, START, |opts| {
                    opts.enable_meta_snapshots = true;
                });
                let client = &rig.daemon.client;
                assert!(meta_pending(client, &fx.backup.id), "(a) b1 flagged");
                assert!(meta_pending(client, &b2.id), "(a) b2 flagged");

                wrapper.release("backup");
                wait_meta_written(client, &fx.backup.id);
                wait_meta_written(client, &b2.id);
                let repo = Repo::of(&rig, &fx);
                assert_eq!(
                    repo.snapshots(&fx.backup.meta_tag()).len(),
                    1,
                    "(b) b1 written"
                );
                assert_eq!(repo.snapshots(&b2.meta_tag()).len(), 1, "(b) b2 written");

                let listed = client
                    .list_destination_snapshots(fx.dest.id.as_str())
                    .expect("ListDestinationSnapshots");
                assert!(
                    listed.orphaned.is_empty(),
                    "(c) nothing orphaned: {listed:?}"
                );
                assert!(
                    listed.unassigned.is_empty(),
                    "(c) no snapshot without its backup: {listed:?}"
                );
                assert_eq!(
                    listed.backups.iter().map(|b| b.count).sum::<u64>(),
                    2,
                    "(c) both backup snapshots count with their backups"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-10 (E10, P38): a written metadata snapshot (a) is a run of kind `Meta` of the
/// destination in the history, and (b) waits in the destination's queue: it does not start while
/// a maintenance run runs.
#[test]
fn ac_m6_04_10_metadata_run_in_history_and_queue() {
    run_isolated_test(
        "ac_m6_04_10_metadata_run_in_history_and_queue",
        "KESTIC_M6_04_10_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604J");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |b| {
                    b.retention = RetentionPolicy {
                        keep_last: Some(KeepCount::Count(3)),
                        ..RetentionPolicy::empty()
                    };
                });
                wait_meta_written(client, &fx.backup.id);
                let runs = meta_runs(client, &fx.backup.id);
                assert_eq!(runs.len(), 1, "(a) one metadata run in the history");
                assert_eq!(
                    runs[0].destination_id(),
                    &fx.dest.id,
                    "(a) run of the destination"
                );
                assert_eq!(runs[0].status(), RunStatus::Ok, "(a) the run ended ok");

                // A manual maintenance run catches up the retention a backup run could not apply;
                // its `forget` is held here.
                rig.wrapper.fail("forget", 1, "forget fails");
                client
                    .start_backup(fx.backup.id.as_str())
                    .expect("StartBackup");
                wait_for_state(client, WRITE_TIMEOUT, "forget left pending", |s| {
                    let b = backup_summary(s, &fx.backup.id);
                    b.pending_forget && b.active_run.is_none()
                });
                rig.wrapper.clear_fail("forget");
                rig.wrapper.hold("forget");
                let forgets = rig.wrapper.of('S', "forget").len();
                // The check of the metadata snapshots after the backup run holds the destination
                // for a moment; maintenance starts once it is free.
                wait_until_within(WRITE_TIMEOUT, "maintenance accepted", || {
                    client
                        .run_destination_maintenance(fx.dest.id.as_str())
                        .is_ok()
                });
                rig.wrapper
                    .wait_for('S', "forget", forgets + 1, WRITE_TIMEOUT);
                let writes_before = meta_backup_starts(&rig.wrapper).len();
                change_backup(client, &fx.backup, |b| {
                    b.name = "b1 during maintenance".to_string();
                });
                rig.clock.wait_ticks(3);
                assert_eq!(
                    meta_backup_starts(&rig.wrapper).len(),
                    writes_before,
                    "(b) no metadata write during the maintenance run"
                );
                assert!(
                    meta_pending(client, &fx.backup.id),
                    "(b) the document waits"
                );

                let held_at = rig.wrapper.entries().len();
                rig.wrapper.release("forget");
                wait_meta_written(client, &fx.backup.id);
                // Ordered by log position: the wrapper's clock readings may step.
                let after = &rig.wrapper.entries()[held_at..];
                let maintenance_end = after
                    .iter()
                    .position(|e| e.kind == 'E' && e.sub == "forget")
                    .expect("the maintenance forget ended");
                let write_start = after
                    .iter()
                    .position(|e| {
                        e.kind == 'S'
                            && e.sub == "backup"
                            && e.detail.split_whitespace().any(|a| a == "--stdin")
                    })
                    .expect("the metadata write started");
                assert!(
                    write_start > maintenance_end,
                    "(b) the metadata write started after the maintenance run"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-11 (E10): while kestic is paused, a change of `b1` (a) writes no metadata snapshot
/// and keeps the flag; (b) after the pause ends, the document is written exactly once.
#[test]
fn ac_m6_04_11_pause_holds_the_metadata_snapshot_back() {
    run_isolated_test(
        "ac_m6_04_11_pause_holds_the_metadata_snapshot_back",
        "KESTIC_M6_04_11_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604K");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |_| {});
                wait_meta_written(client, &fx.backup.id);
                let repo = Repo::of(&rig, &fx);
                let writes_before = meta_backup_starts(&rig.wrapper).len();

                client
                    .pause_global(&PauseDuration::Indefinite)
                    .expect("PauseGlobal");
                change_backup(client, &fx.backup, |b| b.name = "b1 paused".to_string());
                rig.clock.wait_ticks(10);
                assert_eq!(
                    meta_backup_starts(&rig.wrapper).len(),
                    writes_before,
                    "(a) no metadata write while paused"
                );
                assert!(meta_pending(client, &fx.backup.id), "(a) the flag stays");

                client.resume_global().expect("ResumeGlobal");
                wait_meta_written(client, &fx.backup.id);
                rig.clock.wait_ticks(10);
                assert_eq!(
                    meta_backup_starts(&rig.wrapper).len(),
                    writes_before + 1,
                    "(b) written exactly once after the pause"
                );
                assert_eq!(
                    repo.snapshots(&fx.backup.meta_tag()).len(),
                    2,
                    "(b) one more metadata snapshot"
                );

                let writes_before = meta_backup_starts(&rig.wrapper).len();
                client
                    .pause_backup(fx.backup.id.as_str(), &PauseDuration::Indefinite)
                    .expect("PauseBackup");
                change_backup(client, &fx.backup, |b| {
                    b.name = "b1 paused alone".to_string();
                });
                rig.clock.wait_ticks(10);
                assert_eq!(
                    meta_backup_starts(&rig.wrapper).len(),
                    writes_before,
                    "(a) no metadata write while the backup is paused"
                );
                assert!(meta_pending(client, &fx.backup.id), "(a) the flag stays");
                client
                    .resume_backup(fx.backup.id.as_str())
                    .expect("ResumeBackup");
                wait_meta_written(client, &fx.backup.id);
                rig.clock.wait_ticks(10);
                assert_eq!(
                    meta_backup_starts(&rig.wrapper).len(),
                    writes_before + 1,
                    "(b) written exactly once after the pause of the backup"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-12 (E10): after the metadata snapshots of `b1` were removed outside kestic, (a) the
/// next successful backup run of `b1` brings the document back.
#[test]
fn ac_m6_04_12_external_forget_is_repaired_after_the_next_backup() {
    run_isolated_test(
        "ac_m6_04_12_external_forget_is_repaired_after_the_next_backup",
        "KESTIC_M6_04_12_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604L");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |_| {});
                wait_meta_written(client, &fx.backup.id);
                let repo = Repo::of(&rig, &fx);
                let meta_tag = fx.backup.meta_tag();
                let ids: Vec<String> = repo
                    .snapshots(&meta_tag)
                    .iter()
                    .filter_map(|s| s["id"].as_str().map(str::to_string))
                    .collect();
                let mut forget = vec!["forget"];
                forget.extend(ids.iter().map(String::as_str));
                repo.output(&forget);
                assert!(
                    repo.snapshots(&meta_tag).is_empty(),
                    "removed outside kestic"
                );

                run_backup(client, &fx.backup.id);
                wait_until_within(WRITE_TIMEOUT, "the second metadata run", || {
                    meta_runs(client, &fx.backup.id).len() >= 2
                });
                wait_meta_written(client, &fx.backup.id);
                assert_eq!(
                    repo.snapshots(&meta_tag).len(),
                    1,
                    "(a) the metadata snapshot is back"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-04-5: like a backup run, the metadata write to an SFTP destination whose server shows a
/// changed host key stops at the key check: the run ends with «host key changed», restic is not
/// started, and the flag stays.
#[test]
fn m6_04_changed_host_key_stops_the_metadata_write_before_restic() {
    run_isolated_test(
        "m6_04_changed_host_key_stops_the_metadata_write_before_restic",
        "KESTIC_M6_04_HOSTKEY_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let dir = root.join(variant.sub("M604M"));
                let server = SftpServerGuard::start(&dir.join("sshd"));
                let rig = DaemonRig::start(root, &variant, "M604M", START, |opts| {
                    opts.enable_meta_snapshots = true;
                    opts.ssh_config = Some(server.ssh_config.clone());
                });
                let client = &rig.daemon.client;
                let dest = sftp_destination("NAS", &server, &dir.join("repo"));
                trust_sftp_host_key(client, &dest, "init");
                client
                    .add_destination(
                        &dest,
                        "init",
                        &strong_password(),
                        &BackendSecrets::default(),
                    )
                    .expect("AddDestination");

                let paths = KnownHostsPaths::from_env().expect("known_hosts paths of the test");
                std::fs::write(&paths.kestic, format!("{}\n", server.other_key_line()))
                    .expect("write the other key");
                let restic_before = rig.wrapper.started_repo_count();
                let backup = rig.add_backup_to(&dest, "Docs", |_| {});
                wait_until_within(WRITE_TIMEOUT, "the failed metadata run", || {
                    meta_runs(client, &backup.id)
                        .iter()
                        .any(|r| r.status() == RunStatus::Error)
                });

                let run = meta_runs(client, &backup.id)
                    .into_iter()
                    .find(|r| r.status() == RunStatus::Error)
                    .expect("the failed metadata run");
                let detail = client
                    .get_run_detail(run.id().as_str())
                    .expect("GetRunDetail");
                assert_eq!(
                    detail.error_kind,
                    Some(ErrorKind::HostKeyChanged),
                    "{}: the run stops at the key: {:?}",
                    variant.label,
                    detail.error_raw_detail
                );
                assert_eq!(
                    rig.wrapper.started_repo_count(),
                    restic_before,
                    "{}: restic started: {:?}",
                    variant.label,
                    rig.wrapper.entries()
                );
                assert!(
                    meta_pending(client, &backup.id),
                    "{}: the flag stays",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// Switching the stored password of the destination to another key replaces the daily key, so the
/// metadata snapshot is written again and (a) its document names the new daily key.
#[test]
fn m6_04_password_change_rewrites_the_document_with_the_new_daily_key() {
    run_isolated_test(
        "m6_04_password_change_rewrites_the_document_with_the_new_daily_key",
        "KESTIC_M6_04_PW_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let rig = meta_rig(root, &variant, "M604P");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |_| {});
                wait_meta_written(client, &fx.backup.id);
                let repo = Repo::of(&rig, &fx);
                let old_key = repo.keys().current().id.clone();

                let second = strong_password();
                let file = root.join(&rig.sub).join("second-password");
                std::fs::write(&file, &second).expect("write password file");
                let mut add = repo.cmd();
                add.args(["key", "add", "--new-password-file"]).arg(&file);
                let added = add.output().expect("restic key add");
                assert!(added.status.success(), "restic key add failed");
                std::fs::remove_file(&file).expect("remove password file");

                client
                    .update_destination_password(fx.dest.id.as_str(), &second)
                    .expect("UpdateDestinationPassword");
                wait_until_within(WRITE_TIMEOUT, "the second metadata run", || {
                    meta_runs(client, &fx.backup.id).len() >= 2
                });
                wait_meta_written(client, &fx.backup.id);
                let new_key = Repo::new(&rig, &fx.repo_dir, &second)
                    .keys()
                    .current()
                    .id
                    .clone();
                assert_ne!(new_key, old_key, "the second password opens another key");
                assert_eq!(
                    repo.document(&fx.backup).keys.daily_key_id,
                    Some(new_key),
                    "(a) the document names the new daily key"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// The check after a backup run that the metadata snapshots of the backup are still there
/// (a) holds the destination, so maintenance is refused while it lists, and (b) waits while the
/// destination is held: for a backup whose run ended meanwhile it runs later and writes the
/// metadata snapshot removed outside Kestic again.
#[test]
fn m6_04_check_after_a_backup_holds_the_destination() {
    run_isolated_test(
        "m6_04_check_after_a_backup_holds_the_destination",
        "KESTIC_M6_04_CHECK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let rig = meta_rig(root, &variant, "M604C");
                let client = &rig.daemon.client;
                let fx = rig.add_backup("b1", |_| {});
                let b2 = rig.add_backup_to(&fx.dest, "b2", |_| {});
                wait_meta_written(client, &fx.backup.id);
                wait_meta_written(client, &b2.id);
                let repo = Repo::of(&rig, &fx);
                let b1_tag = fx.backup.meta_tag();
                let ids: Vec<String> = repo
                    .snapshots(&b1_tag)
                    .iter()
                    .filter_map(|s| s["id"].as_str().map(str::to_string))
                    .collect();
                let mut forget = vec!["forget"];
                forget.extend(ids.iter().map(String::as_str));
                repo.output(&forget);

                let listings_of = |tag: &str| {
                    rig.wrapper
                        .of('S', "snapshots")
                        .into_iter()
                        .filter(|e| e.detail.split_whitespace().any(|a| a == tag))
                        .count()
                };
                rig.wrapper.hold("snapshots");
                run_backup(client, &b2.id);
                let b2_tag = b2.meta_tag();
                wait_until_within(WRITE_TIMEOUT, "the check of b2 lists", || {
                    listings_of(&b2_tag) == 1
                });
                assert!(
                    state(client)
                        .destinations
                        .iter()
                        .find(|d| d.destination.id == fx.dest.id)
                        .expect("destination summary")
                        .busy,
                    "(a) destination summary reports busy while the post-backup recheck lists"
                );
                let refused = client
                    .run_destination_maintenance(fx.dest.id.as_str())
                    .expect_err("(a) maintenance refused while the check lists");
                assert_dbus_error_name(&refused, "net.daester.Kestic.Error.AlreadyRunning");

                run_backup(client, &fx.backup.id);
                // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async recheck dispatch.
                rig.clock.wait_ticks(25);
                assert_eq!(
                    listings_of(&b1_tag),
                    0,
                    "(b) the check of b1 waits while the destination is held"
                );
                rig.wrapper.release("snapshots");
                wait_until_within(WRITE_TIMEOUT, "the metadata snapshot of b1 is back", || {
                    !repo.snapshots(&b1_tag).is_empty()
                });
                wait_for_state(
                    client,
                    WRITE_TIMEOUT,
                    "destination idle after recheck and rewrite",
                    |s| {
                        s.destinations
                            .iter()
                            .find(|d| d.destination.id == fx.dest.id)
                            .is_some_and(|d| !d.busy)
                            && !backup_summary(s, &fx.backup.id).meta_pending
                    },
                );
                assert_eq!(
                    repo.snapshots(&b1_tag).len(),
                    1,
                    "(b) the later check wrote the metadata snapshot of b1 again"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// A metadata write whose `forget` is skipped because a restore uses the destination (a) leaves
/// the older metadata snapshots alone while the restore runs, and (b) runs that `forget` once,
/// after the restore has ended.
#[test]
fn m6_04_skipped_forget_runs_once_the_destination_is_free() {
    run_isolated_test(
        "m6_04_skipped_forget_runs_once_the_destination_is_free",
        "KESTIC_M6_04_FORGET_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let fx = RestoreFixture::start(root, &variant, "M604R", small_tree, |o| {
                    o.enable_scheduler = true;
                    o.enable_meta_snapshots = true;
                });
                let client = &fx.rig.daemon.client;
                wait_meta_written(client, &fx.backup.id);
                let meta_tag = fx.backup.meta_tag();
                let meta_forgets = || {
                    fx.rig
                        .wrapper
                        .of('S', "forget")
                        .into_iter()
                        .filter(|e| e.detail.split_whitespace().any(|a| a == meta_tag))
                        .count()
                };
                let before = meta_forgets();

                fx.rig.wrapper.hold("restore");
                let target = RestoreTarget::NewFolder {
                    dir: fx.new_dir("out").to_string_lossy().into_owned(),
                };
                let run_id = fx
                    .start_restore(&[], target, RestoreOverwrite::Never, None)
                    .expect("StartRestore");
                fx.rig.wrapper.wait_for('S', "restore", 1, WRITE_TIMEOUT);
                change_backup(client, &fx.backup, |b| b.name = "Home changed".to_string());
                wait_meta_written(client, &fx.backup.id);
                assert_eq!(
                    meta_forgets(),
                    before,
                    "(a) no forget of the metadata snapshots while the restore runs"
                );

                fx.rig.wrapper.release("restore");
                fx.wait_run(&run_id);
                wait_until_within(WRITE_TIMEOUT, "the skipped forget", || {
                    meta_forgets() > before
                });
                fx.rig.wrapper.wait_for(
                    'E',
                    "forget",
                    fx.rig.wrapper.of('S', "forget").len(),
                    WRITE_TIMEOUT,
                );
                wait_for_state(
                    client,
                    WRITE_TIMEOUT,
                    "destination idle after skipped forget",
                    |s| {
                        !dest_summary(s, &fx.dest.id).busy
                            && !backup_summary(s, &fx.backup.id).meta_pending
                    },
                );
                // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async forget dispatch.
                fx.rig.clock.wait_ticks(25);
                assert_eq!(
                    meta_forgets(),
                    before + 1,
                    "(b) the skipped forget ran once"
                );
                fx.rig.daemon.stop();
            }
        },
    );
}
