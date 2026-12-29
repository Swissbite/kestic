// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Asynchronous backup execution, preflight checks, progress reporting, forget catch-up, and run finalization.

use super::finalize::{
    BackupExecContext, BackupPostExecOutcome, FinalizeBackupArgs, OnConnectBackoffContext,
    finalize_backup_run_state, mark_stopped, process_backup_exec_result,
};
#[cfg(test)]
use super::finalize::{apply_transient_backoff_state, process_backup_error_result};
use crate::dbus_api::DestinationAvailabilityDto;
use crate::dbus_server::{emit_manual_run_blocked, emit_status_changed};
use crate::i18n::{DaemonTimeFormat, i18n, tr};
use crate::job_view::JobViewHandle;
use crate::notifications::KesticEvent;
use crate::service::destination::availability::{
    DestinationClaimGuard, apply_single_removable_probe, check_source_status_bounded,
    dispatch_uuid_mismatch_notices, maybe_emit_removable_safe_notice, probe_removable_for_run,
};
use crate::service::error::parse_backup_id;
use crate::service::error::{KesticServiceErr, localized_source_check_reason};
use crate::service::meta::run_post_backup_recheck;
use crate::service::removable::trigger_pending_removable_reprobe;
use crate::service::run::progress::{publish_run_progress, should_publish_error};
use crate::service::run::supervision::{
    JobViewProgress, RunSupervision, SupervisionConfig, update_job_view,
};
use crate::service::state::summary::{ActivatedRun, NewActiveRun};
use crate::service::state::{DaemonCore, Interruption, ResticDeps, STOPPING, probe_before_run};
use kestic_core::backup::progress::{BackupProgress, BackupProgressTracker};
use kestic_core::backup::{
    BackupExecutionContext, BackupRunError, execute_backup_after_host_key_check,
};
use kestic_core::clock::Clock;
use kestic_core::destination::{DestinationError, preflight_check_with_restic};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, PendingReason, Run, RunId, RunStatus, Schedule,
};
use kestic_core::mount::{MountInspector, SourceCheckResult, current_home_dir};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticStatusMessage, ResticStreamEvent};
use kestic_core::run::history::BackoffKind;
use kestic_core::schedule::scheduler::{
    SystemEnvironment, UnmetPrecondition, evaluate_run_conditions, record_backup_backoff_failure,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::slot_time;
use kestic_i18n::codes::{BlockedReason, ErrorKind, RunKindCode};
use std::path::PathBuf;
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

pub(super) struct BackupClaimContext {
    pub(super) backup: Backup,
    pub(super) dest: Destination,
    pub(super) deps: ResticDeps,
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
    let notif_sink = Arc::clone(&guard.notification_sink);
    let title = i18n("%1: Backup cannot start").subs(&[&backup.name]);
    let body = body.to_owned();
    thread::spawn(move || {
        let _ = notif_sink.send_event(KesticEvent::ManualRunBlocked, &title, &body);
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
                    dispatch_uuid_mismatch_notices(
                        notices,
                        guard.config.notifications.clone(),
                        Arc::clone(&guard.notification_sink),
                    );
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

fn finish_backup_run_transition(
    run: &mut Run,
    outcome: &BackupPostExecOutcome,
    clock: &dyn Clock,
    supervision: &mut RunSupervision,
) {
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
    finish_backup_run_transition(&mut run, &outcome, clock, &mut supervision);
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

#[cfg(test)]
mod tests;
