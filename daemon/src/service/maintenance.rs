// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination maintenance (`pending_forget`, `prune`, `check`) and `StartAllBackups` orchestration.

use super::backup::finalize::record_retention;
use super::backup::runner::{
    load_dest_secrets, secret_strs, start_backup_async, upsert_pending_run_entry,
};
use super::destination::availability::{
    DestinationClaimGuard, apply_single_removable_probe, check_source_status_bounded,
    dispatch_uuid_mismatch_notices, drain_after_claim_release, drain_queued_backups_async,
    maybe_emit_removable_safe_notice, probe_removable_for_run, unlockable_stale_lock_count,
};
use super::error::{
    KesticServiceErr, backup_run_error_kind, localized_backup_run_error,
    localized_source_check_reason, manual_run_blocked_reason, run_error_detail, service_error_kind,
};
use super::restore::runner::start_pending_restores;
use super::run::supervision::{RunSupervision, SupervisionConfig};
use super::state::summary::{ActivatedRun, NewActiveRun};
use super::state::{DaemonCore, ResticDeps, probe_before_run};
use crate::dbus_api::{DestinationAvailabilityDto, SkippedBackupDto, StartAllResultDto};
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::i18n::{i18n, tr, tr_text};
use crate::monitors::LogindSleepInhibitor;
use crate::notifications::{KesticEvent, NotificationSink, maintenance_actions};
use kestic_core::backup::{
    BackupRunError, execute_retention, execute_untagged_retention, is_forget_lock_failure,
};
use kestic_core::clock::Clock;
use kestic_core::destination::{DestinationError, preflight_check_with_restic};
use kestic_core::maintenance::{
    detect_stale_locks, execute_check, execute_prune, parse_check_summary, parse_prune_freed_bytes,
};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, MaintenanceForget, MaintenanceStats,
    PendingReason, Run, RunStatus,
};
use kestic_core::mount::{MountInspector, SourceCheckResult, current_home_dir};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticRuntime, redact_secrets};
use kestic_core::run::errors::{destination_transport, run_blocks_schedule};
use kestic_core::run::log::kestic_error_line;
use kestic_core::schedule::scheduler::{
    self, evaluate_run_conditions, mark_maintenance_slot_handled,
    record_maintenance_backoff_failure,
};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::{ErrorKind, PendingReasonCode, SkipReason};
use kestic_i18n::messages::maintaining_message;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use time::OffsetDateTime;
use zbus::Connection;

/// Runs manual destination maintenance: catch-up retention (`forget`) for all backups marked
/// `pending_forget`, optional `untagged_retention`, `prune`, and `check`.
pub(crate) fn run_destination_maintenance_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<String, KesticServiceErr> {
    run_destination_maintenance_internal(shared, destination_id, true, true, false)
}

pub(super) fn run_scheduled_maintenance_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    run_prune: bool,
    run_check: bool,
) -> Result<String, KesticServiceErr> {
    run_destination_maintenance_internal(shared, destination_id, run_prune, run_check, true)
}

struct MaintenanceClaimContext {
    dest: Destination,
    deps: ResticDeps,
    supervision: SupervisionConfig,
    claim_guard: DestinationClaimGuard,
}

fn claim_maintenance_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    destination_id: &str,
    is_scheduled: bool,
) -> Result<MaintenanceClaimContext, KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    let dest = guard
        .config
        .destination(d_id)
        .cloned()
        .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
    if dest.read_only {
        return Err(KesticServiceErr::ReadOnlyDestination(
            dest.id.as_str().to_string(),
        ));
    }
    guard.claims.refuse_while_restoring(d_id)?;
    guard.claims.refuse_while_mounted(d_id)?;
    guard.refuse_while_key_flow(d_id)?;
    guard.claims.refuse_while_kit_testing(d_id)?;
    guard.refuse_while_meta(&dest)?;
    let claim_guard = guard.claim_exclusive_destination(shared, &dest, is_scheduled)?;
    Ok(MaintenanceClaimContext {
        dest,
        deps: guard.restic_deps(),
        supervision: guard.supervision_config(),
        claim_guard,
    })
}

fn handle_maintenance_preflight_failure(
    guard: &mut DaemonCore,
    claim_guard: &mut DestinationClaimGuard,
    d_id: &DestinationId,
    now: OffsetDateTime,
    is_scheduled: bool,
    err_msg: String,
) -> KesticServiceErr {
    if is_scheduled {
        let mut ds = guard.load_destination_maintenance_state(d_id);
        record_maintenance_backoff_failure(&mut ds, now);
        let _ = guard.store_destination_maintenance_state(d_id, &ds);
    }
    guard.release_claim(d_id, claim_guard);
    guard.push_state();
    KesticServiceErr::DestinationUnreachable(err_msg)
}

struct LaunchedMaintenanceRun {
    pending_backups: Vec<Backup>,
    run: Run,
    cancel: CancelHandle,
    conn_opt: Option<Connection>,
}

fn launch_maintenance_run_record(
    guard: &mut DaemonCore,
    claim_guard: &mut DestinationClaimGuard,
    d_id: &DestinationId,
    dest: &Destination,
) -> Result<LaunchedMaintenanceRun, KesticServiceErr> {
    // A restore that started while maintenance was being prepared keeps the destination: the
    // exclusive lock of `prune` would fail against its lock.
    if guard.claims.has_restore_on(d_id) || guard.claims.has_active_mount(d_id) {
        guard.release_claim(d_id, claim_guard);
        guard.push_state();
        return Err(KesticServiceErr::RestoreRunning(format!(
            "a restore from destination {d_id} runs or waits"
        )));
    }
    let pending_backups: Vec<Backup> = guard
        .config
        .backups
        .iter()
        .filter(|b| &b.destination_id == d_id && guard.is_pending_forget_cached(&b.id))
        .cloned()
        .collect();

    let run = match Run::new_maintenance(guard.clock.as_ref(), d_id.clone()) {
        Ok(r) => r,
        Err(e) => {
            guard.release_claim(d_id, claim_guard);
            guard.push_state();
            return Err(KesticServiceErr::Internal(e.to_string()));
        }
    };
    if let Err(e) = guard.upsert_run_cached(&run, &[]) {
        guard.release_claim(d_id, claim_guard);
        guard.push_state();
        return Err(KesticServiceErr::Internal(e.to_string()));
    }

    let ActivatedRun { cancel, conn_opt } = guard.activate_run(
        NewActiveRun {
            run: &run,
            backup_id: None,
            display_name: &dest.name,
            dest_id: d_id,
        },
        Some(claim_guard),
    );
    Ok(LaunchedMaintenanceRun {
        pending_backups,
        run,
        cancel,
        conn_opt,
    })
}

fn run_destination_maintenance_internal(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    run_prune: bool,
    run_check: bool,
    is_scheduled: bool,
) -> Result<String, KesticServiceErr> {
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;

    // Held until the run has ended, so the app-managed restic is not replaced between its
    // restic processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let mut ctx = claim_maintenance_destination(shared, &d_id, destination_id, is_scheduled)?;

    let (probe, resolved) = match probe_before_run(
        shared,
        &ctx.deps.provider,
        ctx.deps.secret_store.as_ref(),
        &d_id,
        &mut ctx.claim_guard,
    ) {
        Ok(ok) => ok,
        Err(err) => {
            drain_after_claim_release(shared, &d_id);
            return Err(err);
        }
    };
    run_lease.bind(&resolved.binary);
    let rem_probe = probe_removable_for_run(shared, &mut ctx.dest, ctx.deps.clock.now_unix_secs());
    let mut preflight_res = if let Some(ref probe) = rem_probe
        && !probe.availability.reachable
    {
        Err(DestinationError::Unreachable(
            probe
                .availability
                .detail
                .clone()
                .unwrap_or_else(|| "removable destination unavailable".to_string()),
        ))
    } else {
        preflight_check_with_restic(&ctx.dest, &ctx.deps.runtime(&resolved))
    };

    let launch_res = {
        let mut guard = shared.lock_unpoisoned();
        guard.record_probe(probe);
        if is_scheduled && guard.sleep_in_progress {
            guard.release_claim(&d_id, &mut ctx.claim_guard);
            guard.push_state();
            Err(KesticServiceErr::SleepInProgress)
        } else {
            let now = guard.clock.now_utc();
            // A server whose host key is unknown, changed or cannot be checked is reachable;
            // maintenance stops at the key and says why.
            let reachable: Result<(), &DestinationError> = match &preflight_res {
                Err(err) if !err.stops_before_restic() => Err(err),
                _ => Ok(()),
            };
            if let Some(probe) = rem_probe {
                let (notices, unreachable) =
                    apply_single_removable_probe(&mut guard, &d_id, probe, now, true);
                if let Some(detail) = unreachable {
                    preflight_res = Err(DestinationError::Unreachable(detail));
                }
                dispatch_uuid_mismatch_notices(
                    notices,
                    guard.config.notifications.clone(),
                    Arc::clone(&guard.notification_sink),
                );
            } else {
                let dto =
                    DestinationAvailabilityDto::from_probe(&d_id, &reachable, now.unix_timestamp());
                guard.probes.record_dest_availability(d_id.clone(), dto);
            }

            let host_key_failure = match preflight_res {
                Err(err) if err.stops_before_restic() => {
                    let b_err = BackupRunError::Destination(err);
                    Ok(Some((
                        backup_run_error_kind(&b_err),
                        localized_backup_run_error(&b_err),
                    )))
                }
                Err(err) => Err(handle_maintenance_preflight_failure(
                    &mut guard,
                    &mut ctx.claim_guard,
                    &d_id,
                    now,
                    is_scheduled,
                    err.to_string(),
                )),
                Ok(()) => Ok(None),
            };

            match host_key_failure {
                Err(err) => Err(err),
                Ok(hkf) => launch_maintenance_run_record(
                    &mut guard,
                    &mut ctx.claim_guard,
                    &d_id,
                    &ctx.dest,
                )
                .map(|launched| (launched, hkf)),
            }
        }
    };
    let (launched, host_key_failure) = match launch_res {
        Ok(ok) => ok,
        Err(err) => {
            drain_after_claim_release(shared, &d_id);
            super::removable::trigger_pending_removable_reprobe(shared, &d_id);
            return Err(err);
        }
    };

    let run_id_str = launched.run.id().as_str().to_string();
    let shared_worker = Arc::clone(shared);
    thread::spawn(move || {
        let _run_lease = run_lease;
        execute_maintenance_worker(MaintenanceWorkerArgs {
            shared_worker,
            ctx,
            resolved,
            pending_backups: launched.pending_backups,
            run: launched.run,
            cancel: launched.cancel,
            run_prune,
            run_check,
            is_scheduled,
            host_key_failure,
            conn_opt: launched.conn_opt,
        });
    });

    Ok(run_id_str)
}

struct MaintenanceWorkerArgs {
    shared_worker: Arc<Mutex<DaemonCore>>,
    ctx: MaintenanceClaimContext,
    resolved: ResolvedRestic,
    pending_backups: Vec<Backup>,
    run: Run,
    cancel: CancelHandle,
    run_prune: bool,
    run_check: bool,
    is_scheduled: bool,
    /// The run text when the SFTP host key is unknown or changed: the run ends at once, without
    /// restic.
    host_key_failure: Option<(ErrorKind, String)>,
    conn_opt: Option<Connection>,
}

struct MaintenanceOpOutcome {
    cleared_ids: Vec<BackupId>,
    forget_failed: bool,
    prune_or_check_failed: bool,
    prune_succeeded_at: Option<OffsetDateTime>,
    check_succeeded_at: Option<OffsetDateTime>,
    detected_stale_locks: Option<usize>,
    last_exit: i32,
    combined_logs: Vec<String>,
    failure_detail: Option<String>,
    error_kind: Option<ErrorKind>,
    stats: MaintenanceStats,
    /// Stopped at an unknown or changed SFTP host key: a permanent error, no retry.
    host_key_failure: bool,
}

impl MaintenanceOpOutcome {
    fn empty() -> Self {
        Self {
            cleared_ids: Vec::new(),
            forget_failed: false,
            prune_or_check_failed: false,
            prune_succeeded_at: None,
            check_succeeded_at: None,
            detected_stale_locks: None,
            last_exit: 0,
            combined_logs: Vec::new(),
            failure_detail: None,
            error_kind: None,
            stats: MaintenanceStats::default(),
            host_key_failure: false,
        }
    }
}

fn execute_maintenance_worker(args: MaintenanceWorkerArgs) {
    let MaintenanceWorkerArgs {
        shared_worker,
        ctx,
        resolved,
        pending_backups,
        mut run,
        cancel,
        run_prune,
        run_check,
        is_scheduled,
        host_key_failure,
        conn_opt,
    } = args;

    let mut supervision = RunSupervision::start(
        &ctx.supervision,
        &tr(&maintaining_message(&ctx.dest.name)),
        &cancel,
    );

    let run_id = run.id().clone();
    let runtime = ctx.deps.runtime(&resolved);

    let secrets_owned = load_dest_secrets(&ctx.dest, ctx.deps.secret_store.as_ref());
    let secret_strs = secret_strs(&secrets_owned);

    let dir_guard = crate::removable_drives::RemovableDirGuard::open(&ctx.dest);
    let mut ops = match host_key_failure {
        Some((kind, text)) => MaintenanceOpOutcome {
            prune_or_check_failed: true,
            last_exit: 1,
            failure_detail: Some(text),
            error_kind: Some(kind),
            host_key_failure: true,
            ..MaintenanceOpOutcome::empty()
        },
        None => run_maintenance_operations(
            MaintenanceOpsInput {
                dest: &ctx.dest,
                runtime: &runtime,
                pending_backups: &pending_backups,
                cancel: &cancel,
                clock: ctx.deps.clock.as_ref(),
                secret_strs: &secret_strs,
                run_prune,
                run_check,
            },
            &mut run,
        ),
    };
    supervision.stop_cancel_watcher();

    let interruption = shared_worker.lock_unpoisoned().run_interruption(&run_id);

    let log_path = super::run::supervision::write_run_log_best_effort(
        &shared_worker,
        &run_id,
        &ops.combined_logs,
        &secret_strs,
        "maintenance",
    );
    run.set_log_path(log_path);

    let status = if interruption.is_some() {
        RunStatus::Interrupted
    } else if cancel.is_cancelled() {
        RunStatus::Cancelled
    } else if ops.prune_or_check_failed {
        RunStatus::Error
    } else if ops.forget_failed {
        RunStatus::Warning
    } else {
        RunStatus::Ok
    };
    let interruption_reason = if let Some(cause) = interruption {
        run.set_summary_message(Some(cause.summary()));
        Some(cause.reason())
    } else {
        if run.summary_message().is_none() {
            run.set_summary_message(ops.failure_detail.take());
        }
        None
    };
    let _ = run.set_maintenance_stats(std::mem::take(&mut ops.stats));
    super::run::supervision::finish_run_with_status(
        &mut run,
        ctx.deps.clock.as_ref(),
        status,
        Some(ops.last_exit),
        ops.error_kind,
        interruption_reason,
        "maintenance",
    );
    supervision.terminate_job_view(status, run.summary_message().unwrap_or(""));
    drop(dir_guard);

    finalize_maintenance_run_state(MaintenanceFinalizeInput {
        shared_worker: &shared_worker,
        ctx: &ctx,
        run,
        ops: &ops,
        status,
        is_scheduled,
        secret_strs: &secret_strs,
        logind_sleep_guard: supervision.logind.as_mut(),
        conn_opt: conn_opt.as_ref(),
    });
}

#[derive(Clone, Copy)]
struct MaintenanceOpsInput<'a> {
    dest: &'a Destination,
    runtime: &'a ResticRuntime<'a>,
    pending_backups: &'a [Backup],
    cancel: &'a CancelHandle,
    clock: &'a dyn Clock,
    secret_strs: &'a [&'a str],
    run_prune: bool,
    run_check: bool,
}

#[derive(Clone, Copy)]
struct RetentionStepOutcome<'a> {
    last: &'a kestic_core::restic::ResticExecutionResult,
    error: Option<&'a kestic_core::backup::BackupRunError>,
    succeeded: bool,
    removed_count: Option<u64>,
}

fn record_retention_failure_or_success(
    step: RetentionStepOutcome<'_>,
    backup_id: Option<&BackupId>,
    input: &MaintenanceOpsInput<'_>,
    out: &mut MaintenanceOpOutcome,
) {
    let res = step.last;
    if !step.succeeded || (!out.forget_failed && !out.prune_or_check_failed) {
        out.last_exit = res.exit_code;
    }
    if let Some(err) = step.error {
        out.last_exit = 1;
        let msg = redact_secrets(&run_error_detail(err), input.secret_strs);
        out.failure_detail = Some(msg.clone());
        out.combined_logs
            .push(kestic_error_line(input.clock.now_utc(), &msg));
    }
    if step.succeeded {
        out.detected_stale_locks = Some(0);
        if out.error_kind == Some(ErrorKind::Locked) {
            out.error_kind = None;
            if out.last_exit == 11 {
                out.last_exit = 0;
            }
        }
        if let Some(id) = backup_id {
            out.cleared_ids.push(id.clone());
            out.stats.forgets.push(MaintenanceForget {
                backup_id: id.clone(),
                removed_snapshots: step.removed_count,
            });
        }
    } else {
        out.forget_failed = true;
        out.error_kind = Some(
            if res.presentation.kind == kestic_core::restic::ResticFailureKind::AppendOnly {
                out.failure_detail = Some(tr(&ErrorKind::AppendOnly.message(None, false)));
                ErrorKind::AppendOnly
            } else if res.presentation.kind == kestic_core::restic::ResticFailureKind::None {
                ErrorKind::RetentionPending
            } else {
                res.presentation.kind.error_kind()
            },
        );
        if is_forget_lock_failure(res)
            && let Ok(lock_class) = detect_stale_locks(input.dest, input.runtime, &[])
        {
            out.detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
        }
    }
}

fn record_retention_err(
    err: &kestic_core::backup::BackupRunError,
    input: &MaintenanceOpsInput<'_>,
    out: &mut MaintenanceOpOutcome,
) {
    out.forget_failed = true;
    out.last_exit = 1;
    out.error_kind = Some(backup_run_error_kind(err));
    let msg = redact_secrets(&run_error_detail(err), input.secret_strs);
    out.failure_detail = Some(msg.clone());
    out.combined_logs
        .push(kestic_error_line(input.clock.now_utc(), &msg));
}

/// Outcome of a standalone `prune` step executed after snapshot deletion or foreign cleanup.
pub(super) struct StandalonePruneOutcome {
    pub(super) last_exit: i32,
    pub(super) failed: bool,
    pub(super) error_kind: Option<ErrorKind>,
    pub(super) failure_detail: Option<String>,
    pub(super) pruned: bool,
    pub(super) freed_bytes: Option<u64>,
    pub(super) prune_succeeded_at: Option<OffsetDateTime>,
    pub(super) detected_stale_locks: Option<usize>,
}

/// Runs `restic prune`, appends its command and timed logs to `run`/`combined_logs`, and returns
/// the classified outcome.
pub(super) fn run_standalone_prune_step(
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: &CancelHandle,
    secret_strs: &[&str],
    clock: &dyn Clock,
    run: &mut Run,
    combined_logs: &mut Vec<String>,
) -> StandalonePruneOutcome {
    let mut out = StandalonePruneOutcome {
        last_exit: 0,
        failed: false,
        error_kind: None,
        failure_detail: None,
        pruned: false,
        freed_bytes: None,
        prune_succeeded_at: None,
        detected_stale_locks: None,
    };
    match execute_prune(dest, runtime, Some(cancel), &[]) {
        Ok(res) => {
            run.push_command(res.command_record.clone());
            combined_logs.extend(res.timed_log_lines());
            out.last_exit = res.exit_code;
            if res.presentation.kind == kestic_core::restic::ResticFailureKind::AppendOnly {
                out.failed = true;
                out.error_kind = Some(ErrorKind::AppendOnly);
                out.failure_detail = Some(tr(&ErrorKind::AppendOnly.message(None, false)));
            } else if res.exit_code == 0 {
                out.pruned = true;
                out.freed_bytes = parse_prune_freed_bytes(&res.log_lines);
                out.prune_succeeded_at = Some(clock.now_utc());
                out.detected_stale_locks = Some(0);
            } else if !cancel.is_cancelled() {
                out.failed = true;
                out.error_kind = Some(res.presentation.kind.error_kind());
                out.failure_detail = Some(redact_secrets(
                    &res.presentation.detail_or_summary(),
                    secret_strs,
                ));
                if (res.exit_code == 11
                    || res.presentation.kind
                        == kestic_core::restic::ResticFailureKind::RepositoryLocked)
                    && let Ok(lock_class) = detect_stale_locks(dest, runtime, &[])
                {
                    out.detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
                }
            }
        }
        Err(err) => {
            if !cancel.is_cancelled() {
                out.failed = true;
                out.last_exit = 1;
                out.error_kind = Some(backup_run_error_kind(&err));
                let msg = redact_secrets(&run_error_detail(&err), secret_strs);
                out.failure_detail = Some(msg.clone());
                combined_logs.push(kestic_error_line(clock.now_utc(), &msg));
            }
        }
    }
    out
}

fn run_maintenance_operations(
    input: MaintenanceOpsInput<'_>,
    run: &mut Run,
) -> MaintenanceOpOutcome {
    let MaintenanceOpsInput {
        dest,
        runtime,
        pending_backups,
        cancel,
        run_prune,
        run_check,
        ..
    } = input;
    let mut out = MaintenanceOpOutcome::empty();

    for b in pending_backups {
        if cancel.is_cancelled() {
            break;
        }
        match execute_retention(b, dest, runtime, Some(cancel), &[]) {
            Ok(retention) => {
                record_retention(&retention, run, &mut out.combined_logs);
                record_retention_failure_or_success(
                    RetentionStepOutcome {
                        last: retention.last(),
                        error: retention.error.as_ref(),
                        succeeded: retention.succeeded(),
                        removed_count: retention.removed_count(),
                    },
                    Some(&b.id),
                    &input,
                    &mut out,
                );
            }
            Err(err) => record_retention_err(&err, &input, &mut out),
        }
    }

    if dest.untagged_retention.enabled && !cancel.is_cancelled() {
        match execute_untagged_retention(dest, runtime, Some(cancel), &[]) {
            Ok(Some(retention)) => {
                run.push_command(retention.plan.command_record.clone());
                out.combined_logs.extend(retention.plan.timed_log_lines());
                for f in &retention.forgets {
                    run.push_command(f.command_record.clone());
                    out.combined_logs.extend(f.timed_log_lines());
                }
                record_retention_failure_or_success(
                    RetentionStepOutcome {
                        last: retention.last(),
                        error: retention.error.as_ref(),
                        succeeded: retention.succeeded(),
                        removed_count: None,
                    },
                    None,
                    &input,
                    &mut out,
                );
            }
            Ok(None) => {}
            Err(err) => record_retention_err(&err, &input, &mut out),
        }
    }

    if run_prune && !cancel.is_cancelled() {
        run_single_maintenance_step(
            execute_prune(dest, runtime, Some(cancel), &[]),
            &input,
            run,
            &mut out,
            true,
        );
    }

    if run_check && !cancel.is_cancelled() {
        run_single_maintenance_step(
            execute_check(dest, runtime, Some(cancel), &[]),
            &input,
            run,
            &mut out,
            false,
        );
    }

    out
}

fn run_single_maintenance_step(
    res: Result<kestic_core::restic::ResticExecutionResult, kestic_core::backup::BackupRunError>,
    input: &MaintenanceOpsInput<'_>,
    run: &mut Run,
    out: &mut MaintenanceOpOutcome,
    is_prune: bool,
) {
    match res {
        Ok(step_res) => {
            run.push_command(step_res.command_record.clone());
            out.combined_logs.extend(step_res.timed_log_lines());
            if (!out.prune_or_check_failed && !out.forget_failed) || step_res.exit_code != 0 {
                out.last_exit = step_res.exit_code;
            }
            if !is_prune {
                out.stats.check = parse_check_summary(&step_res.log_lines);
            }
            if step_res.exit_code == 0 {
                let ts = Some(input.clock.now_utc());
                out.detected_stale_locks = Some(0);
                if out.error_kind == Some(ErrorKind::Locked) {
                    out.error_kind = None;
                    if out.last_exit == 11 {
                        out.last_exit = 0;
                    }
                }
                if is_prune {
                    out.prune_succeeded_at = ts;
                    out.stats.pruned = true;
                    out.stats.freed_bytes = parse_prune_freed_bytes(&step_res.log_lines);
                } else {
                    out.check_succeeded_at = ts;
                    out.stats.checked = true;
                }
            } else if !input.cancel.is_cancelled() {
                if is_prune
                    && step_res.presentation.kind
                        == kestic_core::restic::ResticFailureKind::AppendOnly
                {
                    out.forget_failed = true;
                    out.detected_stale_locks = Some(0);
                    out.error_kind = Some(ErrorKind::AppendOnly);
                    out.failure_detail = Some(tr(&ErrorKind::AppendOnly.message(None, false)));
                } else {
                    out.prune_or_check_failed = true;
                    out.error_kind = Some(step_res.presentation.kind.error_kind());
                    let detail = redact_secrets(
                        &step_res.presentation.detail_or_summary(),
                        input.secret_strs,
                    );
                    out.failure_detail = Some(detail);
                    if step_res.exit_code == 11
                        && let Ok(lock_class) = detect_stale_locks(input.dest, input.runtime, &[])
                    {
                        out.detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
                    }
                }
            }
        }
        Err(err) => {
            if !input.cancel.is_cancelled() {
                out.prune_or_check_failed = true;
                out.last_exit = 1;
                out.error_kind = Some(backup_run_error_kind(&err));
                let msg = redact_secrets(&run_error_detail(&err), input.secret_strs);
                out.failure_detail = Some(msg.clone());
                out.combined_logs
                    .push(kestic_error_line(input.clock.now_utc(), &msg));
            }
        }
    }
}

struct MaintenanceFinalizeInput<'a> {
    shared_worker: &'a Arc<Mutex<DaemonCore>>,
    ctx: &'a MaintenanceClaimContext,
    run: Run,
    ops: &'a MaintenanceOpOutcome,
    status: RunStatus,
    is_scheduled: bool,
    secret_strs: &'a [&'a str],
    logind_sleep_guard: Option<&'a mut LogindSleepInhibitor>,
    conn_opt: Option<&'a Connection>,
}

fn finalize_maintenance_run_state(input: MaintenanceFinalizeInput<'_>) {
    let MaintenanceFinalizeInput {
        shared_worker,
        ctx,
        run,
        ops,
        status,
        is_scheduled,
        secret_strs,
        logind_sleep_guard,
        conn_opt,
    } = input;
    let run_id = run.id().clone();
    let (state_dto, notif_settings, notif_sink, maint_backoff_attempt) = {
        let mut guard = shared_worker.lock_unpoisoned();
        guard.claims.active_runs.remove(&run_id);
        if let Some(stale_count) = ops.detected_stale_locks {
            guard
                .caches
                .dest_stale_locks
                .insert(ctx.dest.id.clone(), stale_count);
        }
        for id in &ops.cleared_ids {
            if let Err(err) = guard.set_pending_forget_cached(id, false) {
                eprintln!(
                    "kestic-daemon: failed to clear pending_forget for {id} in maintenance: {err}"
                );
            }
        }
        let recorded_attempt = update_maintenance_state_after_run(&mut guard, ctx, ops, status);
        if let Err(err) = guard.upsert_run_cached(&run, secret_strs) {
            eprintln!("kestic-daemon: failed to record maintenance run {run_id} in history: {err}");
        }
        if status != RunStatus::Ok {
            guard
                .ephemeral
                .pending_removable_safe_notice
                .remove(&ctx.dest.id);
        }
        (
            guard.push_tray_state(),
            guard.config.notifications.clone(),
            Arc::clone(&guard.notification_sink),
            recorded_attempt,
        )
    };

    if let Some(inh) = logind_sleep_guard {
        inh.release();
    }

    if status == RunStatus::Error && (!is_scheduled || maint_backoff_attempt == 1) {
        notify_maintenance_failed(notif_sink.as_ref(), &notif_settings, &ctx.dest.name, &run);
    }

    if let Some(conn) = conn_opt {
        emit_run_updated(conn, &run);
        emit_status_changed(conn, &state_dto);
    }

    start_pending_restores(shared_worker, &ctx.dest.id);
    drain_queued_backups_async(shared_worker);
    maybe_emit_removable_safe_notice(shared_worker, &ctx.dest.id);
    super::removable::trigger_pending_removable_reprobe(shared_worker, &ctx.dest.id);
}

pub(super) fn notify_maintenance_failed(
    notification_sink: &dyn NotificationSink,
    notif_settings: &kestic_core::model::NotificationSettings,
    dest_name: &str,
    run: &Run,
) {
    let summary = i18n(kestic_i18n::messages::MAINTENANCE_FAILED).subs(&[dest_name]);
    let body = run
        .summary_message()
        .map_or_else(|| i18n("Maintenance failed").to_string(), str::to_owned);
    let _ = notification_sink.send_configured(
        notif_settings,
        KesticEvent::MaintenanceFailed,
        &summary,
        &body,
        &maintenance_actions(run.id().as_str()),
    );
}

/// Updates prune/check timestamps and the maintenance backoff after a finished run; returns the
/// recorded backoff attempt (0 if none).
///
/// A failed `forget` counts as a failed attempt even though the run ends `Warning`:
/// `pending_forget` stays set, so without backoff the scheduler would re-run it every tick.
/// A user cancel marks the due work as handled until the next regular prune/check slot. An
/// unknown or changed SFTP host key records no backoff: it is a permanent error.
fn update_maintenance_state_after_run(
    guard: &mut DaemonCore,
    ctx: &MaintenanceClaimContext,
    ops: &MaintenanceOpOutcome,
    status: RunStatus,
) -> u32 {
    let mut ds = guard.load_destination_maintenance_state(&ctx.dest.id);
    if let Some(ts) = ops.prune_succeeded_at {
        ds.last_prune_at = Some(ts);
    }
    if let Some(ts) = ops.check_succeeded_at {
        ds.last_check_at = Some(ts);
    }
    let finish_now = ctx.deps.clock.now_utc();
    let mut recorded_attempt = 0u32;
    let failed_attempt =
        status == RunStatus::Error || (status == RunStatus::Warning && ops.forget_failed);
    if ops.host_key_failure {
        // No retry: the scheduler waits for a run without this error; the alert comes once.
        recorded_attempt = 1;
    } else if failed_attempt {
        record_maintenance_backoff_failure(&mut ds, finish_now);
        recorded_attempt = ds.maintenance_backoff_attempt;
    } else if matches!(status, RunStatus::Ok | RunStatus::Warning) {
        scheduler::clear_maintenance_backoff(&mut ds);
    } else if status == RunStatus::Cancelled && !guard.shutdown_flag.load(Ordering::SeqCst) {
        mark_maintenance_slot_handled(&mut ds, finish_now);
    }
    let _ = guard.store_destination_maintenance_state(&ctx.dest.id, &ds);
    recorded_attempt
}

struct StartAllCandidate {
    backup: Backup,
    has_error: bool,
    error_kind: Option<ErrorKind>,
    /// Daemon-language cause of the permanent error (run history only).
    error_text: Option<String>,
    mount_inspector: Arc<dyn MountInspector>,
    /// Daemon-language «Condition not met: …» while run conditions are unmet.
    unmet_text: Option<String>,
}

struct StartAllEntry {
    backup: Backup,
    has_error: bool,
    error_kind: Option<ErrorKind>,
    error_text: Option<String>,
    source_status: SourceCheckResult,
    unmet_text: Option<String>,
}

struct StartAllDispatchOutcome {
    started_run_ids: Vec<String>,
    queued_backup_ids: Vec<String>,
    queued_entries: Vec<Backup>,
    skipped: Vec<SkippedBackupDto>,
    skipped_history_entries: Vec<(Backup, SkipReason, String)>,
}

pub(crate) fn start_all_backups_async(shared: &Arc<Mutex<DaemonCore>>) -> StartAllResultDto {
    // While the daemon stops, nothing starts, waits in the queue or is written down as skipped.
    if shared.lock_unpoisoned().stopping() {
        return StartAllResultDto {
            started_run_ids: Vec::new(),
            skipped: Vec::new(),
            queued_backup_ids: Vec::new(),
        };
    }
    let entries = collect_start_all_entries(shared);
    // Pre-enqueue sibling Start entries sharing a destination before dispatching the first one,
    // so an early-finishing backup never sees an empty queue before the loop reaches the sibling.
    {
        let mut seen_dests = std::collections::HashSet::new();
        let mut guard = shared.lock_unpoisoned();
        for entry in &entries {
            if !entry.has_error
                && entry.source_status.is_ok()
                && entry.unmet_text.is_none()
                && !seen_dests.insert(entry.backup.destination_id.clone())
            {
                guard.ephemeral.enqueue_backup(entry.backup.id.clone());
            }
        }
    }
    let outcome = dispatch_start_all_entries(shared, entries);
    record_start_all_pending_and_skipped(
        shared,
        outcome.queued_entries,
        outcome.skipped_history_entries,
    );

    if !outcome.queued_backup_ids.is_empty() {
        let shared_drain = Arc::clone(shared);
        thread::spawn(move || {
            drain_queued_backups_async(&shared_drain);
        });
    }

    StartAllResultDto {
        started_run_ids: outcome.started_run_ids,
        skipped: outcome.skipped,
        queued_backup_ids: outcome.queued_backup_ids,
    }
}

fn collect_start_all_entries(shared: &Arc<Mutex<DaemonCore>>) -> Vec<StartAllEntry> {
    let candidates: Vec<StartAllCandidate> = {
        let guard = shared.lock_unpoisoned();
        let (state_dto, _) = guard.build_state_and_tray();
        state_dto
            .backups
            .into_iter()
            .filter(|s| {
                !guard
                    .config
                    .destination(&s.backup.destination_id)
                    .is_some_and(|d| d.read_only)
            })
            .map(|s| {
                let unmet = evaluate_run_conditions(&s.backup.run_conditions, &guard.system_env);
                let unmet_text =
                    (!unmet.is_empty()).then(|| guard.localized_unmet_conditions(&unmet));
                let has_error = guard
                    .caches
                    .last_finished_backup_run(&s.backup.id)
                    .is_some_and(|r| {
                        run_blocks_schedule(
                            r,
                            destination_transport(&guard.config, &s.backup.destination_id),
                        )
                    });
                StartAllCandidate {
                    backup: s.backup,
                    has_error,
                    error_text: s
                        .error_kind
                        .map(|k| tr(&k.message(s.error_exit_code, false))),
                    error_kind: s.error_kind,
                    mount_inspector: Arc::clone(&guard.mount_inspector),
                    unmet_text,
                }
            })
            .collect()
    };

    let home = current_home_dir();
    candidates
        .into_iter()
        .map(|c| {
            let source_status =
                check_source_status_bounded(&c.backup, home.as_deref(), &c.mount_inspector);
            StartAllEntry {
                backup: c.backup,
                has_error: c.has_error,
                error_kind: c.error_kind,
                error_text: c.error_text,
                source_status,
                unmet_text: c.unmet_text,
            }
        })
        .collect()
}

fn dispatch_start_all_entries(
    shared: &Arc<Mutex<DaemonCore>>,
    entries: Vec<StartAllEntry>,
) -> StartAllDispatchOutcome {
    let mut started_run_ids = Vec::new();
    let mut queued_backup_ids = Vec::new();
    let mut queued_entries: Vec<Backup> = Vec::new();
    let mut skipped = Vec::new();
    let mut skipped_history_entries: Vec<(Backup, SkipReason, String)> = Vec::new();
    let mut skip = |backup: Backup, skip: SkippedBackupDto, text: String| {
        skipped_history_entries.push((backup, skip.reason, text));
        skipped.push(skip);
    };

    for StartAllEntry {
        backup,
        has_error,
        error_kind,
        error_text,
        source_status,
        unmet_text,
    } in entries
    {
        let id = backup.id.as_str().to_string();
        let dto = |reason, error_kind, error_detail| SkippedBackupDto {
            backup_id: id.clone(),
            backup_name: backup.name.clone(),
            reason,
            error_kind,
            error_detail,
        };
        if has_error {
            let text =
                error_text.unwrap_or_else(|| tr_text(&SkipReason::PermanentError.text(None, None)));
            let skipped_dto = dto(SkipReason::PermanentError, error_kind, None);
            skip(backup, skipped_dto, text);
            continue;
        }
        if !source_status.is_ok() {
            let skipped_dto = dto(SkipReason::SourceUnavailable, None, None);
            skip(
                backup,
                skipped_dto,
                localized_source_check_reason(&source_status),
            );
            continue;
        }
        if let Some(text) = unmet_text {
            let skipped_dto = dto(SkipReason::ConditionNotMet, None, None);
            skip(backup, skipped_dto, text);
            continue;
        }
        if let Err(err) = shared
            .lock_unpoisoned()
            .claims
            .refuse_while_key_flow(&backup.destination_id)
        {
            let skipped_dto = dto(
                SkipReason::Error,
                Some(service_error_kind(&err)),
                Some(err.to_string()),
            );
            skip(backup, skipped_dto, err.to_string());
            continue;
        }
        match start_backup_async(shared, &id) {
            Ok(run_id) => started_run_ids.push(run_id),
            Err(KesticServiceErr::AlreadyRunning(msg)) => {
                if shared
                    .lock_unpoisoned()
                    .claims
                    .refuse_while_key_flow(&backup.destination_id)
                    .is_err()
                {
                    let err = KesticServiceErr::AlreadyRunning(msg);
                    let skipped_dto = dto(
                        SkipReason::Error,
                        Some(service_error_kind(&err)),
                        Some(err.to_string()),
                    );
                    skip(backup, skipped_dto, err.to_string());
                } else {
                    queued_backup_ids.push(id);
                    queued_entries.push(backup);
                }
            }
            Err(err) => {
                let (skipped_dto, text) = match manual_run_blocked_reason(&err) {
                    Some(reason) => (
                        dto(SkipReason::from(reason), None, None),
                        tr(&reason.message(None)),
                    ),
                    None => (
                        dto(
                            SkipReason::Error,
                            Some(service_error_kind(&err)),
                            Some(err.to_string()),
                        ),
                        err.to_string(),
                    ),
                };
                skip(backup, skipped_dto, text);
            }
        }
    }

    StartAllDispatchOutcome {
        started_run_ids,
        queued_backup_ids,
        queued_entries,
        skipped,
        skipped_history_entries,
    }
}

fn record_start_all_pending_and_skipped(
    shared: &Arc<Mutex<DaemonCore>>,
    queued_entries: Vec<Backup>,
    skipped_history_entries: Vec<(Backup, SkipReason, String)>,
) {
    if skipped_history_entries.is_empty() && queued_entries.is_empty() {
        return;
    }
    let (conn_opt, state_dto) = {
        let mut guard = shared.lock_unpoisoned();
        for backup in queued_entries {
            guard.ephemeral.enqueue_backup(backup.id.clone());
            let msg = tr(&PendingReasonCode::Queue.waiting_message(""));
            upsert_pending_run_entry(&mut guard, &backup, PendingReason::Queued, msg);
        }
        for (backup, reason, reason_text) in skipped_history_entries {
            let note = i18n("Skipped by ‘Back Up All Now’: %1").subs(&[&reason_text]);
            match reason {
                SkipReason::SourceUnavailable => upsert_pending_run_entry(
                    &mut guard,
                    &backup,
                    PendingReason::SourceUnavailable,
                    note,
                ),
                SkipReason::DestinationUnreachable => upsert_pending_run_entry(
                    &mut guard,
                    &backup,
                    PendingReason::DestinationUnreachable,
                    note,
                ),
                SkipReason::ConditionNotMet => upsert_pending_run_entry(
                    &mut guard,
                    &backup,
                    PendingReason::ConditionNotMet,
                    note,
                ),
                SkipReason::PermanentError | SkipReason::Error => {
                    if let Ok(mut meta_run) =
                        Run::new_meta(guard.clock.as_ref(), backup.destination_id.clone(), None)
                    {
                        meta_run
                            .set_summary_message(Some(i18n("%1: %2").subs(&[&backup.name, &note])));
                        let _ = meta_run.finish_warning(guard.clock.as_ref(), None, None);
                        let _ = guard.upsert_run_cached(&meta_run, &[]);
                    }
                }
            }
        }
        let state_dto = guard.push_tray_state();
        (guard.conn.clone(), state_dto)
    };
    if let Some(conn) = &conn_opt {
        emit_status_changed(conn, &state_dto);
    }
}
