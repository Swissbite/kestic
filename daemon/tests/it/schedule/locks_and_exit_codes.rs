// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic exit codes and backoff (`AC-M3-04-4`, `-5`, `-8`), stale lock detection and unlock
//! (`AC-M3-06-1`, `-2`), and lock/backoff regressions.

use crate::common;
use common::VersionDependent;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, spawn_test_daemon};
use common::fakes::{
    DesktopFakes, FakeSetup, StdFakes, notifications_for, start_fake_sni_watcher,
    wait_for_notifications,
};
use common::fixtures::{
    LocalBackupFixture, connect_rest_repo, seed_local_destination, write_incompressible_dataset,
};
use common::isolation::{
    ResticVariant, isolated_secret_store, latest_variant, restic_variants_all,
    restic_variants_latest, run_isolated_test,
};
use common::restic_spy::{hold_repo_lock, restic_repo_cmd, send_signal};
use common::state_wait::{
    UpdateNow, assert_dbus_error_name, backup_summary, count_runs, dest_summary, runtime_state,
    wait_for_backoff_attempt, wait_for_state,
};
use kestic_core::clock::FakeClock;
use kestic_core::model::{
    Destination, DestinationKind, KeepCount, PendingReason, RetentionPolicy, RunKind, RunStatus,
};
use kestic_core::restic::{ResticFailureKind, classify_exit};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::strong_password;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::tools::{find_lock_file, write_executable};
use kestic_test_support::wait::{wait_for_value, wait_until_within};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// 2026-12-01 11:59:30 Europe/Zurich.
const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);
/// 2026-12-01 12:00:05 Europe/Zurich.
const SLOT_1: OffsetDateTime = datetime!(2026-12-01 11:00:05 UTC);

struct LockRig {
    rig: DaemonRig,
    fixture: LocalBackupFixture,
}

fn start_lock_rig(root: &Path, variant: &ResticVariant, base: &str, mib: usize) -> LockRig {
    let rig = DaemonRig::start(root, variant, base, BEFORE_SLOT, |_| {});
    let fixture = rig.add_backup("Docs", |_| {});
    write_incompressible_dataset(&fixture.src_dir, mib, 1024 * 1024);
    LockRig { rig, fixture }
}

impl LockRig {
    /// Seeds a first snapshot with a manual run (restic `backup` exit 0, `forget` exit 0).
    fn seed_snapshot(&self) {
        self.rig
            .daemon
            .client
            .start_backup(&self.fixture.backup_id_str)
            .expect("seed run");
        wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(30),
            "seed Ok",
            |s| {
                backup_summary(s, &self.fixture.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            },
        );
    }

    fn restic_cmd(&self) -> Command {
        restic_repo_cmd(
            &self.rig.variant.bin,
            &self.fixture.repo_dir,
            &self.fixture.password,
            &self.rig.root.join("restic-cache"),
        )
    }
}

/// AC-M3-04-4: another process holds the exclusive lock (running `restic check`); the
/// scheduled `backup` ends with Exit 11 -> (a) `ausstehend` (backoff after failure), (b) retries
/// after 5/15/60 min counted from the end of the last attempt, (c) no immediate notification.
#[test]
fn ac_m3_04_4_exclusive_lock_exit_11_backoff_5_15_60_without_notification() {
    run_isolated_test(
        "ac_m3_04_4_exclusive_lock_exit_11_backoff_5_15_60_without_notification",
        "KESTIC_M3_04_4_INNER",
        |root| {
            let fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let lr = start_lock_rig(root, &variant, "M3E4", 16);
                let client = &lr.rig.daemon.client;
                let bid = &lr.fixture.backup.id;
                lr.seed_snapshot();
                fakes.notif.clear();

                // Exclusive lock: `restic check --read-data` frozen with SIGSTOP while it holds it.
                let mut cmd = lr.restic_cmd();
                cmd.args(["check", "--read-data"]);
                let mut check = hold_repo_lock(cmd, &lr.fixture.repo_dir);
                send_signal(check.id(), "STOP");
                assert!(
                    check.try_wait().expect("try_wait").is_none(),
                    "{}: lock holder must still be alive",
                    variant.label
                );
                let backups_before = lr.rig.wrapper.of('E', "backup").len();

                // First attempt at the 12:00 slot.
                lr.rig.clock.set(SLOT_1);
                let rs1 = wait_for_backoff_attempt(
                    &lr.rig.daemon.state_dir,
                    bid,
                    1,
                    Duration::from_secs(15),
                );
                let state = client.get_state().expect("GetState");
                // (a) `ausstehend` with the backoff reason, the backup ended with Exit 11.
                assert_eq!(
                    backup_summary(&state, bid)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str),
                    Some("backoff"),
                    "{}: (a)",
                    variant.label
                );
                let exits: Vec<String> = lr
                    .rig
                    .wrapper
                    .of('E', "backup")
                    .into_iter()
                    .skip(backups_before)
                    .map(|e| e.detail)
                    .collect();
                assert_eq!(
                    exits,
                    vec!["11".to_string()],
                    "{}: (a) backup Exit 11",
                    variant.label
                );
                // (b) retry after 5 min measured from the end of the attempt (clock 12:00:05).
                assert_eq!(
                    rs1.backoff_until,
                    Some(datetime!(2026-12-01 11:05:05 UTC)),
                    "{}: (b) first retry +5 min",
                    variant.label
                );

                lr.rig.clock.set(datetime!(2026-12-01 11:05:05 UTC));
                let rs2 = wait_for_backoff_attempt(
                    &lr.rig.daemon.state_dir,
                    bid,
                    2,
                    Duration::from_secs(15),
                );
                assert_eq!(
                    rs2.backoff_until,
                    Some(datetime!(2026-12-01 11:20:05 UTC)),
                    "{}: (b) second retry +15 min",
                    variant.label
                );

                lr.rig.clock.set(datetime!(2026-12-01 11:20:05 UTC));
                let rs3 = wait_for_backoff_attempt(
                    &lr.rig.daemon.state_dir,
                    bid,
                    3,
                    Duration::from_secs(15),
                );
                assert_eq!(
                    rs3.backoff_until,
                    Some(datetime!(2026-12-01 12:20:05 UTC)),
                    "{}: (b) third retry +60 min",
                    variant.label
                );

                lr.rig.clock.set(datetime!(2026-12-01 12:20:05 UTC));
                let rs4 = wait_for_backoff_attempt(
                    &lr.rig.daemon.state_dir,
                    bid,
                    4,
                    Duration::from_secs(15),
                );
                assert_eq!(
                    rs4.backoff_until, None,
                    "{}: (b) retries exhausted after 5/15/60",
                    variant.label
                );
                let exit_codes: Vec<String> = lr
                    .rig
                    .wrapper
                    .of('E', "backup")
                    .into_iter()
                    .skip(backups_before)
                    .map(|e| e.detail)
                    .collect();
                assert_eq!(
                    exit_codes,
                    vec!["11"; 4],
                    "{}: (b) one initial attempt plus three retries, all Exit 11",
                    variant.label
                );

                // (c) no immediate failure notification during the whole series.
                lr.rig.clock.wait_ticks(2);
                assert_eq!(
                    notifications_for(&fakes.notif, "BackupFailed").len(),
                    0,
                    "{}: (c) no BackupFailed notification: {:?}",
                    variant.label,
                    fakes.notif.snapshot()
                );
                drop(check);
                lr.rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-04-5 (negative): wrong repository password -> Exit 12 -> (a) `Fehler`, (b) immediate
/// notification, (c) no retry.
#[test]
fn ac_m3_04_5_wrong_password_exit_12_is_permanent_error_without_retry() {
    run_isolated_test(
        "ac_m3_04_5_wrong_password_exit_12_is_permanent_error_without_retry",
        "KESTIC_M3_04_5_INNER",
        |root| {
            let fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let lr = start_lock_rig(root, &variant, "M3E5", 1);
                let client = &lr.rig.daemon.client;
                let bid = &lr.fixture.backup.id;
                isolated_secret_store()
                    .set_secret(
                        &lr.fixture.dest.id,
                        &SecretKind::Repo,
                        &SecretValue::from_str_secret(strong_password()),
                    )
                    .expect("overwrite stored password");
                fakes.notif.clear();

                lr.rig.clock.set(SLOT_1);
                let state = wait_for_state(client, Duration::from_secs(20), "Exit 12", |s| {
                    backup_summary(s, bid).has_error
                });
                // (a) `Fehler` with Exit 12.
                let last = backup_summary(&state, bid)
                    .last_run
                    .clone()
                    .expect("last run");
                assert_eq!(last.status(), RunStatus::Error, "{}: (a)", variant.label);
                assert_eq!(last.exit_code(), Some(12), "{}: (a)", variant.label);
                assert!(
                    dest_summary(&state, &lr.fixture.dest.id).password_rejected,
                    "{}: (a) password marked as rejected",
                    variant.label
                );
                // (b) immediate notification.
                let failed =
                    wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(5));
                assert_eq!(
                    failed.len(),
                    1,
                    "{}: (b) exactly one BackupFailed",
                    variant.label
                );

                // (c) no retry: jump past every backoff window (5/15/60 min) without a new slot.
                lr.rig.clock.set(datetime!(2026-12-01 12:30:00 UTC));
                lr.rig.clock.wait_ticks(2);
                assert_eq!(
                    lr.rig.wrapper.of('S', "backup").len(),
                    1,
                    "{}: (c) backup was never retried",
                    variant.label
                );
                let rs = runtime_state(&lr.rig.daemon.state_dir, bid);
                assert_eq!(
                    rs.backoff_attempt, 0,
                    "{}: (c) no backoff scheduled",
                    variant.label
                );
                assert_eq!(rs.backoff_until, None, "{}: (c)", variant.label);
                lr.rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-04-8: a running `restic backup --stdin` holds a non-exclusive lock ->
/// (a) `backup` Exit 0, (b) `forget` Exit 11, (c) run `Warnung` with "forget offen", (d) no backoff.
#[test]
fn ac_m3_04_8_forget_exit_11_under_non_exclusive_lock_is_warning_without_backoff() {
    run_isolated_test(
        "ac_m3_04_8_forget_exit_11_under_non_exclusive_lock_is_warning_without_backoff",
        "KESTIC_M3_04_8_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let lr = start_lock_rig(root, &variant, "M3E8", 1);
                let client = &lr.rig.daemon.client;
                let bid = &lr.fixture.backup.id;
                // Keeping only the last snapshot gives the retention one to remove, so it calls
                // `forget <id>`, which needs the exclusive lock.
                let mut backup = lr.fixture.backup.clone();
                backup.retention = RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                };
                client
                    .update_backup_now(&backup)
                    .expect("keep the last snapshot");
                lr.seed_snapshot();
                let backups_before = lr.rig.wrapper.of('E', "backup").len();
                let forgets_before = lr.rig.wrapper.of('E', "forget").len();

                let mut cmd = lr.restic_cmd();
                cmd.args(["backup", "--stdin", "--stdin-filename", "hold.txt"]);
                let mut holder = hold_repo_lock(cmd, &lr.fixture.repo_dir);
                std::thread::sleep(Duration::from_millis(30));

                client
                    .start_backup(&lr.fixture.backup_id_str)
                    .expect("start under non-exclusive lock");
                let state = wait_for_state(client, Duration::from_secs(30), "Warning", |s| {
                    backup_summary(s, bid)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Warning)
                });
                let backup_exits: Vec<String> = lr
                    .rig
                    .wrapper
                    .of('E', "backup")
                    .into_iter()
                    .skip(backups_before)
                    .map(|e| e.detail)
                    .collect();
                let forget_exits: Vec<String> = lr
                    .rig
                    .wrapper
                    .of('E', "forget")
                    .into_iter()
                    .skip(forgets_before)
                    .map(|e| e.detail)
                    .collect();
                assert_eq!(
                    backup_exits,
                    vec!["0".to_string()],
                    "{}: (a)",
                    variant.label
                );
                assert_eq!(
                    forget_exits,
                    vec!["0".to_string(), "11".to_string()],
                    "{}: (b) the plan runs without lock, the removal hits exit 11",
                    variant.label
                );
                let summary = backup_summary(&state, bid);
                assert!(
                    summary.pending_forget,
                    "{}: (c) forget is marked open",
                    variant.label
                );
                let message = summary
                    .last_run
                    .as_ref()
                    .and_then(|r| r.summary_message())
                    .unwrap_or_default();
                assert!(
                    message.contains("retention runs later"),
                    "{}: (c) warning says the retention (forget) is still open: {message:?}",
                    variant.label
                );
                let rs = runtime_state(&lr.rig.daemon.state_dir, bid);
                assert_eq!(
                    rs.backoff_attempt, 0,
                    "{}: (d) no backoff attempt",
                    variant.label
                );
                assert_eq!(rs.backoff_until, None, "{}: (d) no backoff", variant.label);
                assert_eq!(
                    summary.pending_primary_code, None,
                    "{}: (d) not pending after the warning",
                    variant.label
                );
                assert_eq!(
                    dest_summary(&state, &lr.fixture.dest.id).stale_lock_count,
                    0,
                    "{}: live lock is not stale",
                    variant.label
                );

                if let Some(mut stdin) = holder.stdin.take() {
                    let _ = stdin.write_all(b"done");
                }
                drop(holder);
                lr.rig.daemon.stop();
            }
        },
    );
}

/// Starts a manual run and waits for a *new* run that ends `Ok`.
fn manual_run_ok(rig: &DaemonRig, fixture: &LocalBackupFixture) {
    let bid = &fixture.backup.id;
    let previous = backup_summary(&rig.daemon.client.get_state().expect("GetState"), bid)
        .last_run
        .as_ref()
        .map(|r| r.id().clone());
    rig.daemon
        .client
        .start_backup(&fixture.backup_id_str)
        .expect("manual run");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "manual Ok",
        |s| {
            let b = backup_summary(s, bid);
            b.active_run.is_none()
                && b.last_run.as_ref().is_some_and(|r| {
                    r.status() == RunStatus::Ok && Some(r.id()) != previous.as_ref()
                })
        },
    );
}

fn check_cmd(rig: &DaemonRig, fixture: &LocalBackupFixture, extra: &[&str]) -> Command {
    let mut cmd = restic_repo_cmd(
        &rig.variant.bin,
        &fixture.repo_dir,
        &fixture.password,
        &Path::new(&std::env::var("KESTIC_TEST_ROOT").expect("root")).join("restic-cache"),
    );
    cmd.args(extra);
    cmd
}

/// AC-M3-06-1 (FR-19): a stale lock of the own host (SIGKILL of an exclusive `restic check`)
/// (a) makes `backup` end with Exit 11, (b) is recognised and `unlock` is offered, (c) the run
/// proceeds after unlocking; (d) a SIGTERMed check leaves no lock and triggers no offer.
#[test]
fn ac_m3_06_1_stale_own_host_lock_is_recognised_and_unlock_offered() {
    run_isolated_test(
        "ac_m3_06_1_stale_own_host_lock_is_recognised_and_unlock_offered",
        "KESTIC_M3_06_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_all(VersionDependent::ExitCodes) {
                let lr = start_lock_rig(root, &variant, "M3L1", 16);
                let (rig, fx) = (lr.rig, lr.fixture);
                let client = &rig.daemon.client;
                let bid = &fx.backup.id;
                let dest_id = &fx.dest.id;
                let locks = fx.repo_dir.join("locks");
                manual_run_ok(&rig, &fx);

                // (d) SIGTERM: restic releases its exclusive lock, no stale lock, no offer.
                let mut term = hold_repo_lock(
                    check_cmd(&rig, &fx, &["check", "--read-data"]),
                    &fx.repo_dir,
                );
                send_signal(term.id(), "TERM");
                term.wait().expect("check ends after SIGTERM");
                assert!(
                    find_lock_file(&locks).is_none(),
                    "{}: (d) SIGTERM leaves no lock behind",
                    variant.label
                );
                manual_run_ok(&rig, &fx);
                let after_term = client.get_state().expect("GetState");
                assert_eq!(
                    dest_summary(&after_term, dest_id).stale_lock_count,
                    0,
                    "{}: (d) no unlock offer after SIGTERM",
                    variant.label
                );

                // SIGKILL of an exclusive check leaves a stale lock of this host.
                let mut killed = hold_repo_lock(
                    check_cmd(&rig, &fx, &["check", "--read-data"]),
                    &fx.repo_dir,
                );
                killed.kill().expect("SIGKILL check");
                killed.wait().expect("reap check");
                assert!(
                    find_lock_file(&locks).is_some(),
                    "{}: stale exclusive lock remains",
                    variant.label
                );

                // Scheduled run at 12:00 hits the lock.
                let exits_before = rig.wrapper.of('E', "backup").len();
                rig.clock.set(SLOT_1);
                let state =
                    wait_for_state(client, Duration::from_secs(20), "stale lock offered", |s| {
                        dest_summary(s, dest_id).has_stale_lock
                    });
                let exits: Vec<String> = rig
                    .wrapper
                    .of('E', "backup")
                    .into_iter()
                    .skip(exits_before)
                    .map(|e| e.detail)
                    .collect();
                assert_eq!(
                    exits,
                    vec!["11".to_string()],
                    "{}: (a) backup Exit 11",
                    variant.label
                );
                assert!(
                    dest_summary(&state, dest_id).stale_lock_count >= 1,
                    "{}: (b) stale lock recognised, unlock offered",
                    variant.label
                );

                // (c) unlock, then the run succeeds.
                let removed = client
                    .unlock_destination(dest_id.as_str())
                    .expect("UnlockDestination");
                assert!(removed >= 1, "{}: (c) a lock was removed", variant.label);
                rig.clock.set(datetime!(2026-12-01 11:05:05 UTC));
                wait_for_state(client, Duration::from_secs(20), "run after unlock", |s| {
                    let b = backup_summary(s, bid);
                    b.pending_primary_code.is_none()
                        && b.last_run.as_ref().is_some_and(|r| {
                            r.status() == RunStatus::Ok
                                && r.started_at() >= datetime!(2026-12-01 11:05:05 UTC)
                        })
                });
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-06-2 (FR-19, negative): the lock of a running backup (other process alive) is not
/// stale: (a) no unlock offer and an explicit `UnlockDestination` is refused.
#[test]
fn ac_m3_06_2_lock_of_running_backup_is_not_stale_and_not_unlocked() {
    run_isolated_test(
        "ac_m3_06_2_lock_of_running_backup_is_not_stale_and_not_unlocked",
        "KESTIC_M3_06_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let lr = start_lock_rig(root, &variant, "M3L2", 16);
                let (rig, fx) = (lr.rig, lr.fixture);
                let client = &rig.daemon.client;
                let dest_id = &fx.dest.id;
                // Keeping only the last snapshot gives the retention one to remove, so its
                // `forget <id>` needs the exclusive lock the foreign backup holds.
                let mut backup = fx.backup.clone();
                backup.retention = RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                };
                client
                    .update_backup_now(&backup)
                    .expect("keep the last snapshot");
                manual_run_ok(&rig, &fx);

                let cmd = check_cmd(
                    &rig,
                    &fx,
                    &["backup", "--stdin", "--stdin-filename", "hold.txt"],
                );
                let mut holder = hold_repo_lock(cmd, &fx.repo_dir);
                std::thread::sleep(Duration::from_millis(30));
                client
                    .start_backup(&fx.backup_id_str)
                    .expect("run under the foreign backup lock");
                let state = wait_for_state(client, Duration::from_secs(30), "warning", |s| {
                    backup_summary(s, &fx.backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Warning)
                });
                assert!(
                    !dest_summary(&state, dest_id).has_stale_lock,
                    "{}: (a) live lock is not offered for unlock",
                    variant.label
                );
                assert_eq!(
                    dest_summary(&state, dest_id).stale_lock_count,
                    0,
                    "{}: (a)",
                    variant.label
                );
                let err = client
                    .unlock_destination(dest_id.as_str())
                    .expect_err("unlock of a live lock must be refused");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.LockInUse");
                assert!(
                    find_lock_file(&fx.repo_dir.join("locks")).is_some(),
                    "{}: (a) live lock untouched",
                    variant.label
                );
                if let Some(mut stdin) = holder.stdin.take() {
                    let _ = stdin.write_all(b"done");
                }
                holder.wait().expect("foreign backup finishes");
                rig.daemon.stop();
            }
        },
    );
}

#[test]
fn m3_maintenance_backoff_prevents_spin_and_notification_flood() {
    run_isolated_test(
        "m3_maintenance_backoff_prevents_spin_and_notification_flood",
        "KESTIC_M3_REG_MAINT_INNER",
        |root| {
            let fakes = StdFakes::start();

            // Sunday 2026-12-06 11:59:55 CET = 10:59:55 UTC
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegMaint",
                datetime!(2026-12-06 10:59:55 UTC),
                |_| {},
            );
            rig.wrapper.fail(
                "prune",
                11,
                r#"{"message_type":"exit_error","code":11,"message":"Fatal: repository locked for test"}"#,
            );
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            let fx = rig.add_backup("ManualBk", |b| {
                b.schedule = kestic_core::model::Schedule::ManualOnly;
            });
            client.start_backup(&fx.backup_id_str).expect("seed snap");
            wait_for_state(client, Duration::from_secs(15), "seed snap ok", |s| {
                backup_summary(s, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            });

            // Trigger Sunday 12:00 CET maintenance slot -> fails attempt 1, enters 5m backoff.
            fakes.notif.clear();
            clock.set(datetime!(2026-12-06 11:00:05 UTC));
            wait_for_state(
                client,
                Duration::from_secs(15),
                "maintenance failure 1",
                |s| {
                    dest_summary(s, &fx.dest.id)
                        .last_maintenance_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                },
            );

            // More than one scheduler tick: must NOT re-trigger every second!
            clock.wait_ticks(2);
            let maint_runs_after_1 = RunHistory::open(&state_dir)
                .expect("open history")
                .list_runs()
                .expect("list runs")
                .into_iter()
                .filter(|r| r.kind() == RunKind::Maintenance)
                .count();
            assert_eq!(
                maint_runs_after_1, 1,
                "failed maintenance must NOT spin every second"
            );
            let maint_notifs: Vec<_> = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("MaintenanceFailed"))
                .collect();
            assert_eq!(
                maint_notifs.len(),
                1,
                "failed maintenance must emit exactly 1 notification before backoff"
            );

            // +5m -> attempt 2 fails, still only 1 notification!
            clock.advance(Duration::from_mins(5));
            wait_for_value(
                Duration::from_secs(15),
                "2 finished Error maintenance runs at +5m (finished, running)",
                || {
                    let finished_count = RunHistory::open(&state_dir)
                        .expect("open history")
                        .list_runs()
                        .expect("list runs")
                        .into_iter()
                        .filter(|r| {
                            r.kind() == RunKind::Maintenance && r.status() == RunStatus::Error
                        })
                        .count();
                    let state_now = client.get_state().expect("GetState");
                    (
                        finished_count,
                        dest_summary(&state_now, &fx.dest.id).maintenance_running,
                    )
                },
                |&(finished, running)| finished == 2 && !running,
            );
            let maint_notifs_after_2 = fakes
                .notif
                .snapshot()
                .into_iter()
                .filter(|n| n.event_id.as_deref() == Some("MaintenanceFailed"))
                .count();
            assert_eq!(
                maint_notifs_after_2, 1,
                "scheduled maintenance retries must not spam MaintenanceFailed notifications"
            );

            // Clear failure marker, jump to next Sunday 12:00:05 CET -> backoff resets & maintenance succeeds!
            rig.wrapper.clear_fail("prune");
            clock.set(datetime!(2026-12-13 11:00:05 UTC));
            let ok_state = wait_for_state(
                client,
                Duration::from_secs(15),
                "maintenance recovery ok",
                |s| {
                    let ds = dest_summary(s, &fx.dest.id);
                    ds.last_prune_at_unix.is_some()
                        && ds
                            .last_maintenance_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            assert!(!dest_summary(&ok_state, &fx.dest.id).has_problem);

            rig.daemon.stop();
        },
    );
}

#[test]
fn m3_network_switch_clears_network_backoff_but_preserves_lock_backoff() {
    run_isolated_test(
        "m3_network_switch_clears_network_backoff_but_preserves_lock_backoff",
        "KESTIC_M3_REG_NET_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                known_networks: &["Heim", "Cafe"],
                ..FakeSetup::default()
            });

            let rest_data = root.join("rest-data");
            let mut rest = RestServerGuard::start_no_auth(&rest_data);
            let rest_port = rest.port;
            let rest_url = rest.url.clone();

            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegNet",
                datetime!(2026-12-01 10:59:55 UTC),
                |_| {},
            );
            let restic_bin = rig.variant.bin.clone();
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;
            let restic_cache = root.join("restic-cache");

            let rest_dest = Destination::new(
                "RestNetDest",
                DestinationKind::Rest {
                    url: rest_url,
                    username: None,
                },
            )
            .expect("rest dest");
            connect_rest_repo(client, &restic_bin, &rest, &rest_dest);
            let rest_id = rig.add_backup_to(&rest_dest, "RestNetBk", |_| {}).id;
            let local = rig.add_backup("LocalLockBk", |_| {});
            let local_repo = local.repo_dir.clone();
            let local_id = local.backup.id.clone();

            // Create exclusive stale lock on local_repo and stop REST server.
            rest.stop();
            let mut excl_child = KillOnDrop::spawn(
                Command::new(&restic_bin)
                    .args(["-r", &local_repo.to_string_lossy(), "check", "--read-data"])
                    .env("RESTIC_PASSWORD", &local.password)
                    .env("RESTIC_CACHE_DIR", &restic_cache),
                "restic check",
            );
            let locks_dir = local_repo.join("locks");
            // A lock file with content: restic has written the whole exclusive lock.
            wait_until_within(Duration::from_secs(10), "exclusive lock", || {
                find_lock_file(&locks_dir).is_some()
            });
            excl_child.kill().expect("kill restic check");
            let _ = excl_child.wait();

            // Trigger 12:00:05 CET -> RestNetBk enters Network backoff, LocalLockBk enters Lock backoff.
            clock.set(SLOT_1);
            wait_for_state(client, Duration::from_secs(15), "both in backoff", |s| {
                backup_summary(s, &rest_id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("destination_unreachable")
                    && backup_summary(s, &local_id)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("backoff")
            });

            // Restart rest-server and switch active WiFi Heim -> Cafe (network still online = true!).
            let _rest_restarted = RestServerGuard::start_on_port(&rest_data, rest_port, None);
            fakes.nm.update(true, false, Some("Cafe"));

            // RestNetBk must clear BackoffKind::Network and succeed immediately.
            wait_for_state(
                client,
                Duration::from_secs(15),
                "RestNetBk recovered",
                |s| {
                    backup_summary(s, &rest_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            // More than one scheduler tick: LocalLockBk keeps its Lock backoff (does NOT re-run!).
            clock.wait_ticks(2);
            let local_runs: Vec<_> = RunHistory::open(&state_dir)
                .expect("open history")
                .list_runs()
                .expect("list runs")
                .into_iter()
                .filter(|r| r.backup_id() == Some(&local_id))
                .collect();
            assert_eq!(
                local_runs.len(),
                1,
                "network switch must NOT clear Lock backoff on LocalLockBk"
            );
            let s_after = client.get_state().expect("GetState after net switch");
            assert_eq!(
                backup_summary(&s_after, &local_id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str),
                Some("backoff")
            );

            rig.daemon.stop();
        },
    );
}

#[test]
fn m3_mid_run_network_drop_is_pending_not_permanent_error() {
    run_isolated_test(
        "m3_mid_run_network_drop_is_pending_not_permanent_error",
        "KESTIC_M3_REG_DROP_INNER",
        |root| {
            let fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegDrop",
                datetime!(2026-12-01 10:59:55 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            rig.wrapper
                .fail("backup", 1, "Fatal: connection reset by peer");
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            let bid = rig.add_backup("DropBk", |_| {}).backup.id;

            fakes.notif.clear();
            clock.set(SLOT_1);
            let pending_state = wait_for_state(
                client,
                Duration::from_secs(15),
                "mid-run drop pending",
                |s| {
                    backup_summary(s, &bid)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("destination_unreachable")
                },
            );
            let bs = backup_summary(&pending_state, &bid);
            assert!(
                !bs.has_error,
                "mid-run network drop must NOT set permanent has_error"
            );
            let hist_runs = RunHistory::open(&state_dir)
                .expect("open history")
                .list_runs()
                .expect("list runs");
            assert_eq!(hist_runs.len(), 1);
            assert_eq!(hist_runs[0].status(), RunStatus::Pending);
            assert_eq!(
                hist_runs[0].pending_reason(),
                Some(PendingReason::DestinationUnreachable)
            );
            assert!(
                fakes
                    .notif
                    .snapshot()
                    .iter()
                    .all(|n| n.event_id.as_deref() != Some("BackupFailed")),
                "mid-run transient drop must not emit BackupFailed"
            );

            // Network returns -> +5m scheduled retry succeeds Ok (not blocked by has_error!).
            rig.wrapper.clear_fail("backup");
            clock.advance(Duration::from_mins(5));
            wait_for_state(client, Duration::from_secs(15), "retry ok", |s| {
                backup_summary(s, &bid)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
                    && !backup_summary(s, &bid).has_error
            });

            rig.daemon.stop();
        },
    );
}

#[test]
fn m3_unlock_refuses_foreign_host_lock() {
    run_isolated_test(
        "m3_unlock_refuses_foreign_host_lock",
        "KESTIC_M3_REG_LOCK_INNER",
        |root| {
            let _sni_conn = start_fake_sni_watcher();
            let real_restic = latest_variant().bin;

            let sub = root.join("locks");
            let repo_dir = sub.join("repo");
            let wrapper = sub.join("restic-lock-wrapper.sh");
            let unlock_marker = sub.join("unlock_was_called");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");

            let local_host = kestic_core::maintenance::current_local_hostname();
            let local_lock_id = "a".repeat(64);
            let foreign_lock_id = "b".repeat(64);

            // Seed repo with real restic first, then point custom wrapper that simulates
            // both a local stale lock AND a foreign-host lock in `list locks` / `cat lock`.
            let clock = Arc::new(FakeClock::new(datetime!(2026-12-01 10:00:00 UTC)));
            let (dest, _password) =
                seed_local_destination(root, &real_restic, "LockDest", &repo_dir);

            write_executable(
                &wrapper,
                &format!(
                    "#!/bin/sh\ncmd=\"$*\"\ncase \"$cmd\" in\n  *\"list locks\"*)\n    printf '{local_lock_id}\\n{foreign_lock_id}\\n'\n    exit 0\n    ;;\n  *\"cat lock {local_lock_id}\"*) \n    printf '{{\"time\":\"2026-12-01T08:00:00Z\",\"exclusive\":true,\"hostname\":\"{local_host}\",\"username\":\"david\",\"pid\":999999}}\\n'\n    exit 0\n    ;;\n  *\"cat lock {foreign_lock_id}\"*) \n    printf '{{\"time\":\"2026-12-01T08:00:00Z\",\"exclusive\":true,\"hostname\":\"foreign-host\",\"username\":\"bob\",\"pid\":12345}}\\n'\n    exit 0\n    ;;\n  *\"unlock\"*)\n    touch \"{}\"\n    exit 0\n    ;;\nesac\nexec \"{}\" \"$@\"\n",
                    unlock_marker.display(),
                    real_restic.display(),
                ),
            );

            let cfg_path = sub.join("cfg").join("kestic").join("config.toml");
            let mut cfg = kestic_core::config::AppConfig::default();
            cfg.destinations.push(dest.clone());
            kestic_core::config::save_config(&cfg_path, &cfg).expect("save config");

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    enable_monitors: false,
                    enable_scheduler: false,
                    ..TestDaemonOpts::new("locks", "net.daester.Kestic.M3RevLock", &wrapper, clock)
                },
            );
            let client = &daemon.client;

            let unlock_err = client
                .unlock_destination(dest.id.as_str())
                .expect_err("UnlockDestination must refuse when foreign lock exists");
            assert_dbus_error_name(&unlock_err, "net.daester.Kestic.Error.LockInUse");
            assert!(
                !unlock_marker.exists(),
                "restic unlock must NEVER be invoked when foreign-host locks are present"
            );

            daemon.stop();
        },
    );
}

fn assert_warning_maint_attempt(
    rig: &DaemonRig,
    fakes: &DesktopFakes,
    dest_id: &kestic_core::model::DestinationId,
    bid: &kestic_core::model::BackupId,
    expected_runs: usize,
    expected_backoff_attempt: u32,
    expect_prune_ok: bool,
) {
    let state_dir = &rig.daemon.state_dir;
    let client = &rig.daemon.client;
    let is_maint = |r: &kestic_core::model::Run| r.kind() == RunKind::Maintenance;
    let is_finished_maint = |r: &kestic_core::model::Run| {
        r.kind() == RunKind::Maintenance && r.status() != RunStatus::Running
    };
    wait_until_within(
        Duration::from_secs(15),
        &format!("maintenance run {expected_runs}"),
        || count_runs(state_dir, is_finished_maint) == expected_runs,
    );
    rig.clock.wait_ticks(3);
    assert_eq!(
        count_runs(state_dir, is_maint),
        expected_runs,
        "run {expected_runs} must not re-run on every tick"
    );
    let s = client.get_state().expect("GetState");
    assert!(
        backup_summary(&s, bid).pending_forget,
        "run {expected_runs}: forget stays open"
    );
    let last = dest_summary(&s, dest_id)
        .last_maintenance_run
        .as_ref()
        .expect("last maintenance run");
    assert_eq!(
        last.status(),
        RunStatus::Warning,
        "run {expected_runs}: expected Warning status"
    );
    let prune_cmd = last
        .commands()
        .iter()
        .find(|c| c.args.iter().any(|a| a == "prune"))
        .expect("attempt must have run prune");
    if expect_prune_ok {
        assert_eq!(prune_cmd.exit_code, 0, "phase 1: prune must succeed");
    } else {
        assert_eq!(
            prune_cmd.exit_code, 1,
            "phase 2: prune must hit append-only refusal"
        );
        assert_eq!(
            last.error_kind(),
            Some(kestic_i18n::codes::ErrorKind::AppendOnly),
            "phase 2: expected ErrorKind::AppendOnly"
        );
    }
    let hist = RunHistory::open(state_dir).expect("open history");
    let ds = hist
        .get_destination_maintenance_state(dest_id)
        .expect("read maintenance state");
    assert_eq!(
        ds.maintenance_backoff_attempt, expected_backoff_attempt,
        "run {expected_runs}: unexpected maintenance_backoff_attempt"
    );
    assert!(
        ds.maintenance_backoff_until.is_some(),
        "run {expected_runs}: maintenance_backoff_until must be set"
    );
    assert!(
        notifications_for(&fakes.notif, "MaintenanceFailed").is_empty(),
        "run {expected_runs}: Warning run must not emit MaintenanceFailed"
    );
}

/// A scheduled maintenance whose `forget` fails ends `Warning`, keeps `pending_forget`, emits no
/// `MaintenanceFailed` alert, and records backoff:
/// - Phase 1: forget-only fails (`prune` succeeds) -> `Warning`, backoff attempt 1 recorded, no
///   extra run after `prune` already satisfied the Sunday slot.
/// - Phase 2: next Sunday, `forget` fails + `prune` returns `AppendOnly` -> still `Warning` with
///   `prune_due` open -> full `5 -> 15 -> 60 min` backoff across 3 attempts before recovery.
#[test]
fn m3_failed_maintenance_with_open_forget_enters_backoff() {
    run_isolated_test(
        "m3_failed_maintenance_with_open_forget_enters_backoff",
        "KESTIC_M3_REG_FORGET_INNER",
        |root| {
            let fakes = DesktopFakes::start();
            // Tuesday 2026-12-01 11:00 CET: no prune/check slot is due (defaults: Sunday 12:00).
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegForget",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            let fx = rig.add_backup("ForgetBk", |b| {
                b.schedule = kestic_core::model::Schedule::ManualOnly;
            });
            let dest = fx.dest.clone();
            let bid = fx.backup.id;

            rig.wrapper
                .fail("forget", 1, "Fatal: forget failed for test");
            client.start_backup(bid.as_str()).expect("start backup");
            wait_for_state(
                client,
                Duration::from_secs(20),
                "backup warning + pending forget",
                |s| {
                    let bs = backup_summary(s, &bid);
                    bs.pending_forget
                        && bs
                            .last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Warning)
                },
            );

            let is_maint = |r: &kestic_core::model::Run| r.kind() == RunKind::Maintenance;

            // FR-05: the open forget alone does not start a maintenance run before the slot.
            clock.wait_ticks(3);
            assert_eq!(count_runs(&state_dir, is_maint), 0);

            // Phase 1 (Sunday 2026-12-06 12:00 CET): ONLY forget fails (prune succeeds).
            clock.set(datetime!(2026-12-06 11:00:05 UTC));
            assert_warning_maint_attempt(&rig, &fakes, &dest.id, &bid, 1, 1, true);
            clock.advance(Duration::from_mins(6));
            clock.wait_ticks(3);
            assert_eq!(
                count_runs(&state_dir, is_maint),
                1,
                "open forget alone must not re-run once prune succeeded"
            );

            // Phase 2 (next Sunday 2026-12-13): forget fails + prune returns AppendOnly (still
            // Warning with prune_due open) -> drives full 5 -> 15 -> 60 min backoff.
            rig.wrapper.fail(
                "prune",
                1,
                "Fatal: server returned 403 Forbidden: append-only mode",
            );
            clock.set(datetime!(2026-12-13 11:00:05 UTC));
            assert_warning_maint_attempt(&rig, &fakes, &dest.id, &bid, 2, 1, false);

            for (run_no, attempt, wait_mins) in [(3usize, 2u32, 5u64), (4, 3, 15)] {
                clock.advance(Duration::from_mins(wait_mins - 1));
                clock.wait_ticks(3);
                assert_eq!(
                    count_runs(&state_dir, is_maint),
                    run_no - 1,
                    "phase 2 attempt {attempt} must not fire before +{wait_mins} min"
                );
                clock.advance(Duration::from_secs(62));
                assert_warning_maint_attempt(&rig, &fakes, &dest.id, &bid, run_no, attempt, false);
            }

            clock.advance(Duration::from_mins(59));
            clock.wait_ticks(3);
            assert_eq!(
                count_runs(&state_dir, is_maint),
                4,
                "recovery attempt must not fire before +60 min"
            );

            rig.wrapper.clear_fail("forget");
            rig.wrapper.clear_fail("prune");
            clock.advance(Duration::from_secs(62));
            let ok_state = wait_for_state(
                client,
                Duration::from_secs(20),
                "maintenance recovers",
                |s| {
                    !backup_summary(s, &bid).pending_forget
                        && dest_summary(s, &dest.id)
                            .last_maintenance_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            assert_eq!(dest_summary(&ok_state, &dest.id).pending_forget_count, 0);
            assert_eq!(count_runs(&state_dir, is_maint), 5);

            rig.daemon.stop();
        },
    );
}

#[test]
fn m3_manual_transient_error_does_not_block_schedule() {
    let misclassified = classify_exit(
        1,
        Some("Fatal: unable to read exclude file /tmp/x: file does not exist"),
        vec![],
        "",
    );
    assert_eq!(
        misclassified.kind,
        ResticFailureKind::GenericFailure,
        "`does not exist` must not be classified as destination unreachable"
    );

    run_isolated_test(
        "m3_manual_transient_error_does_not_block_schedule",
        "KESTIC_M3_REG_TRANSIENT_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegTransient",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let clock = &rig.clock;
            let bid = rig.add_backup("TransBk", |_| {}).backup.id;

            rig.wrapper
                .fail("backup", 1, "Fatal: connection reset by peer");
            client.start_backup(bid.as_str()).expect("start manual");
            wait_for_state(client, Duration::from_secs(15), "manual error", |s| {
                backup_summary(s, &bid)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Error)
            });

            rig.wrapper.clear_fail("backup");
            clock.set(SLOT_1);
            let ok_state = wait_for_state(
                client,
                Duration::from_secs(20),
                "scheduled run after transient manual error",
                |s| {
                    backup_summary(s, &bid)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            assert!(!backup_summary(&ok_state, &bid).has_error);

            rig.daemon.stop();
        },
    );
}

/// A scheduled run that fails
/// with a non-transient, non-permanent error (Exit 1 «disk full») is alerted but blocks nothing:
/// (a) the same slot does not restart, (b) the next regular slot runs (no schedule block).
#[test]
fn m3_acceptance_disk_full_error_does_not_block_next_slot() {
    assert!(
        !classify_exit(
            1,
            Some("Fatal: unable to save snapshot: write /tmp/pack: no space left on device"),
            vec![],
            "",
        )
        .kind
        .is_permanent(),
        "disk full is no permanent error"
    );

    run_isolated_test(
        "m3_acceptance_disk_full_error_does_not_block_next_slot",
        "KESTIC_M3_ACC_DISKFULL_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M3RegDiskFull",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let state_dir = rig.daemon.state_dir.clone();
            let client = &rig.daemon.client;
            let clock = &rig.clock;
            let bid = rig.add_backup("FullBk", |_| {}).backup.id;

            rig.wrapper.fail(
                "backup",
                1,
                "Fatal: unable to save snapshot: write /tmp/pack: no space left on device",
            );
            clock.set(SLOT_1);
            wait_for_state(client, Duration::from_secs(20), "scheduled error", |s| {
                backup_summary(s, &bid)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Error)
            });

            rig.wrapper.clear_fail("backup");
            clock.set(datetime!(2026-12-01 11:30:00 UTC));
            clock.wait_ticks(3);
            assert_eq!(
                count_runs(&state_dir, |r| r.backup_id() == Some(&bid)),
                1,
                "(a) the failed slot must not restart before the next regular slot"
            );

            clock.set(datetime!(2026-12-02 11:00:05 UTC));
            wait_for_state(
                client,
                Duration::from_secs(20),
                "(b) next regular slot runs",
                |s| {
                    backup_summary(s, &bid)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            rig.daemon.stop();
        },
    );
}
