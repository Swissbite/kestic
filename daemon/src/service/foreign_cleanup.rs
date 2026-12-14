// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Guided foreign backup (`kestic:<id>`) and orphaned metadata (`kestic-meta:<old>`) cleanup.

use super::backup::previews::{PreviewEntry, PreviewState};
use super::backup::runner::{load_dest_secrets, secret_strs};
use super::destination::availability::{
    DestinationClaimGuard, drain_queued_backups_async, unlockable_stale_lock_count,
};
use super::error::{
    KesticServiceErr, backup_run_error_kind, localized_backup_run_error, run_error_detail,
    service_error_kind,
};
use super::restore::runner::start_pending_restores;
use super::run::supervision::{RunSupervision, SupervisionConfig};
use super::state::summary::{ActivatedRun, NewActiveRun};
use super::state::{
    DaemonCore, ResticDeps, STOPPING, probe_before_run, resolve_restic_recording_probe,
};
use crate::dbus_api::ForeignCleanupPreviewStatusDto;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::i18n::tr;
use crate::monitors::LogindSleepInhibitor;
use kestic_core::backup::BackupRunError;
use kestic_core::destination::preflight_check_with_restic;
use kestic_core::maintenance::{detect_stale_locks, execute_prune, parse_prune_freed_bytes};
use kestic_core::model::{Backup, Destination, DestinationId, Run, RunId, RunStatus};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticFailureKind, redact_secrets};
use kestic_core::run::log::kestic_error_line;
use kestic_core::run::model::MaintenanceStats;
use kestic_core::snapshot::delete::list_destination_snapshots_for_delete;
use kestic_core::snapshot::foreign_cleanup::{
    ForeignCleanupInventory, ForeignCleanupPreview, execute_foreign_cleanup_forget_chunked_runs,
    execute_foreign_cleanup_preview, plan_foreign_cleanup_inventory,
    validate_and_select_foreign_cleanup,
};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use std::sync::{Arc, Mutex};
use std::thread;
use time::{Duration, OffsetDateTime};
use zbus::Connection;

const PREVIEW_TTL: Duration = Duration::minutes(10);

pub(in crate::service) struct ForeignCleanupPreviewEntry {
    pub(in crate::service) entry: PreviewEntry<ForeignCleanupPreview>,
    pub(in crate::service) destination_id: DestinationId,
    pub(in crate::service) foreign_backup_ids: Vec<String>,
    pub(in crate::service) orphaned_meta_old_ids: Vec<String>,
    pub(in crate::service) completed_at: Option<OffsetDateTime>,
    pub(in crate::service) consumed: bool,
}

fn parse_dest_id(destination_id: &str) -> Result<DestinationId, KesticServiceErr> {
    DestinationId::parse(destination_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))
}

fn parse_string_list_json(json: &str, label: &str) -> Result<Vec<String>, KesticServiceErr> {
    let mut items: Vec<String> = serde_json::from_str(json)
        .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid {label}: {e}")))?;
    items.sort();
    items.dedup();
    Ok(items)
}

/// Lists foreign `kestic:<id>` backups and orphaned `kestic-meta:<old>` snapshots on `destination_id`.
pub(crate) fn get_foreign_cleanup_inventory_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<ForeignCleanupInventory, KesticServiceErr> {
    let d_id = parse_dest_id(destination_id)?;
    let (dest, backups, deps) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        (dest, guard.config.backups.clone(), guard.restic_deps())
    };
    let mut run_lease = ResticBinaryGate::global().read();
    let resolved = resolve_restic_recording_probe(shared, &deps)?;
    run_lease.bind(&resolved.binary);
    let runtime = deps.runtime(&resolved);
    preflight_check_with_restic(&dest, &runtime)
        .map_err(|e| KesticServiceErr::DestinationUnreachable(e.to_string()))?;
    let snapshots = list_destination_snapshots_for_delete(&dest, &runtime, None, &[])
        .map_err(|e| KesticServiceErr::DestinationUnreachable(e.to_string()))?;
    Ok(plan_foreign_cleanup_inventory(&snapshots, &backups))
}

/// Starts an asynchronous `--no-lock` preview for guided foreign cleanup on `destination_id`.
pub(crate) fn start_foreign_cleanup_preview_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    foreign_backup_ids_json: &str,
    orphaned_meta_old_ids_json: &str,
) -> Result<String, KesticServiceErr> {
    let d_id = parse_dest_id(destination_id)?;
    let foreign_ids = parse_string_list_json(foreign_backup_ids_json, "foreign_backup_ids_json")?;
    let orphaned_ids =
        parse_string_list_json(orphaned_meta_old_ids_json, "orphaned_meta_old_ids_json")?;
    if foreign_ids.is_empty() && orphaned_ids.is_empty() {
        return Err(KesticServiceErr::InvalidInput(
            "foreign cleanup requires at least one selected group".into(),
        ));
    }

    let (dest, backups, deps, preview_id, cancel) = {
        let mut guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if dest.read_only {
            return Err(KesticServiceErr::ReadOnlyDestination(
                dest.id.as_str().to_string(),
            ));
        }
        let backups = guard.config.backups.clone();
        let preview_id = RunId::generate()
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?
            .as_str()
            .to_string();
        let now = guard.clock.now_utc();
        guard
            .ephemeral
            .foreign_cleanup_previews
            .retain(|_, p| !p.consumed && p.completed_at.is_none_or(|t| (now - t) <= PREVIEW_TTL));
        let (entry, cancel) = PreviewEntry::new_running();
        guard.ephemeral.foreign_cleanup_previews.insert(
            preview_id.clone(),
            ForeignCleanupPreviewEntry {
                entry,
                destination_id: d_id,
                foreign_backup_ids: foreign_ids.clone(),
                orphaned_meta_old_ids: orphaned_ids.clone(),
                completed_at: None,
                consumed: false,
            },
        );
        (dest, backups, guard.restic_deps(), preview_id, cancel)
    };

    let shared_worker = Arc::clone(shared);
    let preview_id_worker = preview_id.clone();
    thread::spawn(move || {
        let mut run_lease = ResticBinaryGate::global().read();
        let outcome = match resolve_restic_recording_probe(&shared_worker, &deps) {
            Ok(resolved) => {
                run_lease.bind(&resolved.binary);
                let runtime = deps.runtime(&resolved);
                execute_foreign_cleanup_preview(
                    &dest,
                    &backups,
                    &foreign_ids,
                    &orphaned_ids,
                    &runtime,
                    Some(&cancel),
                    &[],
                )
                .map_err(|err| {
                    let cancelled =
                        cancel.is_cancelled() || matches!(err, BackupRunError::Cancelled);
                    (cancelled, backup_run_error_kind(&err), err.to_string())
                })
            }
            Err(err) => Err((false, service_error_kind(&err), err.to_string())),
        };
        let mut guard = shared_worker.lock_unpoisoned();
        let now = guard.clock.now_utc();
        if let Some(slot) = guard
            .ephemeral
            .foreign_cleanup_previews
            .get_mut(&preview_id_worker)
        {
            match outcome {
                Ok(preview) => {
                    slot.entry.state = if cancel.is_cancelled() {
                        PreviewState::Cancelled
                    } else {
                        PreviewState::Done
                    };
                    slot.entry.result = Some(preview);
                    slot.completed_at = Some(now);
                }
                Err((cancelled, kind, detail)) => {
                    slot.entry.state = if cancelled {
                        PreviewState::Cancelled
                    } else {
                        PreviewState::Error
                    };
                    slot.entry.error = Some((kind, detail));
                    slot.completed_at = Some(now);
                }
            }
        }
    });

    Ok(preview_id)
}

impl DaemonCore {
    pub(crate) fn get_foreign_cleanup_preview_status(
        &self,
        preview_id: &str,
    ) -> Result<ForeignCleanupPreviewStatusDto, KesticServiceErr> {
        let slot = self
            .ephemeral
            .foreign_cleanup_previews
            .get(preview_id)
            .ok_or_else(|| KesticServiceErr::NotFound(preview_id.to_string()))?;
        Ok(slot.entry.to_status_dto(preview_id))
    }

    pub(crate) fn cancel_foreign_cleanup_preview(
        &self,
        preview_id: &str,
    ) -> Result<(), KesticServiceErr> {
        let slot = self
            .ephemeral
            .foreign_cleanup_previews
            .get(preview_id)
            .ok_or_else(|| KesticServiceErr::NotFound(preview_id.to_string()))?;
        slot.entry.cancel.cancel();
        Ok(())
    }
}

struct CleanupClaimContext {
    dest: Destination,
    backups: Vec<Backup>,
    deps: ResticDeps,
    supervision: SupervisionConfig,
    claim_guard: DestinationClaimGuard,
}

fn validate_preview(
    guard: &DaemonCore,
    preview_id: &str,
    d_id: &DestinationId,
    foreign_ids: &[String],
    orphaned_ids: &[String],
) -> Result<(), KesticServiceErr> {
    if preview_id.trim().is_empty() {
        return Err(KesticServiceErr::PreviewRequired(
            "preview_id is required".into(),
        ));
    }
    let now = guard.clock.now_utc();
    let slot = guard
        .ephemeral
        .foreign_cleanup_previews
        .get(preview_id)
        .ok_or_else(|| KesticServiceErr::PreviewRequired("unknown preview_id".into()))?;
    let fresh = slot.completed_at.is_some_and(|ts| now - ts <= PREVIEW_TTL);
    if slot.consumed
        || slot.entry.state != PreviewState::Done
        || &slot.destination_id != d_id
        || slot.foreign_backup_ids != foreign_ids
        || slot.orphaned_meta_old_ids != orphaned_ids
        || !fresh
    {
        return Err(KesticServiceErr::PreviewRequired(
            "foreign cleanup preview missing, expired, consumed, or mismatched".into(),
        ));
    }
    Ok(())
}

/// Executes guided foreign cleanup after verifying and consuming `preview_id`.
pub(crate) fn execute_foreign_cleanup_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    foreign_backup_ids_json: &str,
    orphaned_meta_old_ids_json: &str,
    preview_id: &str,
) -> Result<String, KesticServiceErr> {
    let d_id = parse_dest_id(destination_id)?;
    let foreign_ids = parse_string_list_json(foreign_backup_ids_json, "foreign_backup_ids_json")?;
    let orphaned_ids =
        parse_string_list_json(orphaned_meta_old_ids_json, "orphaned_meta_old_ids_json")?;
    if foreign_ids.is_empty() && orphaned_ids.is_empty() {
        return Err(KesticServiceErr::InvalidInput(
            "foreign cleanup requires at least one selected group".into(),
        ));
    }

    let mut run_lease = ResticBinaryGate::global().read();
    let mut ctx = {
        let mut guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if dest.read_only {
            return Err(KesticServiceErr::ReadOnlyDestination(
                dest.id.as_str().to_string(),
            ));
        }
        validate_preview(&guard, preview_id, &d_id, &foreign_ids, &orphaned_ids)?;
        let claim_guard = guard.claim_destination(shared, &dest, false)?;
        CleanupClaimContext {
            dest,
            backups: guard.config.backups.clone(),
            deps: guard.restic_deps(),
            supervision: guard.supervision_config(),
            claim_guard,
        }
    };

    let (probe, resolved) = match probe_before_run(
        shared,
        &ctx.deps.provider,
        ctx.deps.secret_store.as_ref(),
        &d_id,
        &mut ctx.claim_guard,
    ) {
        Ok(ok) => ok,
        Err(err) => {
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            return Err(err);
        }
    };
    run_lease.bind(&resolved.binary);
    let preflight_res = preflight_check_with_restic(&ctx.dest, &ctx.deps.runtime(&resolved));

    let launch_res = {
        let mut guard = shared.lock_unpoisoned();
        guard.record_probe(probe);
        if guard.stopping() {
            guard.release_claim(&d_id, &mut ctx.claim_guard);
            guard.push_state();
            Err(KesticServiceErr::Internal(STOPPING.to_string()))
        } else if guard.claims.has_restore_on(&d_id) {
            guard.release_claim(&d_id, &mut ctx.claim_guard);
            guard.push_state();
            Err(KesticServiceErr::RestoreRunning(format!(
                "a restore from destination {} runs or waits",
                d_id
            )))
        } else {
            let host_key_failure = match preflight_res {
                Err(err) if err.stops_before_restic() => {
                    let b_err = BackupRunError::Destination(err);
                    Ok(Some((
                        backup_run_error_kind(&b_err),
                        localized_backup_run_error(&b_err),
                    )))
                }
                Err(err) => {
                    guard.release_claim(&d_id, &mut ctx.claim_guard);
                    guard.push_state();
                    Err(KesticServiceErr::DestinationUnreachable(err.to_string()))
                }
                Ok(()) => Ok(None),
            };
            match host_key_failure {
                Err(e) => Err(e),
                Ok(hkf) => {
                    match validate_preview(&guard, preview_id, &d_id, &foreign_ids, &orphaned_ids) {
                        Err(e) => {
                            guard.release_claim(&d_id, &mut ctx.claim_guard);
                            guard.push_state();
                            Err(e)
                        }
                        Ok(()) => match Run::new_maintenance(guard.clock.as_ref(), d_id.clone())
                            .map_err(|e| KesticServiceErr::Internal(e.to_string()))
                            .and_then(|run| {
                                guard
                                    .upsert_run_cached(&run, &[])
                                    .map(|()| run)
                                    .map_err(|e| KesticServiceErr::Internal(e.to_string()))
                            }) {
                            Err(e) => {
                                guard.release_claim(&d_id, &mut ctx.claim_guard);
                                guard.push_state();
                                Err(e)
                            }
                            Ok(run) => {
                                if let Some(slot) =
                                    guard.ephemeral.foreign_cleanup_previews.get_mut(preview_id)
                                {
                                    slot.consumed = true;
                                }
                                let ActivatedRun { cancel, conn_opt } = guard.activate_run(
                                    NewActiveRun {
                                        run: &run,
                                        backup_id: None,
                                        display_name: &ctx.dest.name,
                                        dest_id: &d_id,
                                    },
                                    Some(&mut ctx.claim_guard),
                                );
                                Ok((run, cancel, conn_opt, hkf))
                            }
                        },
                    }
                }
            }
        }
    };

    let (run, cancel, bus, host_key_failure) = match launch_res {
        Ok(ok) => ok,
        Err(err) => {
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            return Err(err);
        }
    };
    let run_id = run.id().as_str().to_string();

    if let Some((kind, detail)) = host_key_failure {
        let mut failed_run = run;
        failed_run.set_summary_message(Some(detail));
        let mut guard = shared.lock_unpoisoned();
        let _ = failed_run.finish_error(guard.clock.as_ref(), Some(1), Some(kind));
        let _ = guard.upsert_run_cached(&failed_run, &[]);
        guard.claims.active_runs.remove(failed_run.id());
        guard.release_claim(&d_id, &mut ctx.claim_guard);
        let state_dto = guard.push_tray_state();
        drop(guard);
        if let Some(conn) = bus.as_ref() {
            emit_run_updated(conn, &failed_run);
            emit_status_changed(conn, &state_dto);
        }
        start_pending_restores(shared, &d_id);
        drain_queued_backups_async(shared);
        return Ok(run_id);
    }

    let worker_args = CleanupWorkerArgs {
        shared_worker: Arc::clone(shared),
        ctx,
        foreign_ids,
        orphaned_ids,
        resolved,
        run,
        cancel,
        bus,
    };
    thread::spawn(move || {
        let _lease = run_lease;
        execute_cleanup_worker(worker_args);
    });

    Ok(run_id)
}

struct CleanupWorkerArgs {
    shared_worker: Arc<Mutex<DaemonCore>>,
    ctx: CleanupClaimContext,
    foreign_ids: Vec<String>,
    orphaned_ids: Vec<String>,
    resolved: ResolvedRestic,
    run: Run,
    cancel: CancelHandle,
    bus: Option<Connection>,
}

fn execute_cleanup_worker(mut args: CleanupWorkerArgs) {
    let dest = &args.ctx.dest;
    let runtime = args.ctx.deps.runtime(&args.resolved);
    let secrets_owned = load_dest_secrets(dest, args.ctx.deps.secret_store.as_ref());
    let secret_strs = secret_strs(&secrets_owned);
    let _logind_sleep_guard = LogindSleepInhibitor::acquire(&args.ctx.supervision.monitor_bus);
    let mut supervision = RunSupervision::start(&args.ctx.supervision, &dest.name, &args.cancel);

    let mut run = args.run.clone();
    let mut combined_logs = Vec::new();
    let mut stats = MaintenanceStats::default();
    let mut last_exit = 0;
    let mut failed = false;
    let mut error_kind = None;
    let mut failure_detail = None;
    let mut detected_stale_locks = None;
    let mut prune_succeeded_at = None;

    match list_destination_snapshots_for_delete(dest, &runtime, Some(&args.cancel), &[]) {
        Ok(snapshots) => match validate_and_select_foreign_cleanup(
            &snapshots,
            &args.ctx.backups,
            &args.foreign_ids,
            &args.orphaned_ids,
        ) {
            Ok((_, _, all_ids)) => {
                match execute_foreign_cleanup_forget_chunked_runs(
                    dest,
                    &all_ids,
                    &runtime,
                    Some(&args.cancel),
                    &[],
                ) {
                    Ok(results) => {
                        for res in results {
                            run.push_command(res.command_record.clone());
                            combined_logs.extend(res.timed_log_lines());
                            last_exit = res.exit_code;
                            if res.presentation.kind == ResticFailureKind::AppendOnly {
                                failed = true;
                                error_kind = Some(ErrorKind::AppendOnly);
                                failure_detail =
                                    Some(tr(&ErrorKind::AppendOnly.message(None, false)));
                                break;
                            }
                            if res.exit_code != 0 {
                                failed = true;
                                error_kind = Some(res.presentation.kind.error_kind());
                                failure_detail = Some(redact_secrets(
                                    &res.presentation.detail_or_summary(),
                                    &secret_strs,
                                ));
                                if (res.exit_code == 11
                                    || res.presentation.kind == ResticFailureKind::RepositoryLocked)
                                    && let Ok(lock_class) = detect_stale_locks(dest, &runtime, &[])
                                {
                                    detected_stale_locks =
                                        Some(unlockable_stale_lock_count(&lock_class));
                                }
                                break;
                            }
                        }
                    }
                    Err(err) => {
                        failed = true;
                        last_exit = 1;
                        error_kind = Some(backup_run_error_kind(&err));
                        let msg = redact_secrets(&run_error_detail(&err), &secret_strs);
                        failure_detail = Some(msg.clone());
                        combined_logs.push(kestic_error_line(args.ctx.deps.clock.now_utc(), &msg));
                    }
                }
            }
            Err(err) => {
                failed = true;
                last_exit = 1;
                error_kind = Some(backup_run_error_kind(&err));
                let msg = redact_secrets(&run_error_detail(&err), &secret_strs);
                failure_detail = Some(msg.clone());
                combined_logs.push(kestic_error_line(args.ctx.deps.clock.now_utc(), &msg));
            }
        },
        Err(err) => {
            failed = true;
            last_exit = 1;
            error_kind = Some(backup_run_error_kind(&err));
            let msg = redact_secrets(&run_error_detail(&err), &secret_strs);
            failure_detail = Some(msg.clone());
            combined_logs.push(kestic_error_line(args.ctx.deps.clock.now_utc(), &msg));
        }
    }

    if !failed && !args.cancel.is_cancelled() {
        match execute_prune(dest, &runtime, Some(&args.cancel), &[]) {
            Ok(res) => {
                run.push_command(res.command_record.clone());
                combined_logs.extend(res.timed_log_lines());
                last_exit = res.exit_code;
                if res.exit_code == 0 {
                    stats.freed_bytes = parse_prune_freed_bytes(&res.log_lines);
                    prune_succeeded_at = Some(args.ctx.deps.clock.now_utc());
                } else {
                    failed = true;
                    error_kind = Some(res.presentation.kind.error_kind());
                    failure_detail = Some(redact_secrets(
                        &res.presentation.detail_or_summary(),
                        &secret_strs,
                    ));
                }
            }
            Err(err) => {
                failed = true;
                last_exit = 1;
                error_kind = Some(backup_run_error_kind(&err));
                failure_detail = Some(redact_secrets(&run_error_detail(&err), &secret_strs));
            }
        }
    }

    let interruption = args
        .shared_worker
        .lock_unpoisoned()
        .claims
        .active_runs
        .get(run.id())
        .and_then(|e| e.interruption);
    let status = if interruption.is_some() {
        RunStatus::Interrupted
    } else if args.cancel.is_cancelled() {
        RunStatus::Cancelled
    } else if failed {
        if error_kind == Some(ErrorKind::AppendOnly) {
            RunStatus::Warning
        } else {
            RunStatus::Error
        }
    } else {
        RunStatus::Ok
    };
    if let Some(cause) = interruption {
        run.set_summary_message(Some(cause.summary()));
    } else if run.summary_message().is_none() {
        run.set_summary_message(failure_detail.clone());
    }

    let log_path = if combined_logs.is_empty() {
        None
    } else {
        args.shared_worker
            .lock_unpoisoned()
            .history
            .write_redacted_log(run.id(), &combined_logs, &secret_strs)
            .ok()
    };
    run.set_log_path(log_path);
    let _ = run.set_maintenance_stats(stats);
    let clock = args.ctx.deps.clock.as_ref();
    let exit_code = Some(last_exit);
    let _ = match status {
        RunStatus::Ok => run.finish_ok(clock, exit_code),
        RunStatus::Warning => run.finish_warning(clock, exit_code, error_kind),
        RunStatus::Error => run.finish_error(clock, exit_code, error_kind),
        RunStatus::Cancelled => run.finish_cancelled(clock, exit_code),
        RunStatus::Interrupted => {
            run.finish_interrupted(clock, exit_code, interruption.map(|c| c.reason()))
        }
        RunStatus::Pending | RunStatus::Running => Ok(()),
    };

    if let Some(jv) = supervision.job_view.take() {
        let jv_code = if status == RunStatus::Ok { 0 } else { 1 };
        let _ = jv.terminate(jv_code, run.summary_message().unwrap_or(""));
    }

    let (state_dto, notif_settings) = {
        let mut guard = args.shared_worker.lock_unpoisoned();
        if let Some(stale_count) = detected_stale_locks {
            guard
                .caches
                .dest_stale_locks
                .insert(dest.id.clone(), stale_count);
        }
        if let Some(ts) = prune_succeeded_at {
            let mut ds = guard.load_destination_maintenance_state(&dest.id);
            ds.last_prune_at = Some(ts);
            let _ = guard.store_destination_maintenance_state(&dest.id, &ds);
        }
        let _ = guard.upsert_run_cached(&run, &secret_strs);
        guard.claims.active_runs.remove(run.id());
        guard.release_claim(&dest.id, &mut args.ctx.claim_guard);
        let state_dto = guard.push_tray_state();
        let notif_settings = guard.config.notifications.clone();
        (state_dto, notif_settings)
    };
    if matches!(status, RunStatus::Error | RunStatus::Warning) {
        super::maintenance::notify_maintenance_failed(&notif_settings, &dest.name, &run);
    }

    if let Some(conn) = args.bus.as_ref() {
        emit_run_updated(conn, &run);
        emit_status_changed(conn, &state_dto);
    }

    start_pending_restores(&args.shared_worker, &dest.id);
    drain_queued_backups_async(&args.shared_worker);
}
