// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M4-S05 concurrency, queueing, cancellation, sleep/wake, priority, password redaction,
//! destination locking, partial failure, and `AC-M7-496-3` target directory tests against real
//! restic with temp repositories.

use crate::common::fakes::{
    FakeLogindHandle, FakePortalInhibitHandle, StdFakes, wait_for_notifications,
};
use crate::common::fixtures::{big_page, set_daemon_language, small_tree};
use crate::common::isolation::{
    isolated_secret_store, latest_variant, restic_variants_latest, run_isolated_test,
};
use crate::common::restore_fixture::{
    RestoreFixture, SUNDAY_PRUNE, for_each_variant, log_position, new_folder, real_restores,
    scheduled_fixture, set_mode, wait_for_held_version,
};
use crate::common::state_wait::{
    UpdateNow, assert_dbus_error_name, backup_summary, dest_summary, wait_for_state,
};
use kestic_core::model::{RunKind, RunStatus};
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError, RestoreOverwrite};
use kestic_i18n::codes::PendingReasonCode;
use kestic_test_support::tools::find_lock_file;
use kestic_test_support::wait::wait_for_value;
use std::fs;
use std::time::Duration;

/// AC-M4-05-9: with a backup running on the destination, held right after its real restic took
/// its repository lock, a restore (a) runs right away beside it (non-exclusive lock): it is
/// `Running` as soon as `StartRestore` returns, its restic runs and ends `ok` while the backup
/// still holds its lock, and (b) it is a run of the kind `Restore`.
#[test]
fn ac_m4_05_9_restore_runs_beside_a_running_backup() {
    run_isolated_test(
        "ac_m4_05_9_restore_runs_beside_a_running_backup",
        "KESTIC_AC_M4_05_9_INNER",
        |root| {
            for_each_variant(root, "M4R9", small_tree, |fx, v| {
                let client = &fx.rig.daemon.client;
                let locks = fx.repo.join("locks");
                fx.rig.wrapper.hold_with_lock("backup", &locks);
                client
                    .start_backup(fx.backup.id.as_str())
                    .expect("StartBackup");
                fx.rig
                    .wrapper
                    .wait_for('L', "backup", 1, std::time::Duration::from_secs(30));
                let backup_lock = find_lock_file(&locks);
                assert!(
                    backup_lock.is_some(),
                    "{}: the backup holds its repository lock",
                    v.label
                );
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        new_folder(&fx.new_dir("beside-backup")),
                        RestoreOverwrite::Never,
                        None,
                    )
                    .expect("StartRestore");
                let started = client.get_run_detail(&run_id).expect("GetRunDetail");
                assert_ne!(
                    started.run.status(),
                    RunStatus::Pending,
                    "(a) {}: the restore does not wait: {started:?}",
                    v.label
                );
                let detail = fx.wait_run(&run_id);
                assert_eq!(
                    detail.run.status(),
                    RunStatus::Ok,
                    "(a) {}: {detail:?}",
                    v.label
                );
                let restores = fx.rig.wrapper.of('E', "restore");
                assert_eq!(
                    restores.iter().map(|e| e.detail.trim()).collect::<Vec<_>>(),
                    vec!["0"],
                    "(a) {}: one restic restore, ended with exit 0 despite the backup's lock",
                    v.label
                );
                assert!(
                    fx.rig.wrapper.of('E', "backup").is_empty(),
                    "(a) {}: the backup still runs while the restore ended",
                    v.label
                );
                assert!(
                    backup_lock.as_ref().is_some_and(|l| l.exists()),
                    "(a) {}: the backup's lock is still there after the restore",
                    v.label
                );
                assert!(
                    matches!(detail.run.kind(), RunKind::Restore { .. }),
                    "(b) {}: {:?}",
                    v.label,
                    detail.run.kind()
                );
                fx.rig.wrapper.release("backup");
                fx.rig
                    .wrapper
                    .wait_for('E', "backup", 1, std::time::Duration::from_secs(30));
            });
        },
    );
}

/// AC-M4-05-10: with maintenance (`prune`) running on the destination, a restore (a) is
/// `ausstehend` with the reason «queue» and (b) starts only after the maintenance.
#[test]
fn ac_m4_05_10_restore_waits_for_running_maintenance() {
    run_isolated_test(
        "ac_m4_05_10_restore_waits_for_running_maintenance",
        "KESTIC_AC_M4_05_10_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let fx = scheduled_fixture(root, &variant, "M4R10");
                let v = &variant;
                fx.rig.wrapper.hold("prune");
                fx.rig.clock.set(SUNDAY_PRUNE);
                fx.rig
                    .wrapper
                    .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        new_folder(&fx.new_dir("after-maintenance")),
                        RestoreOverwrite::Never,
                        None,
                    )
                    .expect("StartRestore");
                let _initial_waiting = wait_for_value(
                    Duration::from_secs(15),
                    "restore queued behind maintenance",
                    || {
                        fx.rig
                            .daemon
                            .client
                            .get_run_detail(&run_id)
                            .expect("detail")
                    },
                    |d| d.run.status() == RunStatus::Pending,
                );
                // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async worker dispatch.
                fx.rig.clock.wait_ticks(25);
                let waiting = fx
                    .rig
                    .daemon
                    .client
                    .get_run_detail(&run_id)
                    .expect("detail after quiet window");
                assert_eq!(waiting.run.status(), RunStatus::Pending, "(a) {}", v.label);
                assert_eq!(
                    waiting.run.pending_reason(),
                    Some(kestic_core::model::PendingReason::Queued),
                    "(a) {}",
                    v.label
                );
                assert!(
                    fx.restore_calls().is_empty(),
                    "(b) {}: no restore while maintenance runs",
                    v.label
                );
                fx.rig.wrapper.release("prune");
                let detail = fx.wait_run(&run_id);
                assert_eq!(
                    detail.run.status(),
                    RunStatus::Ok,
                    "(b) {}: {detail:?}",
                    v.label
                );
                let prune_end = log_position(&fx, 'E', "prune").expect("prune ended");
                let restore_start = log_position(&fx, 'S', "restore").expect("restore started");
                assert!(
                    restore_start > prune_end,
                    "(b) {}: restore after maintenance",
                    v.label
                );
                fx.rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-20: with a restore running on the destination, due maintenance (a) is `ausstehend`
/// with the reason «queue», (b) starts only after the restore and (c) no restic call ends with
/// exit 11.
#[test]
fn ac_m4_05_20_maintenance_waits_for_running_restore() {
    run_isolated_test(
        "ac_m4_05_20_maintenance_waits_for_running_restore",
        "KESTIC_AC_M4_05_20_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let fx = scheduled_fixture(root, &variant, "M4R20");
                let v = &variant;
                let locks = fx.repo.join("locks");
                fx.rig.wrapper.hold_with_lock("restore", &locks);
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        new_folder(&fx.new_dir("before-maintenance")),
                        RestoreOverwrite::Never,
                        None,
                    )
                    .expect("StartRestore");
                fx.rig
                    .wrapper
                    .wait_for('L', "restore", 1, std::time::Duration::from_secs(30));
                assert!(
                    find_lock_file(&locks).is_some(),
                    "{}: the restore holds its repository lock",
                    v.label
                );
                fx.rig.clock.set(SUNDAY_PRUNE);
                let state = wait_for_state(
                    &fx.rig.daemon.client,
                    std::time::Duration::from_secs(15),
                    "maintenance waits",
                    |s| {
                        dest_summary(s, &fx.dest.id).maintenance_pending_reason
                            == Some(PendingReasonCode::Queue)
                    },
                );
                assert!(
                    !dest_summary(&state, &fx.dest.id).maintenance_running,
                    "(a) {}: maintenance waits",
                    v.label
                );
                // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async worker dispatch.
                fx.rig.clock.wait_ticks(25);
                assert!(
                    fx.rig.wrapper.of('S', "prune").is_empty(),
                    "(b) {}: no prune while the restore runs",
                    v.label
                );
                fx.rig.wrapper.release("restore");
                assert_eq!(
                    fx.wait_run(&run_id).run.status(),
                    RunStatus::Ok,
                    "{}",
                    v.label
                );
                fx.rig
                    .wrapper
                    .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
                let restore_end = log_position(&fx, 'E', "restore").expect("restore ended");
                let prune_start = log_position(&fx, 'S', "prune").expect("prune started");
                assert!(
                    prune_start > restore_end,
                    "(b) {}: prune after restore",
                    v.label
                );
                let exit_11 = fx
                    .rig
                    .wrapper
                    .entries()
                    .into_iter()
                    .filter(|e| e.kind == 'E' && e.detail.trim() == "11")
                    .count();
                assert_eq!(exit_11, 0, "(c) {}: no exit 11", v.label);
                fx.rig.daemon.stop();
            }
        },
    );
}

/// A restore waiting for maintenance can be cancelled: it ends `cancelled` and never starts.
#[test]
fn m4_s05_waiting_restore_can_be_cancelled() {
    run_isolated_test(
        "m4_s05_waiting_restore_can_be_cancelled",
        "KESTIC_M4_S05_CANCEL_WAITING_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RC");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("cancelled")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            fx.rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
            assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Cancelled);
            fx.rig.wrapper.release("prune");
            fx.rig
                .wrapper
                .wait_for('E', "prune", 1, std::time::Duration::from_secs(30));
            wait_for_state(
                &fx.rig.daemon.client,
                Duration::from_secs(15),
                "maintenance finished after cancel",
                |s| !dest_summary(s, &fx.dest.id).maintenance_running,
            );
            // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async worker dispatch.
            fx.rig.clock.wait_ticks(25);
            assert!(
                fx.restore_calls().is_empty(),
                "the cancelled restore never starts"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// The repository password never shows in the run of a restore, also when restic prints it.
#[test]
fn m4_s05_restore_never_shows_the_password() {
    run_isolated_test(
        "m4_s05_restore_never_shows_the_password",
        "KESTIC_M4_S05_REDACT_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RX", small_tree, |_| {});
            fx.rig
                .wrapper
                .fail("restore", 1, &format!("Fatal: echo {} failed", fx.password));
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("redacted")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Error, "{detail:?}");
            let shown = format!(
                "{:?} {:?} {:?}",
                detail.log_lines,
                detail.error_raw_detail,
                detail.run.summary_message()
            );
            assert!(
                !shown.contains(&fx.password),
                "password in the run: {shown}"
            );
            assert!(
                detail
                    .log_lines
                    .iter()
                    .any(|l| l.contains("***REDACTED***")),
                "the restic error is in the log, redacted: {:?}",
                detail.log_lines
            );
            fx.rig.daemon.stop();
        },
    );
}

/// A backup that ends while a restore runs leaves its `forget` (exclusive lock) for later: no
/// restic call ends with exit 11, the backup is not a warning, and `forget` stays pending.
#[test]
fn m4_s05_backup_retention_waits_for_a_running_restore() {
    run_isolated_test(
        "m4_s05_backup_retention_waits_for_a_running_restore",
        "KESTIC_M4_S05_FORGET_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RF", small_tree, |_| {});
            let locks = fx.repo.join("locks");
            fx.rig.wrapper.hold_with_lock("restore", &locks);
            let restore_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("during-backup")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            fx.rig
                .wrapper
                .wait_for('L', "restore", 1, std::time::Duration::from_secs(30));
            assert!(
                find_lock_file(&locks).is_some(),
                "the restore holds its repository lock"
            );
            let backup_run = fx
                .rig
                .daemon
                .client
                .start_backup(fx.backup.id.as_str())
                .expect("StartBackup");
            let backup = fx.wait_run(&backup_run);
            assert_eq!(
                backup.run.status(),
                RunStatus::Ok,
                "{:?}",
                backup.run.status()
            );
            assert!(
                fx.rig.wrapper.of('S', "forget").is_empty(),
                "no forget beside the restore"
            );
            let state = fx.rig.daemon.client.get_state().expect("GetState");
            let summary = backup_summary(&state, &fx.backup.id);
            assert!(summary.pending_forget, "retention stays pending");
            fx.rig.wrapper.release("restore");
            assert_eq!(fx.wait_run(&restore_id).run.status(), RunStatus::Ok);
            let exit_11 = fx
                .rig
                .wrapper
                .entries()
                .into_iter()
                .filter(|e| e.kind == 'E' && e.detail.trim() == "11")
                .count();
            assert_eq!(exit_11, 0, "no exit 11");
            fx.rig.daemon.stop();
        },
    );
}

/// A restore to the original location that waits for maintenance longer than ten minutes still
/// starts after it: the age of its preview counted when it was accepted.
#[test]
fn m4_s05_waiting_restore_keeps_its_preview() {
    run_isolated_test(
        "m4_s05_waiting_restore_keeps_its_preview",
        "KESTIC_M4_S05_WAIT_LONG_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RW");
            fs::write(fx.src.join("a.txt"), "local").expect("change a.txt");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let (preview_id, _) =
                fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    fx.original(),
                    RestoreOverwrite::Always,
                    Some(&preview_id),
                )
                .expect("StartRestore");
            fx.rig.clock.advance(std::time::Duration::from_mins(11));
            // Another query meanwhile frees the old preview from the query store.
            let other = fx.start_preview(&["b.bin"], None, RestoreOverwrite::Never);
            fx.preview_page(&other, &big_page());
            fx.rig.wrapper.release("prune");
            let detail = fx.wait_run(&run_id);
            assert_eq!(
                detail.run.status(),
                RunStatus::Ok,
                "{:?}",
                detail.run.summary_message()
            );
            assert_eq!(
                fs::read_to_string(fx.src.join("a.txt")).expect("a.txt"),
                "hello",
                "restored after the maintenance"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M4-05-12 (d) without side effects: a restore of a snapshot of `b1` shows in b1's history,
/// but a failed restore never becomes b1's last run nor gives b1 an error.
#[test]
fn m4_s05_failed_restore_leaves_the_backup_status_alone() {
    run_isolated_test(
        "m4_s05_failed_restore_leaves_the_backup_status_alone",
        "KESTIC_M4_S05_BACKUP_STATUS_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RS", small_tree, |_| {});
            let client = &fx.rig.daemon.client;
            let backup_run = client
                .start_backup(fx.backup.id.as_str())
                .expect("StartBackup");
            assert_eq!(fx.wait_run(&backup_run).run.status(), RunStatus::Ok);
            let (preview_id, p) = fx.preview(&["a.txt"], None, RestoreOverwrite::Never);
            fx.rig.wrapper.fail("restore", 1, "Fatal: boom");
            let restore_run = fx
                .start_restore(
                    &["a.txt"],
                    p.target.target,
                    RestoreOverwrite::Never,
                    Some(&preview_id),
                )
                .expect("StartRestore");
            let restore = fx.wait_run(&restore_run);
            assert_eq!(restore.run.status(), RunStatus::Error);
            assert_eq!(
                restore.run.backup_id(),
                Some(&fx.backup.id),
                "the restore belongs to b1"
            );
            let state = client.get_state().expect("GetState");
            let summary = backup_summary(&state, &fx.backup.id);
            assert_eq!(
                summary
                    .last_run
                    .as_ref()
                    .map(|r| r.id().as_str().to_string()),
                Some(backup_run),
                "the last run of the backup stays its backup run"
            );
            assert!(!summary.has_error, "a failed restore is no backup error");
            assert_eq!(summary.error_kind, None, "no error kind from the restore");
            fx.rig.daemon.stop();
        },
    );
}

/// The restore run is a restic run with low CPU and IO priority (`nice` 10, IO class idle),
/// like backups and maintenance.
#[test]
fn m4_s05_restore_run_has_low_priority() {
    run_isolated_test(
        "m4_s05_restore_run_has_low_priority",
        "KESTIC_M4_S05_LOW_PRIORITY_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RP", small_tree, |_| {});
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("priority")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            let command = detail.run.commands().last().expect("restore command");
            let invocation =
                kestic_core::restic::parse_recorded_invocation(&command.executable, &command.args);
            assert_eq!(
                invocation.subcommand_args.first().map(String::as_str),
                Some("restore"),
                "the restore call: {invocation:?}"
            );
            assert!(invocation.low_priority, "low priority: {invocation:?}");
            fx.rig.daemon.stop();
        },
    );
}

/// A restore stopped because the system goes to sleep is `unterbrochen`, not cancelled by the
/// user, like backups and maintenance.
#[test]
fn m4_s05_restore_stopped_by_sleep_is_interrupted() {
    run_isolated_test(
        "m4_s05_restore_stopped_by_sleep_is_interrupted",
        "KESTIC_M4_S05_SLEEP_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let logind = FakeLogindHandle::start();
            let _portal = FakePortalInhibitHandle::start();
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RZ", small_tree, |_| {});
            fx.rig.wrapper.hold("restore");
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("sleep")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            fx.rig
                .wrapper
                .wait_for('S', "restore", 1, std::time::Duration::from_secs(15));
            logind.emit_prepare_for_sleep(true);
            let detail = fx.wait_run(&run_id);
            fx.rig.wrapper.release("restore");
            assert_eq!(detail.run.status(), RunStatus::Interrupted, "{detail:?}");
            fx.rig.daemon.stop();
        },
    );
}

/// A restore waiting for maintenance does not start while the system goes to sleep (the
/// maintenance ends then); it starts after waking up.
#[test]
fn m4_s05_waiting_restore_starts_after_waking_up() {
    run_isolated_test(
        "m4_s05_waiting_restore_starts_after_waking_up",
        "KESTIC_M4_S05_WAKE_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let logind = FakeLogindHandle::start();
            let _portal = FakePortalInhibitHandle::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RK");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("after-wake")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            wait_for_value(
                Duration::from_secs(15),
                "restore queued before sleep",
                || {
                    fx.rig
                        .daemon
                        .client
                        .get_run_detail(&run_id)
                        .expect("detail")
                },
                |d| d.run.status() == RunStatus::Pending,
            );
            logind.emit_prepare_for_sleep(true);
            fx.rig
                .wrapper
                .wait_for('E', "prune", 1, std::time::Duration::from_secs(30));
            wait_for_state(
                &fx.rig.daemon.client,
                Duration::from_secs(15),
                "maintenance stopped for sleep",
                |s| !dest_summary(s, &fx.dest.id).maintenance_running,
            );
            // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async worker dispatch.
            fx.rig.clock.wait_ticks(25);
            assert!(
                fx.restore_calls().is_empty(),
                "no restore while the system goes to sleep"
            );
            fx.rig.wrapper.release("prune");
            logind.emit_prepare_for_sleep(false);
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Ok, "{detail:?}");
            fx.rig.daemon.stop();
        },
    );
}

/// A restore that waited for maintenance and finds its target unusable when it would start ends
/// (a) with the target check's text in the daemon's language in the run history, not with a code
/// or English raw text, (b) with the error code `invalid_target` in its run detail, and (c) with
/// the notification that the restore ended.
#[test]
fn m4_s05_waiting_restore_names_why_its_target_is_unusable() {
    run_isolated_test(
        "m4_s05_waiting_restore_names_why_its_target_is_unusable",
        "KESTIC_M4_S05_WAITING_UNUSABLE_INNER",
        |root| {
            let fakes = StdFakes::start();
            set_daemon_language("de");
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RU");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let target = fx.new_dir("becomes-a-file");
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&target),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let resolved = fs::canonicalize(&target).expect("created by StartRestore");
            fs::remove_dir(&target).expect("remove the new folder");
            fs::write(&target, "a file now").expect("file in its place");
            fx.rig.wrapper.release("prune");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Error, "{detail:?}");
            assert_eq!(
                detail.run.summary_message(),
                Some(format!("{} ist kein Ordner", resolved.display()).as_str()),
                "(a) the reason in the daemon's language"
            );
            assert_eq!(
                detail.error_kind,
                Some(kestic_i18n::codes::ErrorKind::InvalidTarget),
                "(b)"
            );
            let notes = wait_for_notifications(
                &fakes.notif,
                "RestoreFinished",
                1,
                std::time::Duration::from_secs(5),
            );
            assert!(
                notes[0].body.contains("ist kein Ordner"),
                "(c) the notification says why: {notes:?}"
            );
            assert!(fx.restore_calls().is_empty(), "no restore ran");
            fx.rig.daemon.stop();
        },
    );
}

/// A second `StartRestore` into the target of a restore that (a) waits for maintenance or
/// (b) runs is refused with `AlreadyRunning`, so two restic runs never write the same files;
/// (c) the first restore still ends `ok`. While the first waits, a restore (d) into a folder
/// below its target and (e) into the folder holding it is refused the same way.
#[test]
fn m4_s05_second_restore_into_the_same_target_is_refused() {
    run_isolated_test(
        "m4_s05_second_restore_into_the_same_target_is_refused",
        "KESTIC_M4_S05_SAME_TARGET_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RS");
            let target = new_folder(&fx.new_dir("twice"));
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let run_id = fx
                .start_restore(&["a.txt"], target.clone(), RestoreOverwrite::Never, None)
                .expect("first StartRestore");
            let waiting =
                fx.start_restore(&["a.txt"], target.clone(), RestoreOverwrite::Never, None);
            assert!(
                matches!(waiting, Err(KesticDbusError::AlreadyRunning(_))),
                "(a) refused while the first waits: {waiting:?}"
            );
            let below = new_folder(&fx.new_dir("twice").join("below"));
            let nested = fx.start_restore(&["a.txt"], below, RestoreOverwrite::Never, None);
            assert!(
                matches!(nested, Err(KesticDbusError::AlreadyRunning(_))),
                "(d) refused below the waiting target: {nested:?}"
            );
            let holding = new_folder(fx.new_dir("twice").parent().expect("targets"));
            let (preview_id, _) =
                fx.preview(&["a.txt"], Some(holding.clone()), RestoreOverwrite::Never);
            let above = fx.start_restore(
                &["a.txt"],
                holding,
                RestoreOverwrite::Never,
                Some(&preview_id),
            );
            assert!(
                matches!(above, Err(KesticDbusError::AlreadyRunning(_))),
                "(e) refused above the waiting target: {above:?}"
            );
            fx.rig.wrapper.hold("restore");
            fx.rig.wrapper.release("prune");
            fx.rig
                .wrapper
                .wait_for('S', "restore", 1, std::time::Duration::from_secs(30));
            let running = fx.start_restore(&["b.bin"], target, RestoreOverwrite::Never, None);
            assert!(
                matches!(running, Err(KesticDbusError::AlreadyRunning(_))),
                "(b) refused while the first runs: {running:?}"
            );
            fx.rig.wrapper.release("restore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Ok, "(c) {detail:?}");
            assert_eq!(real_restores(&fx), 1, "(c) one restic restore only");
            fx.rig.daemon.stop();
        },
    );
}

/// A waiting restore can be cancelled while it starts (its target is checked and restic is
/// probed after the maintenance): (a) `CancelRun` finds it, (b) it ends cancelled and (c)
/// restic never restores.
#[test]
fn m4_s05_waiting_restore_can_be_cancelled_while_it_starts() {
    run_isolated_test(
        "m4_s05_waiting_restore_can_be_cancelled_while_it_starts",
        "KESTIC_M4_S05_CANCEL_STARTING_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RX");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("starting")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let ended = fx.rig.wrapper.of('E', "version").len();
            fx.rig.wrapper.hold("version");
            fx.rig.wrapper.release("prune");
            wait_for_held_version(&fx, ended);
            let cancelled = fx.rig.daemon.client.cancel_run(&run_id);
            assert!(cancelled.is_ok(), "(a) {cancelled:?}");
            fx.rig.wrapper.release("version");
            assert_eq!(
                fx.wait_run(&run_id).run.status(),
                RunStatus::Cancelled,
                "(b)"
            );
            wait_for_state(
                &fx.rig.daemon.client,
                Duration::from_secs(15),
                "destination idle after cancel while starting",
                |s| !dest_summary(s, &fx.dest.id).busy,
            );
            // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async worker dispatch.
            fx.rig.clock.wait_ticks(25);
            assert_eq!(
                real_restores(&fx),
                0,
                "(c) the cancelled restore never runs"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// While a restore runs from a destination, (a) `RemoveDestination` and (b)
/// `UpdateDestination` are refused with `RestoreRunning`; (c) the restore ends `ok`, and (d)
/// afterwards the destination can be removed (the restore no longer holds it).
#[test]
fn m4_s05_destination_of_a_running_restore_cannot_change() {
    run_isolated_test(
        "m4_s05_destination_of_a_running_restore_cannot_change",
        "KESTIC_M4_S05_DEST_IN_USE_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RU", small_tree, |_| {});
            // A backup on the destination would refuse its removal anyway.
            fx.rig
                .daemon
                .client
                .remove_backup(fx.backup.id.as_str())
                .expect("RemoveBackup");
            fx.rig.wrapper.hold("restore");
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("in-use")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            fx.rig
                .wrapper
                .wait_for('S', "restore", 1, std::time::Duration::from_secs(30));
            let removed = fx
                .rig
                .daemon
                .client
                .remove_destination(fx.dest.id.as_str())
                .expect_err("(a) RemoveDestination refused");
            assert_dbus_error_name(&removed, "net.daester.Kestic.Error.RestoreRunning");
            let mut renamed = fx.dest.clone();
            renamed.name = "NAS 2".to_string();
            let updated = fx
                .rig
                .daemon
                .client
                .update_destination_now(&renamed, "connect", "", &BackendSecrets::default(), false)
                .expect_err("(b) UpdateDestination refused");
            assert_dbus_error_name(&updated, "net.daester.Kestic.Error.RestoreRunning");
            fx.rig.wrapper.release("restore");
            let detail = fx.wait_run(&run_id);
            assert_eq!(detail.run.status(), RunStatus::Ok, "(c) {detail:?}");
            let removed = fx.rig.daemon.client.remove_destination(fx.dest.id.as_str());
            assert!(removed.is_ok(), "(d) {removed:?}");
            fx.rig.daemon.stop();
        },
    );
}

/// While a restore waits for maintenance of its destination, (a) `RemoveDestination` and (b)
/// `UpdateDestination` are refused with `RestoreRunning`; (c) after it is cancelled the
/// destination is free again.
#[test]
fn m4_s05_destination_of_a_waiting_restore_cannot_change() {
    run_isolated_test(
        "m4_s05_destination_of_a_waiting_restore_cannot_change",
        "KESTIC_M4_S05_DEST_WAITING_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RQ");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    new_folder(&fx.new_dir("waiting")),
                    RestoreOverwrite::Never,
                    None,
                )
                .expect("StartRestore");
            let client = &fx.rig.daemon.client;
            let removed = client
                .remove_destination(fx.dest.id.as_str())
                .expect_err("(a) RemoveDestination refused");
            assert_dbus_error_name(&removed, "net.daester.Kestic.Error.RestoreRunning");
            let updated = client
                .update_destination_now(&fx.dest, "connect", "", &BackendSecrets::default(), false)
                .expect_err("(b) UpdateDestination refused");
            assert_dbus_error_name(&updated, "net.daester.Kestic.Error.RestoreRunning");
            client.cancel_run(&run_id).expect("CancelRun");
            assert_eq!(fx.wait_run(&run_id).run.status(), RunStatus::Cancelled);
            let renamed = client.update_destination_now(
                &fx.dest,
                "connect",
                "",
                &BackendSecrets::default(),
                false,
            );
            assert!(renamed.is_ok(), "(c) {renamed:?}");
            fx.rig.wrapper.release("prune");
            fx.rig.daemon.stop();
        },
    );
}

/// `UpdateDestination` with a connection check that is still checking when a restore of the
/// destination starts (a) is refused with `RestoreRunning` and (b) leaves the stored repository
/// password unchanged, although restic accepted the new one; (c) the restore ends `ok`.
#[test]
fn m4_s05_update_racing_a_restore_keeps_the_stored_password() {
    run_isolated_test(
        "m4_s05_update_racing_a_restore_keeps_the_stored_password",
        "KESTIC_M4_S05_UPDATE_RACE_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RW", small_tree, |_| {});
            let new_password_file = root.join(&fx.rig.sub).join("second-password");
            fs::write(&new_password_file, "second key").expect("write password file");
            let added = std::process::Command::new(&variant.bin)
                .arg("-r")
                .arg(&fx.repo)
                .args(["key", "add", "--new-password-file"])
                .arg(&new_password_file)
                .env("RESTIC_PASSWORD", &fx.password)
                .output()
                .expect("restic key add");
            assert!(added.status.success(), "restic key add: {added:?}");
            fx.rig.wrapper.hold("restore");
            fx.rig.wrapper.hold("cat");
            let updated = std::thread::scope(|s| {
                let call = s.spawn(|| {
                    fx.rig.daemon.client.update_destination_now(
                        &fx.dest,
                        "connect",
                        "second key",
                        &BackendSecrets::default(),
                        true,
                    )
                });
                fx.rig
                    .wrapper
                    .wait_for('S', "cat", 1, std::time::Duration::from_secs(30));
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        new_folder(&fx.new_dir("racing")),
                        RestoreOverwrite::Never,
                        None,
                    )
                    .expect("StartRestore");
                fx.rig.wrapper.release("cat");
                let updated = call.join().expect("UpdateDestination thread");
                fx.rig
                    .wrapper
                    .wait_for('S', "restore", 1, std::time::Duration::from_secs(30));
                fx.rig.wrapper.release("restore");
                let detail = fx.wait_run(&run_id);
                assert_eq!(detail.run.status(), RunStatus::Ok, "(c) {detail:?}");
                updated
            });
            let err = updated.expect_err("(a) UpdateDestination refused");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.RestoreRunning");
            let stored = kestic_core::secrets::SecretStore::get_secret(
                &isolated_secret_store(),
                &fx.dest.id,
                &kestic_core::secrets::SecretKind::Repo,
            )
            .expect("read the stored password")
            .expect("a stored password");
            assert_eq!(
                stored.as_str().expect("UTF-8 password"),
                fx.password,
                "(b) the stored password is unchanged"
            );
            fx.rig.daemon.stop();
        },
    );
}

/// A restore that fails midway (restic cannot write into a read-only folder, but restores the
/// other files) ends `Fehler` and still (a) counts the files it restored, (b) records its restic
/// call, and (c) keeps restic's output with the file that failed in its log.
#[test]
fn m4_s05_restore_failing_midway_keeps_what_it_did() {
    run_isolated_test(
        "m4_s05_restore_failing_midway_keeps_what_it_did",
        "KESTIC_M4_S05_PARTIAL_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RP", small_tree, |_| {});
            fs::remove_file(fx.src.join("a.txt")).expect("remove a.txt");
            fs::remove_file(fx.src.join("docs/x.txt")).expect("remove x.txt");
            set_mode(&fx.src.join("docs"), 0o555);
            let (preview_id, _) = fx.preview(&[], Some(fx.original()), RestoreOverwrite::Never);
            let run_id = fx
                .start_restore(
                    &[],
                    fx.original(),
                    RestoreOverwrite::Never,
                    Some(&preview_id),
                )
                .expect("StartRestore");
            let detail = fx.wait_run(&run_id);
            set_mode(&fx.src.join("docs"), 0o755);
            assert_eq!(detail.run.status(), RunStatus::Error, "{detail:?}");
            assert_eq!(
                fs::read_to_string(fx.src.join("a.txt")).ok().as_deref(),
                Some("hello"),
                "restic restored a.txt"
            );
            let stats = detail.run.restore().expect("restore stats");
            assert_eq!(stats.files_new, 1, "(a) {stats:?}");
            assert_eq!(
                detail.run.commands().len(),
                1,
                "(b) {:?}",
                detail.run.commands()
            );
            assert!(
                detail.log_lines.iter().any(|l| l.contains("x.txt")),
                "(c) {:?}",
                detail.log_lines
            );
            fx.rig.daemon.stop();
        },
    );
}

/// When the daemon stops while a restore waits for maintenance, (a) the waiting restore does not
/// start on the maintenance's end and (b) its empty new folder is removed.
#[test]
fn m4_s05_waiting_restore_leaves_no_folder_when_the_daemon_stops() {
    run_isolated_test(
        "m4_s05_waiting_restore_leaves_no_folder_when_the_daemon_stops",
        "KESTIC_M4_S05_STOP_WAITING_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let fx = scheduled_fixture(root, &variant, "M4RQ");
            fx.rig.wrapper.hold("prune");
            fx.rig.clock.set(SUNDAY_PRUNE);
            fx.rig
                .wrapper
                .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
            let target = fx.new_dir("waiting");
            fx.start_restore(
                &["a.txt"],
                new_folder(&target),
                RestoreOverwrite::Never,
                None,
            )
            .expect("StartRestore");
            assert!(target.is_dir(), "the new folder exists while it waits");
            fx.rig.daemon.stop();
            let started: Vec<String> = fx
                .rig
                .wrapper
                .of('S', "restore")
                .into_iter()
                .map(|e| e.detail)
                .filter(|c| !c.contains("--dry-run"))
                .collect();
            assert!(started.is_empty(), "(a) no restore started: {started:?}");
            assert!(!target.exists(), "(b) the empty new folder is removed");
        },
    );
}

/// A restore cancelled after restic reported a written file keeps that count: (a) it ends
/// `abgebrochen` and (b) `files_new` is 1.
#[test]
fn m4_s05_cancelled_restore_keeps_its_counts() {
    run_isolated_test(
        "m4_s05_cancelled_restore_keeps_its_counts",
        "KESTIC_M4_S05_CANCEL_COUNTS_INNER",
        |root| {
            let variant = latest_variant();
            let fx = RestoreFixture::start(root, &variant, "M4RC", small_tree, |_| {});
            let (preview_id, _) =
                fx.preview(&["a.txt"], Some(fx.original()), RestoreOverwrite::Always);
            // The held run reports `a.txt`, which is at the original location, as written, then
            // a progress line that shows once the daemon has read the line before it.
            fx.rig.wrapper.hold_with_output(
                "restore",
                "{\"message_type\":\"verbose_status\",\"action\":\"restored\",\
                 \"item\":\"/a.txt\",\"size\":5}\n\
                 {\"message_type\":\"status\",\"percent_done\":0.5,\"total_bytes\":10}\n",
            );
            let run_id = fx
                .start_restore(
                    &["a.txt"],
                    fx.original(),
                    RestoreOverwrite::Always,
                    Some(&preview_id),
                )
                .expect("StartRestore");
            fx.rig
                .wrapper
                .wait_for('S', "restore", 2, std::time::Duration::from_secs(30));
            wait_for_state(
                &fx.rig.daemon.client,
                std::time::Duration::from_secs(10),
                "the progress after the reported file",
                |s| {
                    s.overall
                        .active_run_progress
                        .as_ref()
                        .is_some_and(|p| p.percent_done >= 50.0)
                },
            );
            fx.rig.daemon.client.cancel_run(&run_id).expect("CancelRun");
            let detail = fx.wait_run(&run_id);
            fx.rig.wrapper.release("restore");
            assert_eq!(detail.run.status(), RunStatus::Cancelled, "(a) {detail:?}");
            let stats = detail.run.restore().expect("restore stats");
            assert_eq!(stats.files_new, 1, "(b) {stats:?}");
            fx.rig.daemon.stop();
        },
    );
}

/// AC-M7-496-3 (a): `GetRunDetail` for a queued (`Pending`) and a running (`Running`) restore
/// already carries `run.restore.target_dir` before restic finishes.
#[test]
fn ac_m7_496_3_running_restore_detail_carries_target_dir() {
    run_isolated_test(
        "ac_m7_496_3_running_restore_detail_carries_target_dir",
        "KESTIC_AC_M7_496_3_INNER",
        |root| {
            let _fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let fx = scheduled_fixture(root, &variant, "M7RD");
                fx.rig.wrapper.hold("prune");
                fx.rig.wrapper.hold("restore");
                fx.rig.clock.set(SUNDAY_PRUNE);
                fx.rig
                    .wrapper
                    .wait_for('S', "prune", 1, std::time::Duration::from_secs(30));
                let target_path = fx.new_dir("active-detail-target");
                let run_id = fx
                    .start_restore(
                        &["a.txt"],
                        new_folder(&target_path),
                        RestoreOverwrite::Never,
                        None,
                    )
                    .expect("StartRestore");
                let pending = wait_for_value(
                    Duration::from_secs(15),
                    "restore queued behind maintenance",
                    || {
                        fx.rig
                            .daemon
                            .client
                            .get_run_detail(&run_id)
                            .expect("pending detail")
                    },
                    |d| d.run.status() == RunStatus::Pending,
                );
                let expected = fs::canonicalize(&target_path)
                    .unwrap_or_else(|_| target_path.clone())
                    .to_string_lossy()
                    .into_owned();
                assert_eq!(
                    pending.run.status(),
                    RunStatus::Pending,
                    "(a) queued restore"
                );
                assert_eq!(
                    pending.run.restore().map(|r| r.target_dir.as_str()),
                    Some(expected.as_str()),
                    "(a) pending restore carries target_dir: {pending:?}"
                );

                fx.rig.wrapper.release("prune");
                fx.rig
                    .wrapper
                    .wait_for('S', "restore", 1, std::time::Duration::from_secs(30));
                let running = fx
                    .rig
                    .daemon
                    .client
                    .get_run_detail(&run_id)
                    .expect("running detail");
                assert_eq!(
                    running.run.status(),
                    RunStatus::Running,
                    "(a) running restore"
                );
                assert_eq!(
                    running.run.restore().map(|r| r.target_dir.as_str()),
                    Some(expected.as_str()),
                    "(a) running restore carries target_dir: {running:?}"
                );

                fx.rig.wrapper.release("restore");
                let done = fx.wait_run(&run_id);
                assert_eq!(done.run.status(), RunStatus::Ok, "restore completes");
                fx.rig.daemon.stop();
            }
        },
    );
}
