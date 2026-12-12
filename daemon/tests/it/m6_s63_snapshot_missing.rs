// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S63: the snapshot of the last successful run is checked whenever the daemon reads a
//! snapshot list (`AC-M6-42-1` (d), (e)), against real restic (0.18.0 and latest) on a temp
//! repository that `restic forget` changes from outside.

use crate::common;

use common::m3::{
    M3Rig, ResticVariant, StdFakes, backup_summary, executed_runs, restic_cmd, settle,
    wait_for_state,
};
use common::m4::{VariantFixture, for_each_variant_with};
use common::{CapturedKesticSignal, KesticSignalCollector, run_isolated_test};
use kestic_core::model::{Backup, Destination, DestinationKind, RunStatus};
use kestic_daemon::dbus_api::{
    BackupSummaryDto, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, OverallStatusDto, OverallStatusKind,
};
use kestic_i18n::messages::{all_backed_up_message, overall_headline};
use kestic_test_support::wait::try_poll_within;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// A daemon with one local destination and the backup «Home» (daily at 12:00) on it.
struct Fixture {
    rig: M3Rig,
    dest: Destination,
    password: String,
    home: Backup,
    /// The scheduler runs; the fake clock then stays at 10:00, before the day's slot.
    scheduler: bool,
}

impl Fixture {
    /// Without the scheduler, the daemon's clock follows the real time at each backup.
    fn start(root: &Path, variant: &ResticVariant) -> Self {
        Self::start_with(root, variant, false)
    }

    fn start_with(root: &Path, variant: &ResticVariant, scheduler: bool) -> Self {
        let rig = M3Rig::start(
            root,
            variant,
            "M6S63",
            datetime!(2026-12-05 10:00:00 UTC),
            |o| o.enable_scheduler = scheduler,
        );
        let repo_dir = root.join(&rig.sub).join("repo");
        let (dest, password) = common::m3::add_local_destination(
            &rig.daemon.client,
            &variant.bin,
            &repo_dir,
            "NAS",
            |_| {},
        );
        let home = rig.add_backup_to(&dest, "Home", |_| {});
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
        // The run times come from the daemon's clock, the snapshot time from restic's.
        if !self.scheduler {
            self.rig.clock.set(OffsetDateTime::now_utc());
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
#[test]
fn ac_m6_42_1_d_outside_forget_marks_last_snapshot_missing() {
    run_isolated_test(
        "ac_m6_42_1_d_outside_forget_marks_last_snapshot_missing",
        "KESTIC_AC_M6_42_1_D_INNER",
        |root| {
            let fakes = StdFakes::start();
            for_each_variant_with(root, Fixture::start, |fx, v| {
                let first = fx.back_up("first backup");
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
                settle();
                assert_eq!(
                    fakes.notif.snapshot().len(),
                    notified_before,
                    "{}: (e) the missing snapshot sends no notification",
                    v.label
                );
                let summary = fx.summary();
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
                    overall_headline(&state.overall.counts(state.backups.len()), None, None),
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

                fx.back_up("second backup");
                assert!(
                    !fx.summary().last_snapshot_missing,
                    "{}: (d) a newer success clears the mark",
                    v.label
                );

                // The second rewrite names only the first rewrite as `original`.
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
            for_each_variant_with(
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
