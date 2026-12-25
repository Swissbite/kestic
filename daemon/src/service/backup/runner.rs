// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Asynchronous backup execution, preflight checks, progress reporting, forget catch-up, and run finalization.

use crate::dbus_api::DestinationAvailabilityDto;
use crate::dbus_server::{emit_manual_run_blocked, emit_run_updated, emit_status_changed};
use crate::i18n::{DaemonTimeFormat, i18n, tr};
use crate::job_view::JobViewHandle;
use crate::monitors::LogindSleepInhibitor;
use crate::notifications::{
    KesticEvent, failed_backup_actions, send_configured_notification, send_event_notification,
    warning_actions,
};
use crate::service::destination::availability::{
    DestinationClaimGuard, apply_single_removable_probe, check_source_status_bounded,
    dispatch_uuid_mismatch_notices, drain_queued_backups_async, maybe_emit_removable_safe_notice,
    probe_removable_for_run, unlockable_stale_lock_count,
};
use crate::service::error::parse_backup_id;
use crate::service::error::{
    KesticServiceErr, backup_run_error_kind, localized_backup_run_error, localized_failure_summary,
    localized_source_check_reason,
};
use crate::service::meta::{MetaDispatchGuard, claim_post_backup_recheck, run_post_backup_recheck};
use crate::service::removable::trigger_pending_removable_reprobe;
use crate::service::restore::runner::start_pending_restores;
use crate::service::run::progress::{publish_run_progress, should_publish_error};
use crate::service::run::supervision::{
    JobViewProgress, RunSupervision, SupervisionConfig, update_job_view, write_run_log_best_effort,
};
use crate::service::state::summary::{ActivatedRun, NewActiveRun};
use crate::service::state::{DaemonCore, Interruption, ResticDeps, STOPPING, probe_before_run};
use kestic_core::backup::progress::{BackupProgress, BackupProgressTracker};
use kestic_core::backup::{
    BackupExecutionContext, BackupRunError, RetentionRun, execute_backup_after_host_key_check,
    execute_retention, is_forget_lock_failure,
};
use kestic_core::clock::Clock;
use kestic_core::destination::{DestinationError, preflight_check_with_restic};
use kestic_core::maintenance::detect_stale_locks_after_host_key_check;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, PendingReason, Run, RunId, RunStatus, Schedule,
};
use kestic_core::mount::{MountInspector, SourceCheckResult, current_home_dir};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{
    CancelHandle, ResticExecutionResult, ResticFailureKind, ResticRuntime, ResticStatusMessage,
    ResticStreamEvent, Transport, redact_secrets,
};
use kestic_core::run::errors::{
    run_blocks_schedule, run_recovery_action, unreadable_items_from_lines,
};
use kestic_core::run::history::BackoffKind;
use kestic_core::run::log::kestic_error_line;
use kestic_core::schedule::scheduler::{
    self, BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT, SystemEnvironment, UnmetPrecondition,
    evaluate_run_conditions, is_pause_active, mark_backup_slot_handled,
    record_backup_backoff_failure,
};
use kestic_core::secrets::SecretKind;
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::slot_time;
use kestic_i18n::codes::{BlockedReason, ErrorKind, RunKindCode};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use zbus::Connection;

pub(in crate::service) fn upsert_pending_run_entry(
    guard: &mut DaemonCore,
    backup: &Backup,
    reason: PendingReason,
    summary_message: String,
) {
    let existing_pending = guard
        .caches
        .runs
        .iter()
        .find(|r| r.is_backup_run_of(&backup.id) && r.status() == RunStatus::Pending)
        .cloned();
    if let Some(mut existing) = existing_pending {
        if existing.pending_reason() == Some(reason)
            && existing.summary_message() == Some(summary_message.as_str())
        {
            return;
        }
        let _ = existing.update_pending(reason, Some(summary_message));
        let _ = guard.upsert_run_cached(&existing, &[]);
        return;
    }
    if let Ok(mut run) = Run::new_pending_backup(guard.clock.as_ref(), backup, reason) {
        run.set_summary_message(Some(summary_message));
        let _ = guard.upsert_run_cached(&run, &[]);
    }
}

/// Starts a backup manually (enforcing `RunConditions`).
pub(crate) fn start_backup_async(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &str,
) -> Result<String, KesticServiceErr> {
    start_backup_internal(shared, backup_id, false, false)
}

/// Starts a backup manually overriding unmet `RunConditions` for this single run.
pub(crate) fn start_backup_override_async(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &str,
) -> Result<String, KesticServiceErr> {
    start_backup_internal(shared, backup_id, true, false)
}

/// Starts a scheduled backup triggered by the scheduler.
pub(in crate::service) fn start_scheduled_backup_async(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &str,
) -> Result<String, KesticServiceErr> {
    start_backup_internal(shared, backup_id, false, true)
}

struct BackupClaimContext {
    backup: Backup,
    dest: Destination,
    deps: ResticDeps,
    state_dir: PathBuf,
    mount_inspector: Arc<dyn MountInspector>,
    system_env: SystemEnvironment,
    supervision: SupervisionConfig,
    claim_guard: DestinationClaimGuard,
}

fn claim_backup_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    b_id: &BackupId,
    is_scheduled: bool,
) -> Result<BackupClaimContext, KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    let (backup, dest) = guard.backup_with_destination(b_id)?;
    if dest.read_only {
        return Err(KesticServiceErr::ReadOnlyDestination(
            dest.id.as_str().to_string(),
        ));
    }
    let claim_guard = guard.claim_destination(shared, &dest, is_scheduled)?;
    Ok(BackupClaimContext {
        backup,
        dest,
        deps: guard.restic_deps(),
        state_dir: guard.state_dir.clone(),
        mount_inspector: Arc::clone(&guard.mount_inspector),
        system_env: guard.system_env.clone(),
        supervision: guard.supervision_config(),
        claim_guard,
    })
}

fn handle_backup_precheck_failure(
    guard: &mut DaemonCore,
    claim_guard: &mut DestinationClaimGuard,
    backup: &Backup,
    dest: &Destination,
    source_status: &SourceCheckResult,
    dest_res: Result<(), DestinationError>,
    is_scheduled: bool,
) -> KesticServiceErr {
    let now = guard.clock.now_utc();
    guard
        .ephemeral
        .pending_removable_safe_notice
        .remove(&dest.id);
    let source_ok = source_status.is_ok();
    let reason = if !source_ok {
        BlockedReason::SourceUnavailable
    } else {
        BlockedReason::DestinationUnreachable
    };
    let source_body = if !source_ok {
        localized_source_check_reason(source_status)
    } else {
        tr(&ErrorKind::DestinationUnreachable.message(None, false))
    };

    if is_scheduled {
        if !source_ok {
            upsert_pending_run_entry(guard, backup, PendingReason::SourceUnavailable, source_body);
        } else if !matches!(backup.schedule, Schedule::OnConnect { .. })
            && (!dest.is_removable_or_legacy_media()
                || guard.probes.dest_uuid_mismatch.contains(&dest.id))
        {
            let mut rs = guard.load_backup_runtime_state(&backup.id);
            record_backup_backoff_failure(&mut rs, now, Some(BackoffKind::Network));
            let _ = guard.store_backup_runtime_state(&backup.id, &rs);
            let pending_reason = if rs.backoff_until.is_some() {
                PendingReason::DestinationUnreachable
            } else {
                PendingReason::Backoff
            };
            let msg = match rs.backoff_until {
                Some(until) => {
                    let hint = slot_time(until, now, &guard.timezone, &DaemonTimeFormat);
                    i18n("Destination unreachable · next attempt at %1").subs(&[&hint])
                }
                None => i18n("Destination unreachable · waiting for next scheduled run").into(),
            };
            upsert_pending_run_entry(guard, backup, pending_reason, msg);
        }
        guard.release_claim(&dest.id, claim_guard);
        guard.push_state();
        return if !source_ok {
            KesticServiceErr::ManualRunBlocked(reason)
        } else {
            KesticServiceErr::DestinationUnreachable(dest_res.unwrap_err().to_string())
        };
    }

    notify_manual_run_blocked(guard, claim_guard, backup, &dest.id, reason, &source_body)
}

/// Ends the claim of a refused manual start, tells the GUI with `ManualRunBlocked` and shows a
/// notification with `body`, also while the window is active. The notification goes out on a
/// worker thread, so a slow notification server does not hold the daemon lock. Returns the error
/// for the caller.
fn notify_manual_run_blocked(
    guard: &mut DaemonCore,
    claim_guard: &mut DestinationClaimGuard,
    backup: &Backup,
    dest_id: &DestinationId,
    reason: BlockedReason,
    body: &str,
) -> KesticServiceErr {
    guard.release_claim(dest_id, claim_guard);
    let conn_opt = guard.conn.clone();
    let state_dto = guard.push_tray_state();
    if let Some(conn) = &conn_opt {
        emit_manual_run_blocked(conn, &backup.id, reason);
        emit_status_changed(conn, &state_dto);
    }
    let title = i18n("%1: Backup cannot start").subs(&[&backup.name]);
    let body = body.to_owned();
    thread::spawn(move || {
        let _ = send_event_notification(KesticEvent::ManualRunBlocked, &title, &body);
    });
    KesticServiceErr::ManualRunBlocked(reason)
}

fn handle_backup_unmet_conditions(
    guard: &mut DaemonCore,
    claim_guard: &mut DestinationClaimGuard,
    backup: &Backup,
    dest: &Destination,
    unmet_conditions: &[UnmetPrecondition],
) -> KesticServiceErr {
    guard
        .ephemeral
        .pending_removable_safe_notice
        .remove(&dest.id);
    let body = guard.localized_unmet_conditions(unmet_conditions);
    notify_manual_run_blocked(
        guard,
        claim_guard,
        backup,
        &dest.id,
        BlockedReason::ConditionNotMet,
        &body,
    )
}

struct LaunchedBackupRun {
    pending_other_backups: Vec<Backup>,
    run: Run,
    cancel: CancelHandle,
    conn_opt: Option<Connection>,
    on_connect_armed_at: Option<time::OffsetDateTime>,
}

fn launch_backup_run_record(
    guard: &mut DaemonCore,
    claim_guard: &mut DestinationClaimGuard,
    backup: &Backup,
    dest: &Destination,
) -> Result<LaunchedBackupRun, KesticServiceErr> {
    // The checks before the start may take seconds; the daemon may have begun to stop meanwhile.
    if guard.stopping() {
        guard.release_claim(&dest.id, claim_guard);
        return Err(KesticServiceErr::Internal(STOPPING.to_string()));
    }
    let _ = guard.delete_pending_runs_cached(&backup.id);
    guard.sleep_interrupted_backups.remove(&backup.id);
    guard.ephemeral.remove_queued_backup(&backup.id);
    let on_connect_armed_at = guard.ephemeral.armed_on_connect.remove(&backup.id);

    let pending_other_backups: Vec<Backup> = guard
        .config
        .backups
        .iter()
        .filter(|b| {
            b.id != backup.id
                && b.destination_id == dest.id
                && guard.is_pending_forget_cached(&b.id)
        })
        .cloned()
        .collect();

    let run = Run::new_backup(guard.clock.as_ref(), backup)
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    guard
        .upsert_run_cached(&run, &[])
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;

    let ActivatedRun { cancel, conn_opt } = guard.activate_run(
        NewActiveRun {
            run: &run,
            backup_id: Some(&backup.id),
            display_name: &backup.name,
            dest_id: &dest.id,
        },
        Some(claim_guard),
    );
    Ok(LaunchedBackupRun {
        pending_other_backups,
        run,
        cancel,
        conn_opt,
        on_connect_armed_at,
    })
}

fn start_backup_internal(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &str,
    allow_condition_override: bool,
    is_scheduled: bool,
) -> Result<String, KesticServiceErr> {
    let b_id = parse_backup_id(backup_id)?;
    // Held until the run has ended, so the app-managed restic is not replaced between its
    // restic processes.
    let mut run_lease = ResticBinaryGate::global().read();

    let mut ctx = claim_backup_destination(shared, &b_id, is_scheduled)?;

    let (probe, resolved) = probe_before_run(
        shared,
        &ctx.deps.provider,
        ctx.deps.secret_store.as_ref(),
        &ctx.dest.id,
        &mut ctx.claim_guard,
    )?;
    run_lease.bind(&resolved.binary);
    let source_status = check_source_status_bounded(
        &ctx.backup,
        current_home_dir().as_deref(),
        &ctx.mount_inspector,
    );
    let source_ok = source_status.is_ok();
    let (mut dest_res, preflight_stop_err, removable_probe) = if source_ok {
        let rem_probe =
            probe_removable_for_run(shared, &mut ctx.dest, ctx.deps.clock.now_unix_secs());
        if let Some(ref probe) = rem_probe
            && !probe.availability.reachable
        {
            (
                Err(DestinationError::Unreachable(
                    probe
                        .availability
                        .detail
                        .clone()
                        .unwrap_or_else(|| "removable destination unavailable".to_string()),
                )),
                None,
                rem_probe,
            )
        } else {
            match preflight_check_with_restic(&ctx.dest, &ctx.deps.runtime(&resolved)) {
                Err(err) if err.stops_before_restic() => (Ok(()), Some(err), rem_probe),
                other => (other, None, rem_probe),
            }
        }
    } else {
        (Ok(()), None, None)
    };
    let unmet_conditions =
        if source_ok && dest_res.is_ok() && !is_scheduled && !allow_condition_override {
            evaluate_run_conditions(&ctx.backup.run_conditions, &ctx.system_env)
        } else {
            Vec::new()
        };

    let launch_res = {
        let mut guard = shared.lock_unpoisoned();
        guard.record_probe(probe);
        if guard.stopping() {
            guard.release_claim(&ctx.dest.id, &mut ctx.claim_guard);
            Err(KesticServiceErr::Internal(STOPPING.to_string()))
        } else if is_scheduled && guard.sleep_in_progress {
            guard.release_claim(&ctx.dest.id, &mut ctx.claim_guard);
            Err(KesticServiceErr::SleepInProgress)
        } else {
            let now = guard.clock.now_utc();
            guard
                .probes
                .source_availability
                .insert(ctx.backup.id.clone(), source_status.clone());
            if source_ok {
                if let Some(probe) = removable_probe {
                    let (notices, unreachable) =
                        apply_single_removable_probe(&mut guard, &ctx.dest.id, probe, now, true);
                    if let Some(detail) = unreachable {
                        dest_res = Err(DestinationError::Unreachable(detail));
                    }
                    dispatch_uuid_mismatch_notices(notices, guard.config.notifications.clone());
                } else {
                    let dto = DestinationAvailabilityDto::from_probe(
                        &ctx.dest.id,
                        &dest_res,
                        now.unix_timestamp(),
                    );
                    guard
                        .probes
                        .record_dest_availability(ctx.dest.id.clone(), dto);
                }
            }

            if !source_ok || dest_res.is_err() {
                Err(handle_backup_precheck_failure(
                    &mut guard,
                    &mut ctx.claim_guard,
                    &ctx.backup,
                    &ctx.dest,
                    &source_status,
                    dest_res,
                    is_scheduled,
                ))
            } else if !unmet_conditions.is_empty() {
                Err(handle_backup_unmet_conditions(
                    &mut guard,
                    &mut ctx.claim_guard,
                    &ctx.backup,
                    &ctx.dest,
                    &unmet_conditions,
                ))
            } else {
                launch_backup_run_record(&mut guard, &mut ctx.claim_guard, &ctx.backup, &ctx.dest)
            }
        }
    };
    let launched = match launch_res {
        Ok(launched) => launched,
        Err(err) => {
            trigger_pending_removable_reprobe(shared, &ctx.dest.id);
            return Err(err);
        }
    };

    let run_id_str = launched.run.id().as_str().to_string();
    let shared_worker = Arc::clone(shared);
    thread::spawn(move || {
        let _run_lease = run_lease;
        execute_backup_worker(BackupWorkerArgs {
            shared_worker,
            ctx,
            resolved,
            pending_other_backups: launched.pending_other_backups,
            run: launched.run,
            cancel: launched.cancel,
            is_scheduled,
            on_connect_armed_at: launched.on_connect_armed_at,
            conn_opt: launched.conn_opt,
            preflight_stop_err,
        });
    });

    Ok(run_id_str)
}

struct BackupWorkerArgs {
    shared_worker: Arc<Mutex<DaemonCore>>,
    ctx: BackupClaimContext,
    resolved: ResolvedRestic,
    pending_other_backups: Vec<Backup>,
    run: Run,
    cancel: CancelHandle,
    is_scheduled: bool,
    on_connect_armed_at: Option<time::OffsetDateTime>,
    conn_opt: Option<Connection>,
    preflight_stop_err: Option<DestinationError>,
}

struct BackupProgressReporter<'a> {
    backup_name: &'a str,
    start_unix: i64,
    clock: &'a dyn Clock,
    job_view: Option<&'a JobViewHandle>,
    shared_worker: &'a Arc<Mutex<DaemonCore>>,
    run_id: &'a RunId,
    conn_opt: Option<&'a Connection>,
    /// Phase and highest percentage shown so far (no jumping percentage).
    tracker: BackupProgressTracker,
    last_progress: BackupProgress,
    errors: u64,
    last_error_published_at: Option<time::OffsetDateTime>,
}

impl BackupProgressReporter<'_> {
    fn publish(&self, p: BackupProgress, now: time::OffsetDateTime) {
        let elapsed_secs = u64::try_from(now.unix_timestamp() - self.start_unix)
            .unwrap_or(0)
            .max(1);

        if let Some(jv) = self.job_view {
            update_job_view(
                jv,
                &JobViewProgress {
                    name: self.backup_name,
                    kind: RunKindCode::Backup,
                    phase: p.phase,
                    percent_done: p.percent_done,
                    bytes_done: p.bytes_done,
                    total_bytes: p.total_bytes,
                    speed_bps: p.speed_bps,
                    elapsed_secs,
                    errors: self.errors,
                },
            );
        }

        publish_run_progress(self.shared_worker, self.run_id, self.conn_opt, |progress| {
            progress.phase = p.phase;
            progress.percent_done = p.percent_done;
            progress.bytes_done = p.bytes_done;
            progress.total_bytes = p.total_bytes;
            progress.files_done = p.files_done;
            progress.speed_bps = p.speed_bps;
            progress.seconds_remaining = p.seconds_remaining.unwrap_or(0);
            progress.errors = self.errors;
        });
    }

    fn report(&mut self, st: &ResticStatusMessage) {
        let now = self.clock.now_utc();
        let p = self.tracker.update(st);
        self.last_progress = p;
        self.last_error_published_at = Some(now);
        self.publish(p, now);
    }

    fn report_error(&mut self) {
        let now = self.clock.now_utc();
        self.errors = self.errors.saturating_add(1);
        if should_publish_error(self.errors, self.last_error_published_at, now) {
            self.last_error_published_at = Some(now);
            self.publish(self.last_progress, now);
        }
    }
}

struct BackupPostExecOutcome {
    final_status: RunStatus,
    exit_code: Option<i32>,
    pending_reason: Option<PendingReason>,
    error_kind: Option<ErrorKind>,
    interruption_reason: Option<kestic_i18n::codes::InterruptionReason>,
    raw_detail: Option<String>,
    jv_code: u32,
    jv_msg: String,
    primary_forget_state: Option<bool>,
    cleared_other_pending: Vec<BackupId>,
    detected_stale_locks: Option<usize>,
    transient_backoff_kind: Option<BackoffKind>,
    /// Unreadable items parsed from this run's log lines (cached for state building).
    unreadable_items: Vec<String>,
}

fn execute_backup_worker(args: BackupWorkerArgs) {
    let BackupWorkerArgs {
        shared_worker,
        ctx,
        resolved,
        pending_other_backups,
        mut run,
        cancel,
        is_scheduled,
        on_connect_armed_at,
        conn_opt,
        preflight_stop_err,
    } = args;

    let mut supervision = RunSupervision::start(
        &ctx.supervision,
        &i18n("Backing up %1").subs(&[&ctx.backup.name]),
        &cancel,
    );

    let run_id = run.id().clone();
    let start_unix = ctx.deps.clock.now_unix_secs();
    let home = current_home_dir();

    let runtime = ctx.deps.runtime(&resolved);
    let exec_ctx = BackupExecutionContext {
        state_dir: &ctx.state_dir,
        home_dir: home.as_deref(),
        inspector: ctx.mount_inspector.as_ref(),
        cancel: Some(&cancel),
        extra_env: &[],
    };
    let mut reporter = BackupProgressReporter {
        backup_name: &ctx.backup.name,
        start_unix,
        clock: ctx.deps.clock.as_ref(),
        job_view: supervision.job_view.as_ref(),
        shared_worker: &shared_worker,
        run_id: &run_id,
        conn_opt: conn_opt.as_ref(),
        tracker: BackupProgressTracker::new(),
        last_progress: BackupProgress::default(),
        errors: 0,
        last_error_published_at: None,
    };
    let dir_guard = crate::removable_drives::RemovableDirGuard::open(&ctx.dest);
    let exec_res = if let Some(err) = preflight_stop_err {
        Err(BackupRunError::Destination(err))
    } else {
        execute_backup_after_host_key_check(&ctx.backup, &ctx.dest, &runtime, &exec_ctx, |ev| {
            match ev {
                ResticStreamEvent::Status(st) => reporter.report(st),
                ResticStreamEvent::Error(_) => reporter.report_error(),
                _ => {}
            }
        })
    };
    supervision.stop_cancel_watcher();

    let interruption = shared_worker.lock_unpoisoned().run_interruption(&run_id);

    let secrets_owned = load_dest_secrets(&ctx.dest, ctx.deps.secret_store.as_ref());
    let secret_strs = secret_strs(&secrets_owned);

    let mut outcome = process_backup_exec_result(
        BackupExecContext {
            shared_worker: &shared_worker,
            backup: &ctx.backup,
            dest: &ctx.dest,
            runtime: &runtime,
            pending_other_backups: &pending_other_backups,
            cancel: &cancel,
            interruption,
            is_scheduled,
            secret_strs: &secret_strs,
        },
        &mut run,
        exec_res,
    );
    // The daemon may have been stopped during the backup's `forget`, after the check above. A
    // backup that finished with its `forget` keeps its result.
    let stopped =
        shared_worker.lock_unpoisoned().run_interruption(&run_id) == Some(Interruption::Stop);
    let completed = matches!(outcome.final_status, RunStatus::Ok | RunStatus::Warning)
        && outcome.primary_forget_state == Some(false);
    if stopped && !completed {
        mark_stopped(&mut outcome, &mut run);
    }

    let clock = ctx.deps.clock.as_ref();
    let transition = match outcome.final_status {
        RunStatus::Ok => run.finish_ok(clock, outcome.exit_code),
        RunStatus::Warning => run.finish_warning(clock, outcome.exit_code, outcome.error_kind),
        RunStatus::Error => run.finish_error(clock, outcome.exit_code, outcome.error_kind),
        RunStatus::Cancelled => run.finish_cancelled(clock, outcome.exit_code),
        RunStatus::Interrupted => {
            run.finish_interrupted(clock, outcome.exit_code, outcome.interruption_reason)
        }
        RunStatus::Pending => run.defer_to_pending(
            clock,
            outcome.pending_reason.unwrap_or(PendingReason::Backoff),
            outcome.exit_code,
        ),
        RunStatus::Running => Ok(()),
    };
    if let Err(err) = transition {
        eprintln!("kestic-daemon: unexpected backup run state transition: {err}");
    }
    if let Some(jv) = supervision.job_view.take() {
        let _ = jv.terminate(outcome.jv_code, &outcome.jv_msg);
    }
    drop(dir_guard);

    // Re-probe a removable destination outside the DaemonCore lock on transient OnConnect failure
    // so a mid-run disconnect (whose MountChanged was deferred while the run held a claim) is
    // detected immediately instead of re-arming backoff and silently deleting the Pending run.
    let removable_still_connected = if outcome.transient_backoff_kind.is_some()
        && matches!(ctx.backup.schedule, Schedule::OnConnect { .. })
    {
        let mut probe_dest = ctx.dest.clone();
        probe_removable_for_run(&shared_worker, &mut probe_dest, clock.now_unix_secs())
            .is_none_or(|probe| probe.connected)
    } else {
        true
    };

    let recheck = finalize_backup_run_state(FinalizeBackupArgs {
        shared_worker: &shared_worker,
        ctx: &ctx,
        run: &mut run,
        outcome,
        on_connect: OnConnectBackoffContext {
            armed_at: on_connect_armed_at,
            removable_still_connected,
        },
        secret_strs: &secret_strs,
        logind_sleep_guard: supervision.logind.as_mut(),
        conn_opt: conn_opt.as_ref(),
    });

    // After the run has ended, so the extra `snapshots` call neither keeps it running nor blocks
    // queued backups or restores from taking the destination.
    if let Some((recheck_dest, recheck_guard)) = recheck {
        run_post_backup_recheck(
            &shared_worker,
            &ctx.backup.id,
            &recheck_dest,
            &runtime,
            recheck_guard,
        );
    }
    maybe_emit_removable_safe_notice(&shared_worker, &ctx.dest.id);
    trigger_pending_removable_reprobe(&shared_worker, &ctx.dest.id);
}

/// The exit code a run that failed with `err` records: none where the source or the destination
/// was not there (transient), restic's own code where restic failed, 12 and 10 for a wrong
/// password and a missing repository, 1 for any other error found before restic started.
pub(in crate::service) fn failed_run_exit_code(err: &BackupRunError) -> Option<i32> {
    match err {
        BackupRunError::SourceUnavailable(_)
        | BackupRunError::Destination(DestinationError::Unreachable(_)) => None,
        BackupRunError::Destination(DestinationError::WrongPassword) => Some(12),
        BackupRunError::Destination(DestinationError::RepositoryMissing(_)) => Some(10),
        BackupRunError::Destination(DestinationError::CommandFailed { exit_code, .. }) => {
            Some(*exit_code)
        }
        _ => Some(1),
    }
}

/// The secrets as text, for redacting them from logs and messages.
pub(in crate::service) fn secret_strs(secrets: &[SecretValue]) -> Vec<&str> {
    secrets.iter().filter_map(|s| s.as_str().ok()).collect()
}

pub(in crate::service) fn load_dest_secrets(
    dest: &Destination,
    secret_store: &dyn SecretStore,
) -> Vec<SecretValue> {
    let mut secrets_owned = Vec::new();
    if let Ok(Some(s)) = secret_store.get_secret(&dest.id, &SecretKind::Repo) {
        secrets_owned.push(s);
    }
    for slot in dest.kind.backend_secret_slots() {
        if let Ok(Some(s)) = secret_store.get_secret(&dest.id, &slot.kind) {
            secrets_owned.push(s);
        }
    }
    secrets_owned
}

fn process_backup_exec_result(
    ctx: BackupExecContext<'_>,
    run: &mut Run,
    exec_res: Result<ResticExecutionResult, BackupRunError>,
) -> BackupPostExecOutcome {
    match exec_res {
        Ok(res) => process_backup_success_result(ctx, run, res),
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
fn mark_stopped(outcome: &mut BackupPostExecOutcome, run: &mut Run) {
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

#[derive(Clone, Copy)]
struct BackupExecContext<'a> {
    shared_worker: &'a Arc<Mutex<DaemonCore>>,
    backup: &'a Backup,
    dest: &'a Destination,
    runtime: &'a ResticRuntime<'a>,
    pending_other_backups: &'a [Backup],
    cancel: &'a CancelHandle,
    interruption: Option<Interruption>,
    is_scheduled: bool,
    secret_strs: &'a [&'a str],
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

fn process_backup_success_result(
    ctx: BackupExecContext<'_>,
    run: &mut Run,
    res: ResticExecutionResult,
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
    let mut detected_stale_locks: Option<usize> = None;
    let mut transient_backoff_kind: Option<BackoffKind> = None;

    let mut status = if sleep_interrupted {
        RunStatus::Interrupted
    } else {
        res.presentation.status
    };
    let backup_exit = res.exit_code;
    let mut combined_logs = res.timed_log_lines();
    run.set_commands(vec![res.command_record]);
    if let Some(stats) = res.stats {
        let _ = run.set_backup_stats(stats);
    }
    let mut pending_reason = None;
    let (mut error_kind, interruption_reason, mut summary) =
        format_backup_result_summary(status, &res.presentation, interruption, secret_strs);

    let cancelled = !sleep_interrupted && cancel.is_cancelled();
    if cancelled {
        status = RunStatus::Cancelled;
        error_kind = None;
        pending_reason = None;
        summary = Some(tr(&ErrorKind::Cancelled.message(None, false)));
    } else if !sleep_interrupted
        && (backup_exit == 11
            || matches!(res.presentation.kind, ResticFailureKind::RepositoryLocked))
    {
        if let Ok(lock_class) = detect_stale_locks_after_host_key_check(dest, runtime, &[]) {
            detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
        }
        if is_scheduled {
            transient_backoff_kind = Some(BackoffKind::Lock);
            status = RunStatus::Pending;
            pending_reason = Some(PendingReason::Backoff);
            error_kind = None;
        }
    } else if !sleep_interrupted
        && is_scheduled
        && matches!(
            res.presentation.kind,
            ResticFailureKind::DestinationUnreachable | ResticFailureKind::DnsResolutionFailed
        )
    {
        transient_backoff_kind = Some(BackoffKind::Network);
        status = RunStatus::Pending;
        pending_reason = Some(PendingReason::DestinationUnreachable);
        error_kind = None;
    } else if !sleep_interrupted && (backup_exit == 0 || backup_exit == 3) {
        detected_stale_locks = Some(0);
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

fn process_backup_error_result(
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
struct OnConnectBackoffContext {
    armed_at: Option<time::OffsetDateTime>,
    removable_still_connected: bool,
}

/// Applies transient backoff state for a scheduled backup run; for `Schedule::OnConnect`, keeps
/// `(backup_id, armed_at)` armed while connected and within retry limits, or disarms and surfaces
/// a visible `RunStatus::Error` upon exhaustion (4th failure) or disconnect. Returns `true` when
/// the backup was paused while running so the caller removes the deferred `Pending` row.
fn apply_transient_backoff_state(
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

struct FinalizeBackupArgs<'a> {
    shared_worker: &'a Arc<Mutex<DaemonCore>>,
    ctx: &'a BackupClaimContext,
    run: &'a mut Run,
    outcome: BackupPostExecOutcome,
    on_connect: OnConnectBackoffContext,
    secret_strs: &'a [&'a str],
    logind_sleep_guard: Option<&'a mut LogindSleepInhibitor>,
    conn_opt: Option<&'a Connection>,
}

fn finalize_backup_run_state(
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
    let (state_dto, notif_settings) = {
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
        let mut clear_paused_pending = false;
        if let Some(kind) = outcome.transient_backoff_kind {
            clear_paused_pending = apply_transient_backoff_state(
                &mut guard,
                ctx,
                run,
                &mut outcome,
                kind,
                on_connect,
                finish_now,
            );
        } else if matches!(outcome.final_status, RunStatus::Ok | RunStatus::Warning) {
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
        (guard.push_tray_state(), guard.config.notifications.clone())
    };

    if let Some(inh) = logind_sleep_guard {
        inh.release();
    }

    send_backup_finish_notification(ctx, run, &outcome, &notif_settings);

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
            let _ = send_configured_notification(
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
            let _ = send_configured_notification(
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

#[cfg(test)]
mod tests;
