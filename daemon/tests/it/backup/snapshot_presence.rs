// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S63: the snapshot of the last successful run is checked whenever the daemon reads a
//! snapshot list (`AC-M6-42-1` (d), (e)), against real restic (0.18.0 and latest) on a temp
//! repository that `restic forget` changes from outside.

use crate::common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use crate::common::fakes::StdFakes;
use crate::common::fixtures::{
    RawSnapshot, VariantFixture, add_local_destination, for_variants_with, seed_local_destination,
    write_snapshot,
};
use crate::common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, run_isolated_test,
};
use crate::common::restic_spy::restic_cmd;
use crate::common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, backup_summary, dest_summary, executed_runs,
    wait_for_state,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::keys::recovery_kit::{KitHint, new_kit_passphrase};
use kestic_core::meta_snapshot::{MetaDocument, parse_meta_document};
use kestic_core::model::{
    Backup, Destination, DestinationKind, KeepCount, KeyId, MaintenanceEntrySchedule,
    RetentionPolicy, RunStatus, Schedule,
};
use kestic_core::model::{Run, Source, TimeOfDay};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{
    BackupSummaryDto, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, OverallStatusDto, OverallStatusKind,
};
use kestic_i18n::codes::ErrorKind;
use kestic_i18n::messages::{all_backed_up_message, overall_headline};
use kestic_test_support::password::strong_password;
use kestic_test_support::wait::try_poll_within;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;
use time::{Duration as TimeDuration, UtcOffset};

/// A daemon with one local destination and the backup «Home» (daily at 12:00) on it.
struct Fixture {
    rig: DaemonRig,
    dest: Destination,
    password: String,
    home: Backup,
    /// The scheduler runs; the fake clock then stays at 10:00, before the day's slot.
    scheduler: bool,
}

impl Fixture {
    /// Without the scheduler, the daemon's clock starts at `2020-01-05` and advances per backup
    /// (syncing to `restic`'s snapshot time only where rewrite time-window matching needs it).
    fn start(root: &Path, variant: &ResticVariant) -> Self {
        Self::start_with_opts(root, variant, false, false, false)
    }

    fn start_with_meta(root: &Path, variant: &ResticVariant) -> Self {
        Self::start_with_opts(root, variant, true, true, true)
    }

    fn start_with(root: &Path, variant: &ResticVariant, scheduler: bool) -> Self {
        Self::start_with_opts(root, variant, scheduler, false, false)
    }

    fn start_with_opts(
        root: &Path,
        variant: &ResticVariant,
        scheduler: bool,
        enable_meta_snapshots: bool,
        manual_only: bool,
    ) -> Self {
        let start_time = if scheduler && !manual_only {
            datetime!(2026-12-05 10:00:00 UTC)
        } else {
            // Start earlier than real host time so syncing the fake clock to restic snapshot
            // timestamps always moves strictly forward.
            datetime!(2020-01-05 10:00:00 UTC)
        };
        let rig = DaemonRig::start(root, variant, "M6S63", start_time, |o| {
            o.enable_scheduler = scheduler;
            o.enable_meta_snapshots = enable_meta_snapshots;
        });
        let repo_dir = root.join(&rig.sub).join("repo");
        let (dest, password) =
            add_local_destination(&rig.daemon.client, &variant.bin, &repo_dir, "NAS", |_| {});
        if manual_only {
            let mut manual = dest.maintenance.clone();
            manual.prune = MaintenanceEntrySchedule::ManualOnly;
            manual.check = MaintenanceEntrySchedule::ManualOnly;
            rig.daemon
                .client
                .update_destination_maintenance(dest.id.as_str(), &manual)
                .expect("disable scheduled maintenance");
        }
        let home = rig.add_backup_to(&dest, "Home", |b| {
            if manual_only {
                b.schedule = Schedule::ManualOnly;
            }
        });
        // Two more files, so that two rewrites each have something to exclude.
        let src = root.join(&rig.sub).join("src-Home");
        std::fs::write(src.join("extra.txt"), "extra").expect("write extra.txt");
        std::fs::write(src.join("other.txt"), "other").expect("write other.txt");
        Self {
            rig,
            dest,
            password,
            home,
            scheduler,
        }
    }

    fn repo(&self) -> PathBuf {
        let DestinationKind::Local { path } = &self.dest.kind else {
            panic!("local destination expected");
        };
        path.clone()
    }

    fn summary(&self) -> BackupSummaryDto {
        let state = self.rig.daemon.client.get_state().expect("GetState");
        backup_summary(&state, &self.home.id).clone()
    }

    /// Runs «Home» through the daemon and returns the snapshot ID its run recorded.
    fn back_up(&self, label: &str) -> String {
        let before = self.summary().last_run.map(|r| r.id().clone());
        if !self.scheduler {
            self.rig.clock.advance(Duration::from_secs(1));
        }
        self.rig
            .daemon
            .client
            .start_backup(self.home.id.as_str())
            .expect("StartBackup");
        let state = wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(60),
            label,
            |s| {
                backup_summary(s, &self.home.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| Some(r.id()) != before.as_ref() && r.status() == RunStatus::Ok)
            },
        );
        backup_summary(&state, &self.home.id)
            .last_run
            .as_ref()
            .and_then(|r| r.stats())
            .and_then(|s| s.snapshot_id.as_ref())
            .map(|id| id.as_str().to_owned())
            .expect("the backup run recorded its snapshot ID")
    }

    /// `restic forget <id>` from outside Kestic, as in a shell.
    fn forget_outside(&self, snapshot_id: &str) {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), &self.password)
            .args(["forget", "--no-cache", snapshot_id])
            .output()
            .expect("run restic forget");
        assert!(
            out.status.success(),
            "restic forget: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn wait_idle_before_rewrite(&self) {
        wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(60),
            "daemon idle before outside rewrite",
            |s| {
                !dest_summary(s, &self.dest.id).busy
                    && !backup_summary(s, &self.home.id).meta_pending
            },
        );
    }

    /// `restic rewrite --forget --exclude <pattern>` from outside Kestic: replaces each snapshot
    /// with a new one that names the replaced one as `original`.
    fn rewrite_outside(&self, exclude: &str) {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), &self.password)
            .args(["rewrite", "--no-cache", "--forget", "--exclude", exclude])
            .output()
            .expect("run restic rewrite");
        assert!(
            out.status.success(),
            "restic rewrite: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn list_backup(&self) -> kestic_daemon::dbus_api::BackupSnapshotsDto {
        self.rig
            .daemon
            .client
            .list_backup_snapshots(self.home.id.as_str())
            .expect("ListBackupSnapshots")
    }

    fn list_destination(&self) -> kestic_daemon::dbus_api::DestinationSnapshotsDto {
        self.rig
            .daemon
            .client
            .list_destination_snapshots(self.dest.id.as_str())
            .expect("ListDestinationSnapshots")
    }

    /// Runs `list` with the repository moved away, so that restic cannot open it.
    fn with_repo_away<T>(&self, list: impl FnOnce() -> T) -> T {
        let repo = self.repo();
        let moved = repo.with_extension("away");
        std::fs::rename(&repo, &moved).expect("move repo away");
        let result = list();
        std::fs::rename(&moved, &repo).expect("move repo back");
        result
    }

    fn snapshots_json(&self) -> Vec<serde_json::Value> {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), &self.password)
            .args(["snapshots", "--no-cache", "--json"])
            .output()
            .expect("run restic snapshots");
        assert!(
            out.status.success(),
            "restic snapshots: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("parse restic snapshots json")
    }

    fn tag_outside(&self, args: &[&str]) {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), &self.password)
            .args(["tag", "--no-cache"])
            .args(args)
            .output()
            .expect("run restic tag");
        assert!(
            out.status.success(),
            "restic tag: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn key_list(&self, password: &str) -> Vec<serde_json::Value> {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), password)
            .args(["key", "list", "--no-cache", "--json"])
            .output()
            .expect("run restic key list");
        assert!(
            out.status.success(),
            "restic key list: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("parse restic key list json")
    }

    fn key_add_outside(&self, new_password: &str) {
        let mut pw_file =
            NamedTempFile::new_in(self.rig.root.join(&self.rig.sub)).expect("create temp pw file");
        std::fs::set_permissions(pw_file.path(), std::fs::Permissions::from_mode(0o600))
            .expect("chmod 0600 password file");
        writeln!(pw_file, "{new_password}").expect("write new password file");
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), &self.password)
            .args(["key", "add", "--no-cache", "--new-password-file"])
            .arg(pw_file.path())
            .output()
            .expect("run restic key add");
        assert!(
            out.status.success(),
            "restic key add: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn key_remove_outside(&self, auth_password: &str, key_id: &str) {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), auth_password)
            .args(["key", "remove", "--no-cache", key_id])
            .output()
            .expect("run restic key remove");
        assert!(
            out.status.success(),
            "restic key remove: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn latest_meta_snapshot_id(&self) -> String {
        let meta_tag = self.home.meta_tag();
        self.snapshots_json()
            .into_iter()
            .rfind(|s| {
                s["tags"]
                    .as_array()
                    .is_some_and(|t| t.iter().any(|v| v.as_str() == Some(&meta_tag)))
            })
            .and_then(|s| s["id"].as_str().map(str::to_owned))
            .expect("latest metadata snapshot ID")
    }

    fn meta_document(&self) -> MetaDocument {
        let out = restic_cmd(&self.rig.variant.bin, &self.repo(), &self.password)
            .args([
                "dump",
                "--no-cache",
                "--tag",
                &self.home.meta_tag(),
                "latest",
                "kestic-meta.json",
            ])
            .output()
            .expect("run restic dump kestic-meta.json");
        assert!(
            out.status.success(),
            "restic dump kestic-meta.json: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        parse_meta_document(&out.stdout, &self.home.id).expect("parse metadata document")
    }

    fn snapshot_time(&self, snapshot_id: &str) -> OffsetDateTime {
        let raw = self
            .snapshots_json()
            .into_iter()
            .find(|s| s["id"].as_str() == Some(snapshot_id))
            .and_then(|s| s["time"].as_str().map(str::to_owned))
            .expect("snapshot time in restic json");
        OffsetDateTime::parse(&raw, &Rfc3339)
            .expect("parse restic snapshot RFC3339 time")
            .to_offset(UtcOffset::UTC)
    }

    fn start_and_wait_failed_backup(&self, label: &str) -> BackupSummaryDto {
        let before = self.summary().last_run.map(|r| r.id().clone());
        self.rig.clock.advance(Duration::from_secs(1));
        self.rig
            .daemon
            .client
            .start_backup(self.home.id.as_str())
            .expect("StartBackup");
        let state = wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(60),
            label,
            |s| {
                backup_summary(s, &self.home.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| {
                        Some(r.id()) != before.as_ref() && r.status() == RunStatus::Error
                    })
            },
        );
        backup_summary(&state, &self.home.id).clone()
    }
}

impl VariantFixture for Fixture {
    fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// AC-M6-42-1 (d), (e): after an outside `restic forget` of the last success's snapshot, the
/// next snapshot list marks it missing, the last success time stays, and the overall status is no
/// longer «All data backed up»; a failed list keeps the mark, a newer success clears it, a
/// snapshot rewritten twice from outside still counts as present, and the destination list
/// marks a missing snapshot as well.
fn overall_headline_for_state(
    state: &kestic_daemon::dbus_api::DaemonStateDto,
) -> kestic_i18n::messages::Message {
    overall_headline(
        &state
            .overall
            .counts(state.backups.len(), &state.destinations),
        None,
        None,
    )
}

#[test]
fn ac_m6_42_1_d_outside_forget_marks_last_snapshot_missing() {
    run_isolated_test(
        "ac_m6_42_1_d_outside_forget_marks_last_snapshot_missing",
        "KESTIC_AC_M6_42_1_D_INNER",
        |root| {
            let fakes = StdFakes::start();
            for_variants_with(variants_issue_404(), root, Fixture::start, |fx, v| {
                let first = fx.back_up("first backup");
                let first_restic_time = fx.snapshot_time(&first);
                let first_taken = Instant::now();
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_snapshots.len(),
                    1,
                    "{}: one snapshot",
                    v.label
                );
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: (d) a list with the snapshot does not mark it",
                    v.label
                );
                let state = fx.rig.daemon.client.get_state().expect("GetState");
                assert_eq!(
                    state.overall.kind,
                    OverallStatusKind::Ok,
                    "{}: all backed up before the outside change",
                    v.label
                );
                let last_success = fx.summary().last_success_at_unix;

                let signals = KesticSignalCollector::start(
                    &v.bus_name("M6S63"),
                    KESTIC_OBJECT_PATH,
                    KESTIC_INTERFACE_V1,
                );
                let notified_before = fakes.notif.snapshot().len();
                fx.forget_outside(&first);
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: (d) nothing changes before Kestic reads a list",
                    v.label
                );
                let listed = fx.list_backup();
                assert!(
                    listed.current_snapshots.is_empty(),
                    "{}: the forgotten snapshot is gone",
                    v.label
                );
                assert!(
                    announced_warning(&signals),
                    "{}: (d) `StatusChanged` announces the changed overall status",
                    v.label
                );
                // `record_listed_snapshots` emits no notification; read summary before checking.
                let summary = fx.summary();
                assert_eq!(
                    fakes.notif.snapshot().len(),
                    notified_before,
                    "{}: (e) the missing snapshot sends no notification",
                    v.label
                );
                assert!(
                    summary.last_snapshot_missing,
                    "{}: (d) the backup's snapshot list marks the last success's snapshot missing",
                    v.label
                );
                assert!(
                    last_success.is_some(),
                    "{}: a last success before the outside change",
                    v.label
                );
                assert_eq!(
                    summary.last_success_at_unix, None,
                    "{}: (f) without a remaining snapshot the backup counts as never backed up",
                    v.label
                );
                let state = fx.rig.daemon.client.get_state().expect("GetState");
                assert_eq!(
                    state.overall.kind,
                    OverallStatusKind::Warning,
                    "{}: (e) the overall status is not «All data backed up»",
                    v.label
                );
                assert_ne!(
                    overall_headline_for_state(&state),
                    all_backed_up_message(),
                    "{}: (e) the overview headline is not «All data backed up»",
                    v.label
                );

                let failed = fx.with_repo_away(|| fx.list_backup());
                assert!(
                    failed.current_error.is_some(),
                    "{}: the backup's list fails",
                    v.label
                );
                assert!(
                    fx.summary().last_snapshot_missing,
                    "{}: (d) a failed backup list keeps the mark",
                    v.label
                );

                // Advance the fake clock from the first snapshot's timestamp by monotonic elapsed
                // time so double-rewrites stay inside `RUN_TIME_TOLERANCE` (±2 min) without reading
                // the system wall clock directly.
                let elapsed = TimeDuration::try_from(first_taken.elapsed())
                    .expect("elapsed fits time::Duration");
                fx.rig.clock.set(first_restic_time + elapsed);
                fx.back_up("second backup");
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: (d) a newer success clears the mark",
                    v.label
                );

                // The second rewrite names only the first rewrite as `original`.
                fx.wait_idle_before_rewrite();
                fx.rewrite_outside("extra.txt");
                fx.rewrite_outside("other.txt");
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_snapshots.len(),
                    1,
                    "{}: one rewritten snapshot",
                    v.label
                );
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: (d) a snapshot rewritten twice still counts as present",
                    v.label
                );

                fx.forget_outside(&listed.current_snapshots[0].id);
                let dest_list = fx.list_destination();
                assert_eq!(
                    dest_list.error_kind, None,
                    "{}: the destination list is read",
                    v.label
                );
                assert!(
                    fx.summary().last_snapshot_missing,
                    "{}: (d) the destination list marks it as well",
                    v.label
                );

                let failed = fx.with_repo_away(|| fx.list_destination());
                assert!(
                    failed.error_kind.is_some(),
                    "{}: the destination list fails",
                    v.label
                );
                assert!(
                    fx.summary().last_snapshot_missing,
                    "{}: (d) a failed destination list keeps the mark",
                    v.label
                );
            });
        },
    );
}

/// AC-M6-42-1 (g): once a snapshot list showed the last success's snapshot missing, the scheduler
/// starts the backup at its next tick although no slot is due (fake clock at 10:00, slot at
/// 12:00), and the successful run clears the mark.
#[test]
fn ac_m6_42_1_g_scheduler_backs_up_again_while_the_snapshot_is_missing() {
    run_isolated_test(
        "ac_m6_42_1_g_scheduler_backs_up_again_while_the_snapshot_is_missing",
        "KESTIC_AC_M6_42_1_G_INNER",
        |root| {
            for_variants_with(
                variants_issue_404(),
                root,
                |r, v| Fixture::start_with(r, v, true),
                |fx, v| {
                    let first = fx.back_up("first backup");
                    fx.forget_outside(&first);
                    // Later the same morning, still before the day's slot at 12:00.
                    fx.rig.clock.set(datetime!(2026-12-05 10:30:00 UTC));
                    fx.rig.clock.wait_ticks(3);
                    let state = fx.rig.daemon.client.get_state().expect("GetState");
                    assert_eq!(
                        executed_runs(&state, &fx.home.id),
                        1,
                        "{}: (g) no run before Kestic knows that the snapshot is missing",
                        v.label
                    );

                    let before = fx.summary().last_run.map(|r| r.id().clone());
                    fx.list_backup();
                    let state = wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "the scheduler's catch-up run",
                        |s| {
                            backup_summary(s, &fx.home.id)
                                .last_run
                                .as_ref()
                                .is_some_and(|r| {
                                    Some(r.id()) != before.as_ref() && r.status() == RunStatus::Ok
                                })
                        },
                    );
                    assert_eq!(
                        executed_runs(&state, &fx.home.id),
                        2,
                        "{}: (g) the scheduler started the backup without a due slot",
                        v.label
                    );
                    let summary = backup_summary(&state, &fx.home.id);
                    assert!(
                        !summary.last_snapshot_missing,
                        "{}: (g) the successful run clears the mark",
                        v.label
                    );
                    assert!(
                        summary.last_success_at_unix.is_some(),
                        "{}: (g) and the backup counts as backed up again",
                        v.label
                    );
                    fx.rig.clock.wait_ticks(3);
                    let state = fx.rig.daemon.client.get_state().expect("GetState");
                    assert_eq!(
                        executed_runs(&state, &fx.home.id),
                        2,
                        "{}: (g) no further run after that",
                        v.label
                    );
                },
            );
        },
    );
}

/// Whether `StatusChanged` announced the overall status «Warning» within 10 seconds.
fn announced_warning(signals: &KesticSignalCollector) -> bool {
    try_poll_within(Duration::from_secs(10), || {
        signals
            .snapshot()
            .iter()
            .any(|sig| {
                matches!(sig, CapturedKesticSignal::StatusChanged(json)
                    if serde_json::from_str::<OverallStatusDto>(json)
                        .is_ok_and(|o| o.kind == OverallStatusKind::Warning))
            })
            .then_some(())
    })
    .is_some()
}

fn variants_issue_404() -> Vec<ResticVariant> {
    restic_variants_all(VersionDependent::AcceptanceCriterion(
        "issue #404: outside rewrite, tag, key add, key remove against restic 0.18.0 and current",
    ))
}

/// Issue #404 (`rewrite`): outside `restic rewrite --forget` assigns a new snapshot ID with
/// `original`, keeps tags and time, leaves the metadata snapshot untouched, keeps the backup
/// assigned and marked present, and allows subsequent backups.
#[test]
fn issue_404_outside_rewrite_keeps_assignment_and_meta_snapshot() {
    run_isolated_test(
        "issue_404_outside_rewrite_keeps_assignment_and_meta_snapshot",
        "KESTIC_ISSUE_404_REWRITE_INNER",
        |root| {
            for_variants_with(
                variants_issue_404(),
                root,
                Fixture::start_with_meta,
                |fx, v| {
                    // Wait for the metadata snapshot to be written by the scheduler.
                    wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "metadata snapshot written",
                        |s| !backup_summary(s, &fx.home.id).meta_pending,
                    );
                    let meta_id = fx.latest_meta_snapshot_id();
                    fx.rig.clock.set(fx.snapshot_time(&meta_id));
                    let orig_id = fx.back_up("initial backup");
                    let backup_tag = fx.home.tag();
                    let meta_tag = fx.home.meta_tag();

                    let before = fx.snapshots_json();
                    let orig_snap = before
                        .iter()
                        .find(|s| s["id"].as_str() == Some(orig_id.as_str()))
                        .expect("original backup snapshot");
                    let orig_time = orig_snap["time"].as_str().expect("orig time").to_string();
                    let meta_id_before = before
                        .iter()
                        .find(|s| {
                            s["tags"]
                                .as_array()
                                .is_some_and(|t| t.iter().any(|v| v.as_str() == Some(&meta_tag)))
                        })
                        .and_then(|s| s["id"].as_str())
                        .expect("metadata snapshot before rewrite")
                        .to_string();

                    fx.wait_idle_before_rewrite();
                    fx.rewrite_outside("extra.txt");

                    let after = fx.snapshots_json();
                    let rewritten = after
                        .iter()
                        .find(|s| s["original"].as_str() == Some(orig_id.as_str()))
                        .expect("rewritten snapshot with original set");
                    let new_id = rewritten["id"].as_str().expect("new id").to_string();
                    assert_ne!(new_id, orig_id, "{}: rewrite assigns a new ID", v.label);
                    assert_eq!(
                        rewritten["time"].as_str(),
                        Some(orig_time.as_str()),
                        "{}: rewrite keeps snapshot time",
                        v.label
                    );
                    assert!(
                        rewritten["tags"]
                            .as_array()
                            .is_some_and(|t| t.iter().any(|x| x.as_str() == Some(&backup_tag))),
                        "{}: rewrite keeps kestic:<backup-id> tag",
                        v.label
                    );
                    let meta_id_after = after
                        .iter()
                        .find(|s| {
                            s["tags"]
                                .as_array()
                                .is_some_and(|t| t.iter().any(|v| v.as_str() == Some(&meta_tag)))
                        })
                        .and_then(|s| s["id"].as_str())
                        .expect("metadata snapshot after rewrite");
                    assert_eq!(
                        meta_id_after, meta_id_before,
                        "{}: metadata snapshot is unchanged after rewrite",
                        v.label
                    );

                    let listed = fx.list_backup();
                    assert_eq!(
                        listed.current_snapshots.len(),
                        1,
                        "{}: rewritten snapshot stays assigned to the backup",
                        v.label
                    );
                    assert_eq!(
                        listed.current_snapshots[0].id, new_id,
                        "{}: listed snapshot carries the rewritten ID",
                        v.label
                    );
                    assert!(
                        !fx.summary().last_snapshot_missing,
                        "{}: rewritten snapshot counts as present",
                        v.label
                    );
                    let state = wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "overall status settled after rewrite",
                        |s| s.overall.kind != OverallStatusKind::Running,
                    );
                    assert_eq!(
                        state.overall.kind,
                        OverallStatusKind::ManualOnly,
                        "{}: overall status stays ManualOnly (not Warning)",
                        v.label
                    );

                    // A second rewrite overwrites `original` with the intermediate ID, so Kestic
                    // matches it via the run's +/-2 minute time window.
                    fx.wait_idle_before_rewrite();
                    fx.rewrite_outside("other.txt");
                    let listed = fx.list_backup();
                    assert_eq!(
                        listed.current_snapshots.len(),
                        1,
                        "{}: snapshot rewritten twice stays assigned",
                        v.label
                    );
                    assert!(
                        !fx.summary().last_snapshot_missing,
                        "{}: snapshot rewritten twice stays present via run time window",
                        v.label
                    );

                    // Enable keep_last=1 retention and run a follow-up backup so forget runs too.
                    let summary = fx.summary();
                    let mut home = fx.home.clone();
                    home.retention = RetentionPolicy {
                        keep_last: Some(KeepCount::Count(1)),
                        ..RetentionPolicy::empty()
                    };
                    fx.rig
                        .daemon
                        .client
                        .update_backup(&home, &summary.revision)
                        .expect("UpdateBackup retention");
                    wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "metadata snapshot updated after retention change",
                        |s| !backup_summary(s, &fx.home.id).meta_pending,
                    );
                    let second_id = fx.back_up("follow-up backup with retention after rewrite");
                    let listed = fx.list_backup();
                    assert_eq!(
                        listed.current_snapshots.len(),
                        1,
                        "{}: follow-up backup and forget succeed after rewrite (keep_last=1)",
                        v.label
                    );
                    assert_eq!(
                        listed.current_snapshots[0].id, second_id,
                        "{}: newest snapshot kept after retention",
                        v.label
                    );
                },
            );
        },
    );
}

/// Issue #404 (`tag`): adding a non-Kestic tag keeps assignment and presence; removing
/// `kestic:<backup-id>` moves the snapshot to unassigned and marks the last snapshot missing;
/// re-adding `kestic:<backup-id>` restores assignment and presence.
#[test]
fn issue_404_outside_tag_updates_assignment_and_presence() {
    run_isolated_test(
        "issue_404_outside_tag_updates_assignment_and_presence",
        "KESTIC_ISSUE_404_TAG_INNER",
        |root| {
            for_variants_with(variants_issue_404(), root, Fixture::start, |fx, v| {
                let first_id = fx.back_up("initial backup");
                let backup_tag = fx.home.tag();

                fx.tag_outside(&["--add", "manual", &first_id]);
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_snapshots.len(),
                    1,
                    "{}: snapshot with extra tag stays assigned",
                    v.label
                );
                let tagged_id = listed.current_snapshots[0].id.clone();
                assert_ne!(
                    tagged_id, first_id,
                    "{}: restic tag assigns a new snapshot ID",
                    v.label
                );
                assert!(
                    listed.current_snapshots[0]
                        .tags
                        .iter()
                        .any(|t| t == "manual"),
                    "{}: extra tag is visible",
                    v.label
                );
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: snapshot with extra tag still counts as present",
                    v.label
                );

                fx.tag_outside(&["--remove", &backup_tag, &tagged_id]);
                let listed = fx.list_backup();
                assert!(
                    listed.current_snapshots.is_empty(),
                    "{}: removing kestic:<backup-id> unassigns the snapshot",
                    v.label
                );
                let dest_list = fx.list_destination();
                assert_eq!(
                    dest_list.unassigned.len(),
                    1,
                    "{}: untagged snapshot appears in unassigned",
                    v.label
                );
                let untagged_id = dest_list.unassigned[0].id.clone();
                assert!(
                    fx.summary().last_snapshot_missing,
                    "{}: removing kestic:<backup-id> marks last snapshot missing",
                    v.label
                );
                let state = fx.rig.daemon.client.get_state().expect("GetState");
                assert_eq!(
                    state.overall.kind,
                    OverallStatusKind::Warning,
                    "{}: overall status becomes Warning",
                    v.label
                );

                fx.tag_outside(&["--add", &backup_tag, &untagged_id]);
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_snapshots.len(),
                    1,
                    "{}: re-adding kestic:<backup-id> assigns the snapshot again",
                    v.label
                );
                let restored_id = listed.current_snapshots[0].id.clone();
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: re-adding kestic:<backup-id> clears missing mark",
                    v.label
                );
                let state = fx.rig.daemon.client.get_state().expect("GetState");
                assert_eq!(
                    state.overall.kind,
                    OverallStatusKind::Ok,
                    "{}: overall status returns to Ok",
                    v.label
                );

                // Adding a second distinct `kestic:` tag alongside `kestic:<backup-id>` puts it
                // in `unassigned` (never `orphaned`/`described`) and marks it missing.
                fx.tag_outside(&["--add", "kestic:otherunconf", &restored_id]);
                let listed = fx.list_backup();
                assert!(
                    listed.current_snapshots.is_empty(),
                    "{}: second distinct kestic: tag removes unique assignment",
                    v.label
                );
                let dest_list = fx.list_destination();
                assert_eq!(
                    dest_list.unassigned.len(),
                    1,
                    "{}: snapshot with two kestic: tags lands in unassigned",
                    v.label
                );
                assert!(
                    dest_list.orphaned.is_empty() && dest_list.described.is_empty(),
                    "{}: snapshot with two kestic: tags is not orphaned or described",
                    v.label
                );
                assert!(
                    fx.summary().last_snapshot_missing,
                    "{}: snapshot with two kestic: tags marks last snapshot missing",
                    v.label
                );
                let two_tags_id = dest_list.unassigned[0].id.clone();

                // Removing `kestic:<backup-id>` leaves a single unconfigured `kestic:` tag -> orphaned.
                fx.tag_outside(&["--remove", &backup_tag, &two_tags_id]);
                let dest_list = fx.list_destination();
                assert!(
                    dest_list.unassigned.is_empty(),
                    "{}: snapshot with single unconfigured kestic: tag leaves unassigned",
                    v.label
                );
                assert_eq!(
                    dest_list.orphaned.len(),
                    1,
                    "{}: snapshot with single unconfigured kestic: tag lands in orphaned",
                    v.label
                );

                // Tagging a separate, previously untagged snapshot assigns it to the backup.
                let ext_work = root.join(v.sub("ext-untagged"));
                write_snapshot(
                    &v.bin,
                    &fx.repo(),
                    &fx.password,
                    &ext_work,
                    &RawSnapshot {
                        tag: "",
                        time: "2026-12-05 11:00:00",
                        host: "outside-host",
                    },
                );
                let ext_id = fx
                    .list_destination()
                    .unassigned
                    .into_iter()
                    .next()
                    .expect("untagged external snapshot")
                    .id;
                fx.tag_outside(&["--add", &backup_tag, &ext_id]);
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_snapshots.len(),
                    1,
                    "{}: tagging an untagged snapshot assigns it to the backup",
                    v.label
                );
            });
        },
    );
}

/// Issue #404 (`key add`): adding an extra repository key from outside leaves Kestic's stored
/// password working for snapshot listing and backups.
#[test]
fn issue_404_outside_key_add_keeps_kestic_working() {
    run_isolated_test(
        "issue_404_outside_key_add_keeps_kestic_working",
        "KESTIC_ISSUE_404_KEY_ADD_INNER",
        |root| {
            for_variants_with(variants_issue_404(), root, Fixture::start, |fx, v| {
                fx.back_up("initial backup");

                let keys_before = fx.key_list(&fx.password);
                assert_eq!(keys_before.len(), 1, "{}: one key initially", v.label);

                let second_pw = strong_password();
                fx.key_add_outside(second_pw.as_str());
                let keys_after = fx.key_list(&fx.password);
                assert_eq!(keys_after.len(), 2, "{}: second key added", v.label);

                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_error_kind, None,
                    "{}: listing snapshots succeeds after outside key add",
                    v.label
                );
                assert_eq!(listed.current_snapshots.len(), 1);

                fx.back_up("backup after key add");
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_snapshots.len(),
                    2,
                    "{}: backup succeeds after outside key add",
                    v.label
                );
            });
        },
    );
}

/// Issue #404 (`key remove`): removing another key leaves Kestic working; removing Kestic's own
/// key causes the next list and backup to fail with `WrongPassword` (exit 12) and marks the
/// destination password rejected.
#[test]
fn issue_404_outside_key_remove_other_and_own_key() {
    run_isolated_test(
        "issue_404_outside_key_remove_other_and_own_key",
        "KESTIC_ISSUE_404_KEY_REMOVE_INNER",
        |root| {
            for_variants_with(variants_issue_404(), root, Fixture::start, |fx, v| {
                fx.back_up("initial backup");

                let second_pw = strong_password();
                fx.key_add_outside(second_pw.as_str());
                let keys = fx.key_list(&fx.password);
                assert_eq!(keys.len(), 2, "{}: two keys present", v.label);

                let own_key_id = keys
                    .iter()
                    .find(|k| k["current"].as_bool() == Some(true))
                    .and_then(|k| k["id"].as_str())
                    .expect("current key id")
                    .to_string();
                let other_key_id = keys
                    .iter()
                    .find(|k| k["current"].as_bool() != Some(true))
                    .and_then(|k| k["id"].as_str())
                    .expect("other key id")
                    .to_string();

                // Removing another key leaves Kestic working.
                fx.key_remove_outside(&fx.password, &other_key_id);
                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_error_kind, None,
                    "{}: listing succeeds after removing another key",
                    v.label
                );
                fx.back_up("backup after removing other key");

                // Add a replacement key so restic allows removing Kestic's own key.
                fx.key_add_outside(second_pw.as_str());
                fx.key_remove_outside(second_pw.as_str(), &own_key_id);

                let listed = fx.list_backup();
                assert_eq!(
                    listed.current_error_kind,
                    Some(ErrorKind::WrongPassword),
                    "{}: removing Kestic's own key yields WrongPassword on list",
                    v.label
                );

                let summary = fx.start_and_wait_failed_backup("backup after removing own key");
                let last_run = summary.last_run.expect("last run recorded");
                assert_eq!(
                    last_run.status(),
                    RunStatus::Error,
                    "{}: backup fails after removing Kestic's own key",
                    v.label
                );
                assert_eq!(
                    last_run.error_kind(),
                    Some(ErrorKind::WrongPassword),
                    "{}: backup failure is classified as WrongPassword",
                    v.label
                );
                assert_eq!(
                    last_run.exit_code(),
                    Some(12),
                    "{}: backup failure records restic exit code 12",
                    v.label
                );
                let state = fx.rig.daemon.client.get_state().expect("GetState");
                assert!(
                    dest_summary(&state, &fx.dest.id).password_rejected,
                    "{}: destination marks password_rejected after exit 12",
                    v.label
                );
            });
        },
    );
}

/// Issue #404 (external recovery-kit `key remove`): removing the recovery-kit key outside Kestic
/// leaves `KitHint::HasKit`, triggers no separate metadata run, keeps backup/list working, records
/// `recovery_key_id: null` in the next metadata snapshot, and allows replacing the kit without
/// failing on the already-removed key.
#[test]
fn issue_404_outside_recovery_kit_key_remove_updates_next_meta_snapshot() {
    run_isolated_test(
        "issue_404_outside_recovery_kit_key_remove_updates_next_meta_snapshot",
        "KESTIC_ISSUE_404_KIT_KEY_REMOVE_INNER",
        |root| {
            for_variants_with(
                variants_issue_404(),
                root,
                Fixture::start_with_meta,
                |fx, v| {
                    wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "initial metadata snapshot written",
                        |s| !backup_summary(s, &fx.home.id).meta_pending,
                    );
                    let passphrase = new_kit_passphrase().expect("kit passphrase");
                    fx.rig
                        .daemon
                        .client
                        .activate_recovery_kit(fx.dest.id.as_str(), &passphrase, true, "")
                        .expect("ActivateRecoveryKit");
                    let state = wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "metadata snapshot updated with recovery kit key",
                        |s| !backup_summary(s, &fx.home.id).meta_pending,
                    );
                    let kit_key_id = state
                        .config
                        .destination(&fx.dest.id)
                        .and_then(|d| d.recovery_kit_key().map(str::to_owned))
                        .expect("recovery kit key recorded in config");
                    let meta_id_with_kit = fx.latest_meta_snapshot_id();
                    assert_eq!(
                        fx.meta_document()
                            .keys
                            .recovery_key_id
                            .as_ref()
                            .map(KeyId::as_str),
                        Some(kit_key_id.as_str()),
                        "{}: metadata snapshot records recovery kit key",
                        v.label
                    );

                    // Remove the recovery-kit key externally.
                    fx.key_remove_outside(&fx.password, &kit_key_id);
                    assert_eq!(
                        fx.key_list(&fx.password).len(),
                        1,
                        "{}: only Kestic's daily key remains",
                        v.label
                    );
                    let state = fx.rig.daemon.client.get_state().expect("GetState");
                    assert_eq!(
                        dest_summary(&state, &fx.dest.id).kit_hint(false),
                        KitHint::HasKit,
                        "{}: config keeps KitHint::HasKit after external kit key removal",
                        v.label
                    );
                    assert!(
                        !backup_summary(&state, &fx.home.id).meta_pending,
                        "{}: external kit key removal sets no meta_pending flag",
                        v.label
                    );
                    assert_eq!(
                        fx.list_backup().current_error_kind,
                        None,
                        "{}: listing snapshots succeeds after external kit key removal",
                        v.label
                    );
                    fx.back_up("backup after external kit key removal");
                    assert_eq!(
                        fx.latest_meta_snapshot_id(),
                        meta_id_with_kit,
                        "{}: no separate metadata snapshot run was triggered",
                        v.label
                    );

                    // Next metadata snapshot records `recovery_key_id: null`.
                    let summary = fx.summary();
                    let mut home = fx.home.clone();
                    home.retention = RetentionPolicy {
                        keep_last: Some(KeepCount::Count(2)),
                        ..RetentionPolicy::empty()
                    };
                    fx.rig
                        .daemon
                        .client
                        .update_backup(&home, &summary.revision)
                        .expect("UpdateBackup to trigger metadata snapshot");
                    wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "next metadata snapshot written after external kit key removal",
                        |s| !backup_summary(s, &fx.home.id).meta_pending,
                    );
                    assert_ne!(
                        fx.latest_meta_snapshot_id(),
                        meta_id_with_kit,
                        "{}: a new metadata snapshot was written",
                        v.label
                    );
                    assert_eq!(
                        fx.meta_document().keys.recovery_key_id,
                        None,
                        "{}: next metadata snapshot records recovery_key_id: null",
                        v.label
                    );

                    // Replacing the kit succeeds even though the previous kit key is gone.
                    let passphrase2 = new_kit_passphrase().expect("replacement kit passphrase");
                    fx.rig
                        .daemon
                        .client
                        .activate_recovery_kit(fx.dest.id.as_str(), &passphrase2, true, &kit_key_id)
                        .expect("ActivateRecoveryKit replacement after external removal");
                    let state = wait_for_state(
                        &fx.rig.daemon.client,
                        Duration::from_secs(60),
                        "metadata snapshot updated with replacement recovery kit key",
                        |s| !backup_summary(s, &fx.home.id).meta_pending,
                    );
                    let new_kit_key_id = state
                        .config
                        .destination(&fx.dest.id)
                        .and_then(|d| d.recovery_kit_key().map(str::to_owned))
                        .expect("replacement recovery kit key recorded in config");
                    assert_ne!(
                        new_kit_key_id, kit_key_id,
                        "{}: replacement kit receives a new key ID",
                        v.label
                    );
                    assert_eq!(
                        fx.meta_document()
                            .keys
                            .recovery_key_id
                            .as_ref()
                            .map(KeyId::as_str),
                        Some(new_kit_key_id.as_str()),
                        "{}: metadata snapshot records the replacement recovery kit key",
                        v.label
                    );
                },
            );
        },
    );
}

/// 2026-12-01 14:00 Europe/Zurich.
const NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

fn days_ago(days: i64) -> OffsetDateTime {
    NOW - TimeDuration::days(days)
}

/// A finished run made by `make` at `started`, ended one minute later with `status`.
fn finished_run(
    started: OffsetDateTime,
    status: RunStatus,
    make: impl FnOnce(&FakeClock) -> Run,
) -> Run {
    let clock = FakeClock::new(started);
    let mut run = make(&clock);
    clock.advance(Duration::from_secs(60));
    match status {
        RunStatus::Ok => run.finish_ok(&clock, Some(0)).expect("ok"),
        RunStatus::Warning => run.finish_warning(&clock, Some(3), None).expect("warning"),
        RunStatus::Error => run.finish_error(&clock, Some(1), None).expect("error"),
        RunStatus::Cancelled => run.finish_cancelled(&clock, None).expect("cancelled"),
        RunStatus::Interrupted => run
            .finish_interrupted(&clock, None, None)
            .expect("interrupted"),
        RunStatus::Pending => run
            .defer_to_pending(&clock, kestic_core::model::PendingReason::Queued, None)
            .expect("pending"),
        RunStatus::Running => {}
    }
    run
}

fn backup_run(backup: &Backup, started: OffsetDateTime, status: RunStatus) -> Run {
    finished_run(started, status, |c| {
        Run::new_backup(c, backup).expect("backup run")
    })
}

struct Seeded {
    docs: Backup,
    photos: Backup,
    /// End of the newest Ok or Warning backup run of `docs`.
    docs_last_success: OffsetDateTime,
}

/// Writes `config.toml` with the backups «Docs» and «Photos» (daily 12:00) on one local
/// destination, and their runs in `history.db`.
fn seed(root: &Path, sub: &str) -> Seeded {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let (dest, _password) =
        seed_local_destination(root, &latest_variant().bin, "Seeded", &repo_dir);
    let daily = |name: &str, dest: &Destination| {
        let mut backup = Backup::new(name, Source::folder(&src_dir), dest.id.clone()).expect("bk");
        backup.schedule = Schedule::Daily {
            time: TimeOfDay::NOON,
        };
        backup
    };
    let docs = daily("Docs", &dest);
    let photos = daily("Photos", &dest);
    let other = daily("Other", &dest);
    let mut cfg = AppConfig::default();
    cfg.destinations.push(dest.clone());
    cfg.backups
        .extend([docs.clone(), photos.clone(), other.clone()]);
    save_config(&cfg_path, &cfg).expect("save config");

    // Ends exactly 3 days before `NOW`.
    let warning_start = days_ago(3) - TimeDuration::minutes(1);
    let runs = vec![
        backup_run(&docs, days_ago(6), RunStatus::Ok),
        // A warning counts: its snapshot was made.
        backup_run(&docs, warning_start, RunStatus::Warning),
        backup_run(&docs, days_ago(2), RunStatus::Error),
        backup_run(
            &docs,
            days_ago(2) + TimeDuration::hours(1),
            RunStatus::Cancelled,
        ),
        backup_run(
            &docs,
            days_ago(2) + TimeDuration::hours(2),
            RunStatus::Interrupted,
        ),
        finished_run(days_ago(1), RunStatus::Ok, |c| {
            Run::new_restore(c, dest.id.clone(), Some(docs.id.clone())).expect("restore run")
        }),
        finished_run(days_ago(1) + TimeDuration::hours(1), RunStatus::Ok, |c| {
            Run::new_maintenance(c, dest.id.clone()).expect("maintenance run")
        }),
        backup_run(&other, days_ago(1) + TimeDuration::hours(2), RunStatus::Ok),
        backup_run(&photos, days_ago(2), RunStatus::Error),
    ];
    let mut history = RunHistory::open(&state_dir).expect("open history");
    for run in &runs {
        history.upsert_run(run, &[]).expect("seed run");
    }
    for backup in [&docs, &photos] {
        let mut state = history
            .get_backup_runtime_state(&backup.id)
            .expect("runtime state");
        state.baseline_at = Some(days_ago(6));
        history
            .upsert_backup_runtime_state(&backup.id, &state)
            .expect("seed baseline");
    }
    Seeded {
        docs,
        photos,
        docs_last_success: warning_start + TimeDuration::minutes(1),
    }
}

/// AC-M6-42-1: `GetState` carries the end of the last Ok or Warning backup run per backup (a),
/// read again from the history after a daemon restart (b).
#[test]
fn ac_m6_42_1_last_success_in_get_state_survives_restart() {
    run_isolated_test(
        "ac_m6_42_1_last_success_in_get_state_survives_restart",
        "KESTIC_M6_42_1_INNER",
        |root| {
            // On battery: no seeded backup starts, the history stays as seeded.
            let _fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let sub = variant.sub("M6S42A");
            let seeded = seed(root, &sub);
            let expected = Some(seeded.docs_last_success.unix_timestamp());
            for round in ["first start", "after restart"] {
                let clock = Arc::new(FakeClock::new(NOW));
                let bus = variant.bus_name("M6S42A");
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::new(&sub, &bus, &variant.bin, clock as _),
                );
                let state = daemon.client.get_state().expect("GetState");
                let (a_or_b, label) = if round == "first start" {
                    ("(a)", "newest Ok or Warning backup run")
                } else {
                    ("(b)", "same value read from the history")
                };
                assert_eq!(
                    backup_summary(&state, &seeded.docs.id).last_success_at_unix,
                    expected,
                    "{a_or_b} {round}: {label}"
                );
                assert_eq!(
                    backup_summary(&state, &seeded.photos.id).last_success_at_unix,
                    None,
                    "{a_or_b} {round}: empty without a successful run"
                );
                daemon.stop();
            }
        },
    );
}
