// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Guided foreign backup (`kestic:<id>`) and orphaned metadata (`kestic-meta:<old>`) cleanup.

use super::backup::previews::{
    CONSUMABLE_PREVIEW_TTL, PreviewEntry, PreviewState, run_consumable_preview,
};
use super::backup::runner::{load_dest_secrets, secret_strs};
use super::destination::availability::{
    DestinationClaimGuard, drain_queued_backups_async, unlockable_stale_lock_count,
};
use super::error::{
    KesticServiceErr, backup_run_error_kind, localized_backup_run_error, parse_destination_id,
    run_error_detail, service_error_kind,
};
use super::maintenance::run_standalone_prune_step;
use super::removable::{
    maybe_emit_removable_safe_notice, probe_and_apply_removable_if_tracked,
    probe_removable_if_tracked, trigger_pending_removable_reprobe,
};
use super::restore::runner::start_pending_restores;
use super::run::supervision::{
    RunSupervision, SupervisionConfig, finish_run_with_status, write_run_log_best_effort,
};
use super::state::summary::{ActivatedRun, NewActiveRun};
use super::state::{
    DaemonCore, Interruption, ResticDeps, STOPPING, probe_before_run,
    resolve_restic_recording_probe,
};
use crate::dbus_api::ForeignCleanupPreviewStatusDto;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::i18n::tr;
use crate::removable_drives::RemovableDirGuard;
use kestic_core::backup::BackupRunError;
use kestic_core::destination::preflight_check_with_restic;
use kestic_core::maintenance::detect_stale_locks;
use kestic_core::model::{Backup, Destination, DestinationId, Run, RunId, RunStatus};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticFailureKind, ResticRuntime, redact_secrets};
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
use time::OffsetDateTime;
use zbus::Connection;

pub(in crate::service) struct ForeignCleanupPreviewEntry {
    pub(in crate::service) entry: PreviewEntry<ForeignCleanupPreview>,
    pub(in crate::service) destination_id: DestinationId,
    pub(in crate::service) foreign_backup_ids: Vec<String>,
    pub(in crate::service) orphaned_meta_old_ids: Vec<String>,
    pub(in crate::service) previewed_snapshot_ids: Vec<String>,
    pub(in crate::service) completed_at: Option<OffsetDateTime>,
    pub(in crate::service) consumed: bool,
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
    let d_id = parse_destination_id(destination_id)?;
    let (mut dest, backups, deps) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        (dest, guard.config.backups.clone(), guard.restic_deps())
    };
    let mut run_lease = ResticBinaryGate::global().read();
    probe_removable_if_tracked(shared, &mut dest, deps.clock.now_unix_secs())?;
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
    let d_id = parse_destination_id(destination_id)?;
    let foreign_ids = parse_string_list_json(foreign_backup_ids_json, "foreign_backup_ids_json")?;
    let orphaned_ids =
        parse_string_list_json(orphaned_meta_old_ids_json, "orphaned_meta_old_ids_json")?;
    if foreign_ids.is_empty() && orphaned_ids.is_empty() {
        return Err(KesticServiceErr::InvalidInput(
            "foreign cleanup requires at least one selected group".into(),
        ));
    }

    let (mut dest, backups, deps, preview_id, cancel) = {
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
        guard.ephemeral.foreign_cleanup_previews.retain(|_, p| {
            !p.consumed
                && p.completed_at
                    .is_none_or(|t| (now - t) <= CONSUMABLE_PREVIEW_TTL)
        });
        let (entry, cancel) = PreviewEntry::new_running();
        guard.ephemeral.foreign_cleanup_previews.insert(
            preview_id.clone(),
            ForeignCleanupPreviewEntry {
                entry,
                destination_id: d_id,
                foreign_backup_ids: foreign_ids.clone(),
                orphaned_meta_old_ids: orphaned_ids.clone(),
                previewed_snapshot_ids: Vec::new(),
                completed_at: None,
                consumed: false,
            },
        );
        (dest, backups, guard.restic_deps(), preview_id, cancel)
    };

    let shared_worker = Arc::clone(shared);
    let preview_id_worker = preview_id.clone();
    let gate_lease = ResticBinaryGate::global().read();
    thread::spawn(move || {
        let _gate_lease = gate_lease;
        let outcome =
            match probe_removable_if_tracked(&shared_worker, &mut dest, deps.clock.now_unix_secs())
            {
                Ok(()) => run_consumable_preview(&shared_worker, &deps, &cancel, |runtime| {
                    execute_foreign_cleanup_preview(
                        &dest,
                        &backups,
                        &foreign_ids,
                        &orphaned_ids,
                        runtime,
                        Some(&cancel),
                        &[],
                    )
                }),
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
                    let mut pinned = std::collections::BTreeSet::new();
                    for g in &preview.selected_foreign_backups {
                        pinned.extend(g.snapshot_ids.iter().cloned());
                        pinned.extend(g.meta_snapshot_ids.iter().cloned());
                    }
                    for g in &preview.selected_orphaned_meta {
                        pinned.extend(g.snapshot_ids.iter().cloned());
                    }
                    slot.previewed_snapshot_ids = pinned.into_iter().collect();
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
    previewed_snapshot_ids: Vec<String>,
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
    let fresh = slot
        .completed_at
        .is_some_and(|ts| now - ts <= CONSUMABLE_PREVIEW_TTL);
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

fn claim_cleanup_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    destination_id: &str,
    foreign_ids: &[String],
    orphaned_ids: &[String],
    preview_id: &str,
) -> Result<CleanupClaimContext, KesticServiceErr> {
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
    guard.claims.refuse_while_key_flow(d_id)?;
    guard.refuse_while_meta(&dest)?;
    guard.claims.refuse_while_destination_active(d_id)?;
    validate_preview(&guard, preview_id, d_id, foreign_ids, orphaned_ids)?;
    let previewed_snapshot_ids = guard
        .ephemeral
        .foreign_cleanup_previews
        .get(preview_id)
        .map_or_default(|s| s.previewed_snapshot_ids.clone());
    let claim_guard = guard.claim_exclusive_destination(shared, &dest, false)?;
    Ok(CleanupClaimContext {
        dest,
        backups: guard.config.backups.clone(),
        deps: guard.restic_deps(),
        supervision: guard.supervision_config(),
        claim_guard,
        previewed_snapshot_ids,
    })
}

struct LaunchedCleanupRun {
    run: Run,
    cancel: CancelHandle,
    bus: Option<Connection>,
    host_key_failure: Option<(ErrorKind, String)>,
}

fn launch_cleanup_run(
    guard: &mut DaemonCore,
    d_id: &DestinationId,
    ctx: &mut CleanupClaimContext,
    foreign_ids: &[String],
    orphaned_ids: &[String],
    preview_id: &str,
    preflight_res: Result<(), kestic_core::destination::DestinationError>,
) -> Result<LaunchedCleanupRun, KesticServiceErr> {
    if guard.stopping() {
        return Err(KesticServiceErr::Internal(STOPPING.to_string()));
    }
    if guard.claims.has_restore_on(d_id) || guard.claims.has_active_mount(d_id) {
        return Err(KesticServiceErr::RestoreRunning(format!(
            "a restore from destination {d_id} runs or waits"
        )));
    }
    let host_key_failure = match preflight_res {
        Err(err) if err.stops_before_restic() => {
            let b_err = BackupRunError::Destination(err);
            Some((
                backup_run_error_kind(&b_err),
                localized_backup_run_error(&b_err),
            ))
        }
        Err(err) => return Err(KesticServiceErr::DestinationUnreachable(err.to_string())),
        Ok(()) => None,
    };
    validate_preview(guard, preview_id, d_id, foreign_ids, orphaned_ids)?;
    let run = Run::new_maintenance(guard.clock.as_ref(), d_id.clone())
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    guard
        .upsert_run_cached(&run, &[])
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    if let Some(slot) = guard.ephemeral.foreign_cleanup_previews.get_mut(preview_id) {
        slot.consumed = true;
    }
    let ActivatedRun { cancel, conn_opt } = guard.activate_run(
        NewActiveRun {
            run: &run,
            backup_id: None,
            display_name: &ctx.dest.name,
            dest_id: d_id,
        },
        Some(&mut ctx.claim_guard),
    );
    Ok(LaunchedCleanupRun {
        run,
        cancel,
        bus: conn_opt,
        host_key_failure,
    })
}

/// Executes guided foreign cleanup after verifying and consuming `preview_id`.
pub(crate) fn execute_foreign_cleanup_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    foreign_backup_ids_json: &str,
    orphaned_meta_old_ids_json: &str,
    preview_id: &str,
) -> Result<String, KesticServiceErr> {
    let d_id = parse_destination_id(destination_id)?;
    let foreign_ids = parse_string_list_json(foreign_backup_ids_json, "foreign_backup_ids_json")?;
    let orphaned_ids =
        parse_string_list_json(orphaned_meta_old_ids_json, "orphaned_meta_old_ids_json")?;
    if foreign_ids.is_empty() && orphaned_ids.is_empty() {
        return Err(KesticServiceErr::InvalidInput(
            "foreign cleanup requires at least one selected group".into(),
        ));
    }

    let mut run_lease = ResticBinaryGate::global().read();
    let mut ctx = claim_cleanup_destination(
        shared,
        &d_id,
        destination_id,
        &foreign_ids,
        &orphaned_ids,
        preview_id,
    )?;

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
            maybe_emit_removable_safe_notice(shared, &d_id);
            return Err(err);
        }
    };
    run_lease.bind(&resolved.binary);
    let dir_guard = match probe_and_apply_removable_if_tracked(
        shared,
        &mut ctx.dest,
        ctx.deps.clock.now_unix_secs(),
    ) {
        Ok(g) => g,
        Err(err) => {
            {
                let mut guard = shared.lock_unpoisoned();
                guard.release_claim(&d_id, &mut ctx.claim_guard);
                guard.push_state();
            }
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            maybe_emit_removable_safe_notice(shared, &d_id);
            return Err(err);
        }
    };
    let preflight_res = preflight_check_with_restic(&ctx.dest, &ctx.deps.runtime(&resolved));

    let launch_res = {
        let mut guard = shared.lock_unpoisoned();
        guard.record_probe(probe);
        launch_cleanup_run(
            &mut guard,
            &d_id,
            &mut ctx,
            &foreign_ids,
            &orphaned_ids,
            preview_id,
            preflight_res,
        )
    };

    let LaunchedCleanupRun {
        run,
        cancel,
        bus,
        host_key_failure,
    } = match launch_res {
        Ok(ok) => ok,
        Err(err) => {
            drop(dir_guard);
            {
                let mut guard = shared.lock_unpoisoned();
                guard.release_claim(&d_id, &mut ctx.claim_guard);
                guard.push_state();
            }
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            maybe_emit_removable_safe_notice(shared, &d_id);
            return Err(err);
        }
    };
    let run_id = run.id().as_str().to_string();

    let worker_args = CleanupWorkerArgs {
        shared_worker: Arc::clone(shared),
        ctx,
        foreign_ids,
        orphaned_ids,
        resolved,
        run,
        cancel,
        host_key_failure,
        bus,
        dir_guard: Some(dir_guard),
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
    host_key_failure: Option<(ErrorKind, String)>,
    bus: Option<Connection>,
    dir_guard: Option<RemovableDirGuard>,
}

struct CleanupExecOutcome {
    combined_logs: Vec<String>,
    stats: MaintenanceStats,
    last_exit: i32,
    failed: bool,
    error_kind: Option<ErrorKind>,
    failure_detail: Option<String>,
    detected_stale_locks: Option<usize>,
    prune_succeeded_at: Option<OffsetDateTime>,
}

fn run_cleanup_steps(
    args: &CleanupWorkerArgs,
    runtime: &ResticRuntime<'_>,
    secret_strs: &[&str],
    run: &mut Run,
) -> CleanupExecOutcome {
    let dest = &args.ctx.dest;
    let clock = args.ctx.deps.clock.as_ref();
    let mut out = CleanupExecOutcome {
        combined_logs: Vec::new(),
        stats: MaintenanceStats::default(),
        last_exit: 0,
        failed: false,
        error_kind: None,
        failure_detail: None,
        detected_stale_locks: None,
        prune_succeeded_at: None,
    };

    if let Some((kind, detail)) = &args.host_key_failure {
        out.failed = true;
        out.last_exit = 1;
        out.error_kind = Some(*kind);
        out.failure_detail = Some(detail.clone());
        return out;
    }

    let snapshots =
        match list_destination_snapshots_for_delete(dest, runtime, Some(&args.cancel), &[]) {
            Ok(s) => s,
            Err(err) => {
                record_cleanup_err(&mut out, &err, secret_strs, clock);
                return out;
            }
        };
    let all_ids = match validate_and_select_foreign_cleanup(
        &snapshots,
        &args.ctx.backups,
        &args.foreign_ids,
        &args.orphaned_ids,
    ) {
        Ok((_, _, ids)) => {
            let pinned: std::collections::BTreeSet<&str> = args
                .ctx
                .previewed_snapshot_ids
                .iter()
                .map(String::as_str)
                .collect();
            ids.into_iter()
                .filter(|id| pinned.contains(id.as_str()))
                .collect::<Vec<_>>()
        }
        Err(err) => {
            record_cleanup_err(&mut out, &err, secret_strs, clock);
            return out;
        }
    };

    let chunked = execute_foreign_cleanup_forget_chunked_runs(
        dest,
        &all_ids,
        runtime,
        Some(&args.cancel),
        &[],
    );
    for res in &chunked.results {
        run.push_command(res.command_record.clone());
        out.combined_logs.extend(res.timed_log_lines());
        out.last_exit = res.exit_code;
        if res.presentation.kind == ResticFailureKind::AppendOnly {
            out.failed = true;
            out.error_kind = Some(ErrorKind::AppendOnly);
            out.failure_detail = Some(tr(&ErrorKind::AppendOnly.message(None, false)));
            break;
        }
        if res.exit_code != 0 && !args.cancel.is_cancelled() {
            out.failed = true;
            out.error_kind = Some(res.presentation.kind.error_kind());
            out.failure_detail = Some(redact_secrets(
                &res.presentation.detail_or_summary(),
                secret_strs,
            ));
            if (res.exit_code == 11 || res.presentation.kind == ResticFailureKind::RepositoryLocked)
                && let Ok(lock_class) = detect_stale_locks(dest, runtime, &[])
            {
                out.detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
            }
            break;
        }
    }
    if let Some(err) = chunked.error {
        record_cleanup_err(&mut out, &err, secret_strs, clock);
    }

    if !out.failed && !chunked.cancelled && !args.cancel.is_cancelled() {
        let prune = run_standalone_prune_step(
            dest,
            runtime,
            &args.cancel,
            secret_strs,
            clock,
            run,
            &mut out.combined_logs,
        );
        out.last_exit = prune.last_exit;
        if prune.pruned {
            out.stats.pruned = true;
            out.stats.freed_bytes = prune.freed_bytes;
            out.prune_succeeded_at = prune.prune_succeeded_at;
        }
        if prune.detected_stale_locks.is_some() {
            out.detected_stale_locks = prune.detected_stale_locks;
        }
        if prune.failed {
            out.failed = true;
            out.error_kind = prune.error_kind;
            out.failure_detail = prune.failure_detail;
        }
    }
    out
}

fn record_cleanup_err(
    out: &mut CleanupExecOutcome,
    err: &BackupRunError,
    secret_strs: &[&str],
    clock: &dyn kestic_core::clock::Clock,
) {
    out.failed = true;
    out.last_exit = 1;
    out.error_kind = Some(backup_run_error_kind(err));
    let msg = redact_secrets(&run_error_detail(err), secret_strs);
    out.failure_detail = Some(msg.clone());
    out.combined_logs
        .push(kestic_error_line(clock.now_utc(), &msg));
}

fn execute_cleanup_worker(mut args: CleanupWorkerArgs) {
    let dest = &args.ctx.dest;
    let runtime = args.ctx.deps.runtime(&args.resolved);
    let secrets_owned = load_dest_secrets(dest, args.ctx.deps.secret_store.as_ref());
    let secret_strs = secret_strs(&secrets_owned);
    let mut supervision = RunSupervision::start(&args.ctx.supervision, &dest.name, &args.cancel);

    let mut run = args.run.clone();
    let out = run_cleanup_steps(&args, &runtime, &secret_strs, &mut run);
    args.dir_guard = None;
    supervision.stop_cancel_watcher();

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
    } else if out.failed {
        if out.error_kind == Some(ErrorKind::AppendOnly) {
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
        run.set_summary_message(out.failure_detail.clone());
    }

    let log_path = if out.combined_logs.is_empty() {
        None
    } else {
        write_run_log_best_effort(
            &args.shared_worker,
            run.id(),
            &out.combined_logs,
            &secret_strs,
            "foreign cleanup",
        )
    };
    run.set_log_path(log_path);
    let _ = run.set_maintenance_stats(out.stats);
    finish_run_with_status(
        &mut run,
        args.ctx.deps.clock.as_ref(),
        status,
        Some(out.last_exit),
        out.error_kind,
        interruption.map(Interruption::reason),
        "foreign cleanup",
    );
    supervision.terminate_job_view(status, run.summary_message().unwrap_or(""));

    let (state_dto, notif_settings) = {
        let mut guard = args.shared_worker.lock_unpoisoned();
        if let Some(stale_count) = out.detected_stale_locks {
            guard
                .caches
                .dest_stale_locks
                .insert(dest.id.clone(), stale_count);
        }
        if let Some(ts) = out.prune_succeeded_at {
            let mut ds = guard.load_destination_maintenance_state(&dest.id);
            ds.last_prune_at = Some(ts);
            let _ = guard.store_destination_maintenance_state(&dest.id, &ds);
        }
        let _ = guard.upsert_run_cached(&run, &secret_strs);
        guard.claims.active_runs.remove(run.id());
        guard.release_claim(&dest.id, &mut args.ctx.claim_guard);
        if status != RunStatus::Ok {
            guard
                .ephemeral
                .pending_removable_safe_notice
                .remove(&dest.id);
        }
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
    maybe_emit_removable_safe_notice(&args.shared_worker, &dest.id);
    trigger_pending_removable_reprobe(&args.shared_worker, &dest.id);
}
