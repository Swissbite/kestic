// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Post-execution backup result processing, forget catch-up, backoff, and run finalization.

use super::runner::{BackupClaimContext, failed_run_exit_code};
use crate::dbus_api::DestinationAvailabilityDto;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::i18n::{i18n, tr};
use crate::monitors::LogindSleepInhibitor;
use crate::notifications::{KesticEvent, NotificationSink, failed_backup_actions, warning_actions};
use crate::service::destination::availability::drain_queued_backups_async;
use crate::service::error::{localized_backup_run_error, localized_failure_summary};
use crate::service::meta::{MetaDispatchGuard, claim_post_backup_recheck};
use crate::service::restore::runner::start_pending_restores;
use crate::service::run::supervision::write_run_log_best_effort;
use crate::service::state::{DaemonCore, Interruption};
use kestic_core::backup::{
    BackupRunError, RetentionRun, execute_retention, is_forget_lock_failure,
};
use kestic_core::destination::DestinationError;
use kestic_core::maintenance::detect_stale_locks_after_host_key_check;
use kestic_core::model::{Backup, BackupId, Destination, PendingReason, Run, RunStatus, Schedule};
use kestic_core::restic::{
    CancelHandle, ResticExecutionResult, ResticFailureKind, ResticRuntime, Transport,
    redact_secrets,
};
use kestic_core::run::errors::{
    run_blocks_schedule, run_recovery_action, unreadable_items_from_lines,
};
use kestic_core::run::history::BackoffKind;
use kestic_core::run::log::kestic_error_line;
use kestic_core::schedule::scheduler::{
    self, BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT, is_pause_active, mark_backup_slot_handled,
    record_backup_backoff_failure,
};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use zbus::Connection;

use super::super::destination::availability::unlockable_stale_lock_count;
use super::super::error::backup_run_error_kind;

pub(super) struct BackupPostExecOutcome {
    pub(super) final_status: RunStatus,
    pub(super) exit_code: Option<i32>,
    pub(super) pending_reason: Option<PendingReason>,
    pub(super) error_kind: Option<ErrorKind>,
    pub(super) interruption_reason: Option<kestic_i18n::codes::InterruptionReason>,
    pub(super) raw_detail: Option<String>,
    pub(super) jv_code: u32,
    pub(super) jv_msg: String,
    pub(super) primary_forget_state: Option<bool>,
    pub(super) cleared_other_pending: Vec<BackupId>,
    pub(super) detected_stale_locks: Option<usize>,
    pub(super) transient_backoff_kind: Option<BackoffKind>,
    /// Unreadable items parsed from this run's log lines (cached for state building).
    pub(super) unreadable_items: Vec<String>,
}

#[derive(Clone, Copy)]
pub(super) struct BackupExecContext<'a> {
    pub(super) shared_worker: &'a Arc<Mutex<DaemonCore>>,
    pub(super) backup: &'a Backup,
    pub(super) dest: &'a Destination,
    pub(super) runtime: &'a ResticRuntime<'a>,
    pub(super) pending_other_backups: &'a [Backup],
    pub(super) cancel: &'a CancelHandle,
    pub(super) interruption: Option<Interruption>,
    pub(super) is_scheduled: bool,
    pub(super) secret_strs: &'a [&'a str],
}

pub(super) fn process_backup_exec_result(
    ctx: BackupExecContext<'_>,
    run: &mut Run,
    exec_res: Result<ResticExecutionResult, BackupRunError>,
) -> BackupPostExecOutcome {
    match exec_res {
        Ok(res) => process_backup_success_result(ctx, run, &res),
        Err(err) => process_backup_error_result(
            run,
            &err,
            ctx.interruption,
            ctx.cancel.is_cancelled(),
            ctx.is_scheduled,
            ctx.secret_strs,
        ),
    }
}

/// A backup the daemon stopped on `SIGTERM` ends as interrupted: no backoff and no handled
/// slot, so it runs again after the next start; a snapshot it already wrote keeps its `forget`
/// pending for the next maintenance.
pub(super) fn mark_stopped(outcome: &mut BackupPostExecOutcome, run: &mut Run) {
    let summary = Interruption::Stop.summary();
    outcome.final_status = RunStatus::Interrupted;
    outcome.pending_reason = None;
    outcome.error_kind = None;
    outcome.interruption_reason = Some(Interruption::Stop.reason());
    outcome.transient_backoff_kind = None;
    outcome.raw_detail = Some(summary.clone());
    outcome.jv_code = 1;
    outcome.jv_msg.clone_from(&summary);
    if matches!(outcome.exit_code, Some(0 | 3)) && outcome.primary_forget_state != Some(false) {
        outcome.primary_forget_state = Some(true);
    }
    run.set_summary_message(Some(summary));
}

fn format_backup_result_summary(
    status: RunStatus,
    presentation: &kestic_core::restic::ErrorPresentation,
    interruption: Option<Interruption>,
    secret_strs: &[&str],
) -> (
    Option<ErrorKind>,
    Option<kestic_i18n::codes::InterruptionReason>,
    Option<String>,
) {
    if let Some(cause) = interruption {
        return (None, Some(cause.reason()), Some(cause.summary()));
    }
    if matches!(status, RunStatus::Error | RunStatus::Warning) {
        let error_kind = Some(presentation.kind.error_kind());
        let base = localized_failure_summary(&presentation.kind);
        let raw = presentation
            .raw_detail
            .as_deref()
            .map_or_default(|d| redact_secrets(d, secret_strs));
        let summary = if raw.is_empty() {
            base
        } else if raw.starts_with("subprocess ssh: ")
            && matches!(
                presentation.kind,
                ResticFailureKind::BackendAuthFailed
                    | ResticFailureKind::HostKeyUnknown
                    | ResticFailureKind::HostKeyChanged
            )
        {
            // ssh's line starts the summary: the run's error kind is read back only from a
            // summary that starts with it, never from a file name or banner after other text.
            format!("{raw} ({base})")
        } else {
            let base_head = base.strip_suffix('.').unwrap_or(&base);
            format!("{base_head}: {raw}")
        };
        return (error_kind, None, Some(summary));
    }
    (
        None,
        None,
        Some(localized_failure_summary(&presentation.kind)),
    )
}

fn classify_backup_success_outcome(
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    res: &ResticExecutionResult,
    sleep_interrupted: bool,
    cancelled: bool,
    is_scheduled: bool,
) -> (
    RunStatus,
    Option<PendingReason>,
    Option<BackoffKind>,
    Option<usize>,
    bool,
) {
    if cancelled {
        return (RunStatus::Cancelled, None, None, None, true);
    }
    if !sleep_interrupted
        && (res.exit_code == 11
            || matches!(res.presentation.kind, ResticFailureKind::RepositoryLocked))
    {
        let detected = detect_stale_locks_after_host_key_check(dest, runtime, &[])
            .ok()
            .map(|lock_class| unlockable_stale_lock_count(&lock_class));
        if is_scheduled {
            return (
                RunStatus::Pending,
                Some(PendingReason::Backoff),
                Some(BackoffKind::Lock),
                detected,
                true,
            );
        }
        return (res.presentation.status, None, None, detected, false);
    }
    if !sleep_interrupted
        && is_scheduled
        && matches!(
            res.presentation.kind,
            ResticFailureKind::DestinationUnreachable | ResticFailureKind::DnsResolutionFailed
        )
    {
        return (
            RunStatus::Pending,
            Some(PendingReason::DestinationUnreachable),
            Some(BackoffKind::Network),
            None,
            true,
        );
    }
    let detected = (!sleep_interrupted && (res.exit_code == 0 || res.exit_code == 3)).then_some(0);
    (res.presentation.status, None, None, detected, false)
}

fn process_backup_success_result(
    ctx: BackupExecContext<'_>,
    run: &mut Run,
    res: &ResticExecutionResult,
) -> BackupPostExecOutcome {
    let BackupExecContext {
        shared_worker,
        backup,
        dest,
        runtime,
        pending_other_backups,
        cancel,
        interruption,
        is_scheduled,
        secret_strs,
    } = ctx;
    let sleep_interrupted = interruption.is_some();
    let mut primary_forget_state: Option<bool> = None;
    let mut cleared_other_pending: Vec<BackupId> = Vec::new();

    let initial_status = if sleep_interrupted {
        RunStatus::Interrupted
    } else {
        res.presentation.status
    };
    let backup_exit = res.exit_code;
    let mut combined_logs = res.timed_log_lines();
    run.set_commands(vec![res.command_record.clone()]);
    if let Some(stats) = res.stats.clone() {
        let _ = run.set_backup_stats(stats);
    }
    let (mut error_kind, interruption_reason, mut summary) =
        format_backup_result_summary(initial_status, &res.presentation, interruption, secret_strs);

    let cancelled = !sleep_interrupted && cancel.is_cancelled();
    let (
        mut status,
        pending_reason,
        transient_backoff_kind,
        mut detected_stale_locks,
        clear_error_kind,
    ) = classify_backup_success_outcome(
        dest,
        runtime,
        res,
        sleep_interrupted,
        cancelled,
        is_scheduled,
    );
    if sleep_interrupted {
        status = RunStatus::Interrupted;
    }
    if clear_error_kind {
        error_kind = None;
    }
    if cancelled {
        summary = Some(tr(&ErrorKind::Cancelled.message(None, false)));
    }

    // `forget` needs the exclusive lock: with a restore running it waits for the next
    // maintenance (the backup stays `forget` pending); otherwise the run claims the destination
    // exclusively, so a restore started now waits for it.
    let forget_due =
        !sleep_interrupted && !cancel.is_cancelled() && (backup_exit == 0 || backup_exit == 3);
    let forget_now = forget_due
        && shared_worker
            .lock_unpoisoned()
            .claim_exclusive_phase(run.id(), &dest.id);
    if forget_due && !forget_now {
        primary_forget_state = Some(true);
    }
    if forget_now {
        let mut forget_out = PostForgetOutcome {
            status: &mut status,
            error_kind: &mut error_kind,
            summary: &mut summary,
            primary_forget_state: &mut primary_forget_state,
            cleared_other_pending: &mut cleared_other_pending,
            detected_stale_locks: &mut detected_stale_locks,
        };
        run_post_backup_forget(
            backup,
            dest,
            runtime,
            pending_other_backups,
            run,
            &mut combined_logs,
            PostForgetContext {
                cancel,
                backup_exit,
                secret_strs,
                out: &mut forget_out,
            },
        );
    }

    let unreadable_items = unreadable_items_from_lines(combined_logs.iter().map(String::as_str));
    let log_path = write_run_log_best_effort(
        shared_worker,
        run.id(),
        &combined_logs,
        secret_strs,
        "redacted",
    );
    run.set_log_path(log_path);
    run.set_summary_message(summary.clone());
    let (jv_code, jv_msg) = match status {
        RunStatus::Ok => (0, String::new()),
        _ => (1, summary.clone().unwrap_or_default()),
    };
    BackupPostExecOutcome {
        final_status: status,
        exit_code: Some(backup_exit),
        pending_reason,
        error_kind,
        interruption_reason,
        raw_detail: summary,
        jv_code,
        jv_msg,
        primary_forget_state,
        cleared_other_pending,
        detected_stale_locks,
        transient_backoff_kind,
        unreadable_items,
    }
}

pub(super) fn process_backup_error_result(
    run: &mut Run,
    err: &BackupRunError,
    interruption: Option<Interruption>,
    cancelled: bool,
    is_scheduled: bool,
    secret_strs: &[&str],
) -> BackupPostExecOutcome {
    let mut transient_backoff_kind: Option<BackoffKind> = None;
    let mut pending_reason = None;
    let mut error_kind = None;
    let mut interruption_reason = None;
    let (status, exit_code, msg) = if let Some(cause) = interruption {
        interruption_reason = Some(cause.reason());
        (RunStatus::Interrupted, None, cause.summary())
    } else if cancelled {
        (
            RunStatus::Cancelled,
            None,
            tr(&ErrorKind::Cancelled.message(None, false)),
        )
    } else if is_scheduled
        && matches!(
            err,
            BackupRunError::Destination(DestinationError::Unreachable(_))
        )
    {
        let localized = localized_backup_run_error(err);
        let msg = redact_secrets(&localized, secret_strs);
        transient_backoff_kind = Some(BackoffKind::Network);
        pending_reason = Some(PendingReason::DestinationUnreachable);
        (RunStatus::Pending, None, msg)
    } else {
        let localized = localized_backup_run_error(err);
        let msg = redact_secrets(&localized, secret_strs);
        // Pre-start availability failures keep `exit_code = None` (transient);
        // other destination errors carry their restic exit code so permanent errors (Exit 12,
        // Exit 10) block the schedule.
        error_kind = Some(backup_run_error_kind(err));
        (RunStatus::Error, failed_run_exit_code(err), msg)
    };
    run.set_summary_message(Some(msg.clone()));
    BackupPostExecOutcome {
        final_status: status,
        exit_code,
        pending_reason,
        error_kind,
        interruption_reason,
        raw_detail: Some(msg.clone()),
        jv_code: 1,
        jv_msg: msg,
        primary_forget_state: None,
        cleared_other_pending: Vec::new(),
        detected_stale_locks: None,
        transient_backoff_kind,
        unreadable_items: Vec::new(),
    }
}

struct PostForgetOutcome<'a> {
    status: &'a mut RunStatus,
    error_kind: &'a mut Option<ErrorKind>,
    summary: &'a mut Option<String>,
    primary_forget_state: &'a mut Option<bool>,
    cleared_other_pending: &'a mut Vec<BackupId>,
    detected_stale_locks: &'a mut Option<usize>,
}

struct PostForgetContext<'a> {
    cancel: &'a CancelHandle,
    backup_exit: i32,
    secret_strs: &'a [&'a str],
    out: &'a mut PostForgetOutcome<'a>,
}

fn run_post_backup_forget(
    backup: &Backup,
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    pending_other_backups: &[Backup],
    run: &mut Run,
    combined_logs: &mut Vec<String>,
    ctx: PostForgetContext<'_>,
) {
    let PostForgetContext {
        cancel,
        backup_exit,
        secret_strs,
        out,
    } = ctx;
    match execute_retention(backup, dest, runtime, Some(cancel), &[]) {
        Ok(retention) => {
            record_retention(&retention, run, combined_logs);
            if let Some(err) = &retention.error {
                let msg = redact_secrets(&err.to_string(), secret_strs);
                combined_logs.push(kestic_error_line(runtime.clock.now_utc(), &msg));
            }
            if retention.succeeded() {
                *out.primary_forget_state = Some(false);
                for other in pending_other_backups {
                    if cancel.is_cancelled() {
                        break;
                    }
                    if let Ok(other_res) =
                        execute_retention(other, dest, runtime, Some(cancel), &[])
                    {
                        record_retention(&other_res, run, combined_logs);
                        if other_res.succeeded() {
                            out.cleared_other_pending.push(other.id.clone());
                        }
                    }
                }
            } else {
                let f_res = retention.last();
                let is_append_only = f_res.presentation.kind == ResticFailureKind::AppendOnly;
                *out.primary_forget_state = Some(!is_append_only);
                *out.status = RunStatus::Warning;
                if is_forget_lock_failure(f_res)
                    && let Ok(lock_class) =
                        detect_stale_locks_after_host_key_check(dest, runtime, &[])
                {
                    *out.detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
                }
                if backup_exit == 0 {
                    *out.error_kind = Some(if is_append_only {
                        ErrorKind::AppendOnly
                    } else {
                        ErrorKind::RetentionPending
                    });
                    *out.summary = Some(if is_forget_lock_failure(f_res) {
                        i18n("Backed up; destination was locked, retention runs later").into()
                    } else if f_res.presentation.kind == ResticFailureKind::AppendOnly {
                        tr(&ErrorKind::AppendOnly.message(None, false))
                    } else {
                        tr(&ErrorKind::RetentionPending.message(None, false))
                    });
                }
            }
        }
        Err(f_err) => {
            *out.primary_forget_state = Some(true);
            *out.status = RunStatus::Warning;
            if backup_exit == 0 {
                *out.error_kind = Some(ErrorKind::RetentionPending);
                *out.summary = Some(tr(&ErrorKind::RetentionPending.message(None, false)));
            }
            let msg = redact_secrets(&f_err.to_string(), secret_strs);
            combined_logs.push(kestic_error_line(runtime.clock.now_utc(), &msg));
        }
    }
}

/// Adds the restic calls of a retention run (plan, then `forget <id…>`) to the run's commands
/// and log.
pub(in crate::service) fn record_retention(
    retention: &RetentionRun,
    run: &mut Run,
    combined_logs: &mut Vec<String>,
) {
    for res in retention.results() {
        run.push_command(res.command_record.clone());
        combined_logs.extend(res.timed_log_lines());
    }
}

#[derive(Clone, Copy)]
pub(super) struct OnConnectBackoffContext {
    pub(super) armed_at: Option<time::OffsetDateTime>,
    pub(super) removable_still_connected: bool,
}

/// Applies transient backoff state for a scheduled backup run; for `Schedule::OnConnect`, keeps
/// `(backup_id, armed_at)` armed while connected and within retry limits, or disarms and surfaces
/// a visible `RunStatus::Error` upon exhaustion (4th failure) or disconnect. Returns `true` when
/// the backup was paused while running so the caller removes the deferred `Pending` row.
pub(super) fn apply_transient_backoff_state(
    guard: &mut DaemonCore,
    ctx: &BackupClaimContext,
    run: &mut Run,
    outcome: &mut BackupPostExecOutcome,
    kind: BackoffKind,
    on_connect: OnConnectBackoffContext,
    finish_now: time::OffsetDateTime,
) -> bool {
    let mut rs = guard.load_backup_runtime_state(&ctx.backup.id);
    record_backup_backoff_failure(&mut rs, finish_now, Some(kind));
    let _ = guard.store_backup_runtime_state(&ctx.backup.id, &rs);

    if !matches!(ctx.backup.schedule, Schedule::OnConnect { .. }) {
        if kind == BackoffKind::Network {
            guard.probes.record_dest_availability(
                ctx.dest.id.clone(),
                DestinationAvailabilityDto {
                    destination_id: ctx.dest.id.as_str().to_string(),
                    reachable: false,
                    detail: run.summary_message().map(str::to_owned),
                    checked_at_unix: finish_now.unix_timestamp(),
                },
            );
        }
        return false;
    }

    let still_on_connect = guard
        .config
        .backup(&ctx.backup.id)
        .is_some_and(|b| matches!(b.schedule, Schedule::OnConnect { .. }));
    let global_pause = guard.global_pause_cached();
    let paused = is_pause_active(global_pause.as_ref(), finish_now)
        || is_pause_active(rs.pause.as_ref(), finish_now);
    let dest_connected = on_connect.removable_still_connected
        && guard.probes.removable_connected.get(&ctx.dest.id).copied() != Some(false);
    if kind == BackoffKind::Network && !dest_connected {
        guard.probes.record_dest_availability(
            ctx.dest.id.clone(),
            DestinationAvailabilityDto {
                destination_id: ctx.dest.id.as_str().to_string(),
                reachable: false,
                detail: run.summary_message().map(str::to_owned),
                checked_at_unix: finish_now.unix_timestamp(),
            },
        );
    }

    let can_retry = still_on_connect
        && !paused
        && !guard.stopping()
        && dest_connected
        && rs.backoff_attempt < BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT;
    if can_retry {
        let armed_at = on_connect
            .armed_at
            .unwrap_or_else(|| run.started_at())
            .min(finish_now);
        guard
            .ephemeral
            .armed_on_connect
            .insert(ctx.backup.id.clone(), armed_at);
        if kind == BackoffKind::Network {
            let _ = run.update_pending(PendingReason::Backoff, None);
            outcome.pending_reason = Some(PendingReason::Backoff);
        }
        false
    } else {
        guard.ephemeral.armed_on_connect.remove(&ctx.backup.id);
        if !paused && !guard.stopping() {
            let err_kind = match kind {
                BackoffKind::Lock => ErrorKind::Locked,
                BackoffKind::Network => ErrorKind::DestinationUnreachable,
            };
            outcome.final_status = RunStatus::Error;
            outcome.pending_reason = None;
            outcome.error_kind = Some(err_kind);
            let _ = run.finish_error(ctx.deps.clock.as_ref(), outcome.exit_code, Some(err_kind));
            false
        } else {
            paused
        }
    }
}

pub(super) struct FinalizeBackupArgs<'a> {
    pub(super) shared_worker: &'a Arc<Mutex<DaemonCore>>,
    pub(super) ctx: &'a BackupClaimContext,
    pub(super) run: &'a mut Run,
    pub(super) outcome: BackupPostExecOutcome,
    pub(super) on_connect: OnConnectBackoffContext,
    pub(super) secret_strs: &'a [&'a str],
    pub(super) logind_sleep_guard: Option<&'a mut LogindSleepInhibitor>,
    pub(super) conn_opt: Option<&'a Connection>,
}

fn update_backup_runtime_on_finish(
    guard: &mut DaemonCore,
    ctx: &BackupClaimContext,
    run: &mut Run,
    outcome: &mut BackupPostExecOutcome,
    on_connect: OnConnectBackoffContext,
    finish_now: time::OffsetDateTime,
) -> bool {
    if let Some(kind) = outcome.transient_backoff_kind {
        return apply_transient_backoff_state(
            guard, ctx, run, outcome, kind, on_connect, finish_now,
        );
    }
    if matches!(outcome.final_status, RunStatus::Ok | RunStatus::Warning) {
        let mut rs = guard.load_backup_runtime_state(&ctx.backup.id);
        scheduler::clear_backup_backoff(&mut rs);
        rs.last_overdue_notified_at = None;
        rs.overdue_anchor_at = Some(finish_now);
        let _ = guard.store_backup_runtime_state(&ctx.backup.id, &rs);
        if ctx.dest.is_removable_or_legacy_media() {
            let mut ds = guard.load_destination_maintenance_state(&ctx.dest.id);
            ds.last_connected_at = Some(finish_now);
            ds.last_unplugged_reminded_at = None;
            let _ = guard.store_destination_maintenance_state(&ctx.dest.id, &ds);
        }
    } else if (outcome.final_status == RunStatus::Error
        && outcome.exit_code.is_some()
        && !run_blocks_schedule(run, Transport::of(&ctx.dest.kind)))
        || (outcome.final_status == RunStatus::Cancelled
            && !guard.shutdown_flag.load(Ordering::SeqCst)
            && !matches!(ctx.backup.schedule, Schedule::OnConnect { .. }))
    {
        // Alert-only restic errors (neither transient nor blocking) and user cancels count
        // as handling the due slot: no restart before the next regular slot. Permanent
        // errors block anyway; pre-start failures (no exit code: source or destination
        // unavailable) stay retryable.
        let mut rs = guard.load_backup_runtime_state(&ctx.backup.id);
        mark_backup_slot_handled(&mut rs, finish_now);
        let _ = guard.store_backup_runtime_state(&ctx.backup.id, &rs);
    }
    false
}

pub(super) fn finalize_backup_run_state(
    args: FinalizeBackupArgs<'_>,
) -> Option<(Destination, MetaDispatchGuard)> {
    let FinalizeBackupArgs {
        shared_worker,
        ctx,
        run,
        mut outcome,
        on_connect,
        secret_strs,
        logind_sleep_guard,
        conn_opt,
    } = args;
    let run_id = run.id().clone();
    let succeeded = matches!(outcome.final_status, RunStatus::Ok | RunStatus::Warning);
    // Declared before `guard` so a panic unwind drops the mutex guard before `MetaDispatchGuard`.
    let mut recheck = None;
    let (state_dto, notif_settings, notif_sink) = {
        let mut guard = shared_worker.lock_unpoisoned();
        guard.claims.active_runs.remove(&run_id);
        if let Some(stale_count) = outcome.detected_stale_locks {
            guard
                .caches
                .dest_stale_locks
                .insert(ctx.dest.id.clone(), stale_count);
        }
        if let Some(pending) = outcome.primary_forget_state
            && let Err(err) = guard.set_pending_forget_cached(&ctx.backup.id, pending)
        {
            eprintln!(
                "kestic-daemon: failed to update pending_forget for {}: {err}",
                ctx.backup.id
            );
        }
        for other_id in &outcome.cleared_other_pending {
            if let Err(err) = guard.set_pending_forget_cached(other_id, false) {
                eprintln!("kestic-daemon: failed to clear pending_forget for {other_id}: {err}");
            }
        }

        let finish_now = ctx.deps.clock.now_utc();
        let clear_paused_pending = update_backup_runtime_on_finish(
            &mut guard,
            ctx,
            run,
            &mut outcome,
            on_connect,
            finish_now,
        );

        guard
            .caches
            .run_unreadable
            .insert(run_id.clone(), outcome.unreadable_items.clone());
        if let Err(err) = guard.upsert_run_cached(run, secret_strs) {
            eprintln!("kestic-daemon: failed to record finished run {run_id} in history: {err}");
        }
        if clear_paused_pending {
            let _ = guard.delete_pending_runs_cached(&ctx.backup.id);
        }
        if let Err(err) = guard
            .history
            .prune_logs_for_backup(&ctx.backup.id, ctx.deps.clock.as_ref())
        {
            eprintln!(
                "kestic-daemon: failed to prune old logs for backup {}: {err}",
                ctx.backup.id
            );
        }
        if succeeded {
            recheck =
                claim_post_backup_recheck(&mut guard, shared_worker, &ctx.backup.id, &ctx.dest.id);
        }
        if ctx.dest.is_removable_or_legacy_media() {
            if outcome.final_status == RunStatus::Ok {
                guard
                    .ephemeral
                    .pending_removable_safe_notice
                    .insert(ctx.dest.id.clone());
            } else {
                guard
                    .ephemeral
                    .pending_removable_safe_notice
                    .remove(&ctx.dest.id);
            }
        }
        (
            guard.push_tray_state(),
            guard.config.notifications.clone(),
            Arc::clone(&guard.notification_sink),
        )
    };

    if let Some(inh) = logind_sleep_guard {
        inh.release();
    }

    send_backup_finish_notification(ctx, run, &outcome, &notif_settings, notif_sink.as_ref());

    if let Some(conn) = conn_opt {
        emit_run_updated(conn, run);
        emit_status_changed(conn, &state_dto);
    }

    start_pending_restores(shared_worker, &ctx.dest.id);
    drain_queued_backups_async(shared_worker);
    recheck
}

fn send_backup_finish_notification(
    ctx: &BackupClaimContext,
    run: &Run,
    outcome: &BackupPostExecOutcome,
    notif_settings: &kestic_core::model::NotificationSettings,
    notification_sink: &dyn NotificationSink,
) {
    let run_id = run.id();
    let fix = run_recovery_action(
        run,
        Transport::of(&ctx.dest.kind),
        &outcome.unreadable_items,
    );
    match outcome.final_status {
        RunStatus::Error => {
            let summary = i18n(kestic_i18n::messages::BACKUP_FAILED).subs(&[&ctx.backup.name]);
            let body = outcome
                .raw_detail
                .clone()
                .unwrap_or_else(|| localized_failure_summary(&ResticFailureKind::GenericFailure));
            let _ = notification_sink.send_configured(
                notif_settings,
                KesticEvent::BackupFailed,
                &summary,
                &body,
                &failed_backup_actions(run_id.as_str(), ctx.backup.id.as_str(), fix),
            );
        }
        RunStatus::Warning => {
            let summary = i18n("%1: Backup finished with warning").subs(&[&ctx.backup.name]);
            let body = outcome.raw_detail.clone().unwrap_or_else(|| {
                localized_failure_summary(&ResticFailureKind::IncompleteSnapshot {
                    unreadable_items: Vec::new(),
                })
            });
            let _ = notification_sink.send_configured(
                notif_settings,
                KesticEvent::BackupWarning,
                &summary,
                &body,
                &warning_actions(run_id.as_str(), fix),
            );
        }
        _ => {}
    }
}
