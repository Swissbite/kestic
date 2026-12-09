// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Targeted snapshot deletion (`StartDeleteSnapshotsPreview`, `DeleteSnapshots`) with atomic
//! preview consumption, exclusive `DestinationClaims`, and `0.18.0`/`0.20.0` safety checks.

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
use crate::dbus_api::DeleteSnapshotsPreviewStatusDto;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::i18n::tr;
use crate::monitors::LogindSleepInhibitor;
use kestic_core::backup::BackupRunError;
use kestic_core::destination::preflight_check_with_restic;
use kestic_core::maintenance::{detect_stale_locks, execute_prune, parse_prune_freed_bytes};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, MaintenanceForget, MaintenanceStats, Run, RunId,
    RunStatus,
};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticFailureKind, ResticRuntime, redact_secrets};
use kestic_core::run::log::kestic_error_line;
use kestic_core::snapshot::ResticSnapshot;
use kestic_core::snapshot::delete::{
    DeleteSnapshotsPreview, execute_delete_forget_ids, execute_delete_snapshots_preview,
    list_destination_snapshots_for_delete, plan_delete_snapshots, validate_delete_snapshot_ids,
};
use kestic_core::snapshot::presence::expected_snapshots;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread;
use time::{Duration, OffsetDateTime};
use zbus::Connection;

const PREVIEW_TTL: Duration = Duration::minutes(10);

/// Stored delete-snapshots preview bound to a destination and sorted snapshot IDs.
pub(in crate::service) struct DeletePreviewEntry {
    pub(in crate::service) entry: PreviewEntry<DeleteSnapshotsPreview>,
    pub(in crate::service) destination_id: DestinationId,
    pub(in crate::service) snapshot_ids: Vec<String>,
    pub(in crate::service) completed_at: Option<OffsetDateTime>,
    pub(in crate::service) consumed: bool,
}

fn parse_snapshot_ids_json(json: &str) -> Result<Vec<String>, KesticServiceErr> {
    let raw: Vec<String> = serde_json::from_str(json)
        .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid snapshot_ids_json: {e}")))?;
    validate_delete_snapshot_ids(&raw).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))
}

fn parse_dest_id(destination_id: &str) -> Result<DestinationId, KesticServiceErr> {
    DestinationId::parse(destination_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))
}

/// Starts an asynchronous `--no-lock` preview for deleting `snapshot_ids_json` on `destination_id`.
pub(crate) fn start_delete_snapshots_preview_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    snapshot_ids_json: &str,
) -> Result<String, KesticServiceErr> {
    let d_id = parse_dest_id(destination_id)?;
    let canonical_ids = parse_snapshot_ids_json(snapshot_ids_json)?;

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
        let backups: Vec<Backup> = guard.config.backups.clone();
        let preview_id = RunId::generate()
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?
            .as_str()
            .to_string();
        let now = guard.clock.now_utc();
        guard.ephemeral.delete_previews.retain(|_, p| {
            !p.consumed
                && p.completed_at
                    .is_none_or(|t| (now - t) < DELETE_PREVIEW_TTL)
        });
        let (entry, cancel) = PreviewEntry::new_running();
        guard.ephemeral.delete_previews.insert(
            preview_id.clone(),
            DeletePreviewEntry {
                entry,
                destination_id: d_id,
                snapshot_ids: canonical_ids.clone(),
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
                execute_delete_snapshots_preview(
                    &dest,
                    &canonical_ids,
                    &backups,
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
        if let Some(slot) = guard.ephemeral.delete_previews.get_mut(&preview_id_worker) {
            match outcome {
                Ok(preview) => {
                    slot.entry.state = if cancel.is_cancelled() {
                        PreviewState::Cancelled
                    } else {
                        PreviewState::Done
                    };
                    slot.entry.result = Some(preview);
                    if slot.entry.state == PreviewState::Done {
                        slot.completed_at = Some(now);
                    }
                }
                Err((cancelled, kind, detail)) => {
                    slot.entry.state = if cancelled {
                        PreviewState::Cancelled
                    } else {
                        PreviewState::Error
                    };
                    slot.entry.error = Some((kind, detail));
                }
            }
        }
    });

    Ok(preview_id)
}

impl DaemonCore {
    pub(crate) fn get_delete_snapshots_preview_status(
        &self,
        preview_id: &str,
    ) -> Result<DeleteSnapshotsPreviewStatusDto, KesticServiceErr> {
        let slot = self
            .ephemeral
            .delete_previews
            .get(preview_id)
            .ok_or_else(|| KesticServiceErr::NotFound(preview_id.to_string()))?;
        Ok(slot.entry.to_status_dto(preview_id))
    }

    pub(crate) fn cancel_delete_snapshots_preview(
        &self,
        preview_id: &str,
    ) -> Result<(), KesticServiceErr> {
        let slot = self
            .ephemeral
            .delete_previews
            .get(preview_id)
            .ok_or_else(|| KesticServiceErr::NotFound(preview_id.to_string()))?;
        slot.entry.cancel.cancel();
        Ok(())
    }
}

struct DeleteClaimContext {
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
    canonical_ids: &[String],
) -> Result<(), KesticServiceErr> {
    if preview_id.trim().is_empty() {
        return Err(KesticServiceErr::PreviewRequired(
            "preview_id is required".into(),
        ));
    }
    let now = guard.clock.now_utc();
    let slot = guard
        .ephemeral
        .delete_previews
        .get(preview_id)
        .ok_or_else(|| KesticServiceErr::PreviewRequired("unknown preview_id".into()))?;

    let fresh = slot.completed_at.is_some_and(|ts| now - ts <= PREVIEW_TTL);
    if slot.consumed
        || slot.entry.state != PreviewState::Done
        || &slot.destination_id != d_id
        || slot.snapshot_ids != canonical_ids
        || !fresh
    {
        return Err(KesticServiceErr::PreviewRequired(
            "delete preview missing, expired, consumed, or mismatched".into(),
        ));
    }
    Ok(())
}

fn consume_preview(
    guard: &mut DaemonCore,
    preview_id: &str,
    d_id: &DestinationId,
    canonical_ids: &[String],
) -> Result<(), KesticServiceErr> {
    validate_preview(guard, preview_id, d_id, canonical_ids)?;
    if let Some(slot) = guard.ephemeral.delete_previews.get_mut(preview_id) {
        slot.consumed = true;
    }
    Ok(())
}

fn claim_delete_destination(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    destination_id: &str,
    canonical_ids: &[String],
    preview_id: &str,
) -> Result<DeleteClaimContext, KesticServiceErr> {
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
    guard.claims.refuse_while_key_flow(d_id)?;
    guard.refuse_while_meta(&dest)?;
    guard.claims.refuse_while_destination_active(d_id)?;

    // Validate preview before acquiring claim, but defer consumption until post-preflight launch.
    validate_preview(&guard, preview_id, d_id, canonical_ids)?;
    let claim_guard = guard.claim_exclusive_destination(shared, &dest, false)?;

    let backups: Vec<Backup> = guard.config.backups.clone();
    Ok(DeleteClaimContext {
        dest,
        backups,
        deps: guard.restic_deps(),
        supervision: guard.supervision_config(),
        claim_guard,
    })
}

/// Deletes `snapshot_ids_json` on `destination_id` after verifying and consuming `preview_id`.
pub(crate) fn delete_snapshots_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    snapshot_ids_json: &str,
    preview_id: &str,
) -> Result<String, KesticServiceErr> {
    let d_id = parse_dest_id(destination_id)?;
    let canonical_ids = parse_snapshot_ids_json(snapshot_ids_json)?;

    let mut run_lease = ResticBinaryGate::global().read();
    let mut ctx =
        claim_delete_destination(shared, &d_id, destination_id, &canonical_ids, preview_id)?;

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
                Ok(hkf) => match validate_preview(&guard, preview_id, &d_id, &canonical_ids) {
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
                            consume_preview(&mut guard, preview_id, &d_id, &canonical_ids)?;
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
                },
            }
        }
    };
    let (run, cancel, conn_opt, host_key_failure) = match launch_res {
        Ok(launched) => launched,
        Err(err) => {
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            return Err(err);
        }
    };

    let run_id_str = run.id.as_str().to_string();
    let shared_worker = Arc::clone(shared);
    thread::spawn(move || {
        let _run_lease = run_lease;
        execute_delete_worker(DeleteWorkerArgs {
            shared_worker,
            ctx,
            resolved,
            canonical_ids,
            run,
            cancel,
            host_key_failure,
            conn_opt,
        });
    });

    Ok(run_id_str)
}

struct DeleteWorkerArgs {
    shared_worker: Arc<Mutex<DaemonCore>>,
    ctx: DeleteClaimContext,
    resolved: ResolvedRestic,
    canonical_ids: Vec<String>,
    run: Run,
    cancel: CancelHandle,
    host_key_failure: Option<(ErrorKind, String)>,
    conn_opt: Option<Connection>,
}

struct DeleteOutcome {
    stats: MaintenanceStats,
    combined_logs: Vec<String>,
    last_exit: i32,
    error_kind: Option<ErrorKind>,
    failure_detail: Option<String>,
    prune_succeeded_at: Option<OffsetDateTime>,
    listed_before: Option<Vec<ResticSnapshot>>,
    detected_stale_locks: Option<u64>,
    forget_succeeded: bool,
    failed: bool,
}

fn run_delete_steps(
    args: &DeleteWorkerArgs,
    runtime: &ResticRuntime<'_>,
    secret_strs: &[&str],
    run: &mut Run,
) -> DeleteOutcome {
    let clock = args.ctx.deps.clock.as_ref();
    let mut out = DeleteOutcome {
        stats: MaintenanceStats::default(),
        combined_logs: Vec::new(),
        last_exit: 0,
        error_kind: None,
        failure_detail: None,
        prune_succeeded_at: None,
        listed_before: None,
        detected_stale_locks: None,
        forget_succeeded: false,
        failed: false,
    };

    if let Some((kind, msg)) = &args.host_key_failure {
        out.last_exit = 1;
        out.error_kind = Some(*kind);
        out.failure_detail = Some(msg.clone());
        out.combined_logs
            .push(kestic_error_line(clock.now_utc(), msg));
        out.failed = true;
        return out;
    }

    // Re-list under exclusive DestinationClaims to eliminate 0.18.0 vs 0.20.0 vanished-ID divergence.
    let snapshots = match list_destination_snapshots_for_delete(
        &args.ctx.dest,
        runtime,
        Some(&args.cancel),
        &[],
    ) {
        Ok(snaps) => snaps,
        Err(err) => {
            out.last_exit = 1;
            out.error_kind = Some(backup_run_error_kind(&err));
            let msg = redact_secrets(&run_error_detail(&err), secret_strs);
            out.failure_detail = Some(msg.clone());
            out.combined_logs
                .push(kestic_error_line(clock.now_utc(), &msg));
            out.failed = true;
            return out;
        }
    };
    let targets = match plan_delete_snapshots(&args.canonical_ids, &snapshots, &args.ctx.backups) {
        Ok((targets, _)) => targets,
        Err(err) => {
            out.last_exit = 1;
            let detail = run_error_detail(&err);
            out.error_kind = Some(if detail.contains("not found on destination") {
                ErrorKind::SnapshotMissing
            } else {
                ErrorKind::Unknown
            });
            let msg = redact_secrets(&detail, secret_strs);
            out.failure_detail = Some(msg.clone());
            out.combined_logs
                .push(kestic_error_line(clock.now_utc(), &msg));
            out.failed = true;
            return out;
        }
    };
    out.listed_before = Some(snapshots);

    let forget_res = match execute_delete_forget_ids(
        &args.ctx.dest,
        &args.canonical_ids,
        runtime,
        Some(&args.cancel),
        &[],
    ) {
        Ok(res) => res,
        Err(err) => {
            out.last_exit = 1;
            out.error_kind = Some(backup_run_error_kind(&err));
            let msg = redact_secrets(&run_error_detail(&err), secret_strs);
            out.failure_detail = Some(msg.clone());
            out.combined_logs
                .push(kestic_error_line(clock.now_utc(), &msg));
            out.failed = true;
            return out;
        }
    };
    run.commands.push(forget_res.command_record.clone());
    out.combined_logs.extend(forget_res.timed_log_lines());
    out.last_exit = forget_res.exit_code;

    if forget_res.presentation.kind == ResticFailureKind::AppendOnly {
        out.error_kind = Some(ErrorKind::AppendOnly);
        out.failure_detail = Some(tr(&ErrorKind::AppendOnly.message(None, false)));
        out.failed = true;
        return out;
    }
    if forget_res.exit_code != 0 {
        out.error_kind = Some(forget_res.presentation.kind.error_kind());
        out.failure_detail = Some(redact_secrets(
            &forget_res.presentation.detail_or_summary(),
            secret_strs,
        ));
        if forget_res.exit_code == 11
            && let Ok(lock_class) = detect_stale_locks(&args.ctx.dest, runtime, &[])
        {
            out.detected_stale_locks = Some(unlockable_stale_lock_count(&lock_class));
        }
        out.failed = true;
        return out;
    }

    // `forget` exited 0: record removed counts per backup even if cancel races right after.
    let mut counts: BTreeMap<BackupId, u64> = BTreeMap::new();
    for t in targets {
        *counts.entry(t.backup_id).or_insert(0) += 1;
    }
    out.stats.forgets = counts
        .into_iter()
        .map(|(backup_id, count)| MaintenanceForget {
            backup_id,
            removed_snapshots: Some(count),
        })
        .collect();
    out.forget_succeeded = true;

    if args.cancel.is_cancelled() {
        return out;
    }

    match execute_prune(&args.ctx.dest, runtime, Some(&args.cancel), &[]) {
        Ok(prune_res) => {
            run.commands.push(prune_res.command_record.clone());
            out.combined_logs.extend(prune_res.timed_log_lines());
            out.last_exit = prune_res.exit_code;
            if prune_res.presentation.kind == ResticFailureKind::AppendOnly {
                out.failed = true;
                out.error_kind = Some(ErrorKind::AppendOnly);
                out.failure_detail = Some(tr(&ErrorKind::AppendOnly.message(None, false)));
            } else if prune_res.exit_code == 0 {
                out.stats.pruned = true;
                out.stats.freed_bytes = parse_prune_freed_bytes(&prune_res.log_lines);
                out.prune_succeeded_at = Some(clock.now_utc());
            } else if !args.cancel.is_cancelled() {
                out.failed = true;
                out.error_kind = Some(prune_res.presentation.kind.error_kind());
                out.failure_detail = Some(redact_secrets(
                    &prune_res.presentation.detail_or_summary(),
                    secret_strs,
                ));
            }
        }
        Err(err) => {
            if !args.cancel.is_cancelled() {
                out.failed = true;
                out.last_exit = 1;
                out.error_kind = Some(backup_run_error_kind(&err));
                let msg = redact_secrets(&run_error_detail(&err), secret_strs);
                out.failure_detail = Some(msg.clone());
                out.combined_logs
                    .push(kestic_error_line(clock.now_utc(), &msg));
            }
        }
    }

    out
}

fn execute_delete_worker(mut args: DeleteWorkerArgs) {
    let dest = &args.ctx.dest;
    let runtime = args.ctx.deps.runtime(&args.resolved);
    let secrets_owned = load_dest_secrets(dest, args.ctx.deps.secret_store.as_ref());
    let secret_strs = secret_strs(&secrets_owned);
    let logind_sleep_guard = LogindSleepInhibitor::acquire(&args.ctx.supervision.monitor_bus);
    let mut supervision = RunSupervision::start(&args.ctx.supervision, &dest.name, &args.cancel);

    let mut run = args.run.clone();
    let out = run_delete_steps(&args, &runtime, &secret_strs, &mut run);

    let interruption = args
        .shared_worker
        .lock_unpoisoned()
        .claims
        .active_runs
        .get(&run.id)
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
        run.interruption_reason = Some(cause.reason());
        run.summary_message = Some(cause.summary());
    } else if run.summary_message.is_none() {
        run.summary_message = out.failure_detail.clone();
    }

    let log_path = if out.combined_logs.is_empty() {
        None
    } else {
        args.shared_worker
            .lock_unpoisoned()
            .history
            .write_redacted_log(&run.id, &out.combined_logs, &secret_strs)
            .ok()
    };
    run.log_path = log_path;
    run.maintenance = Some(out.stats.clone());
    if matches!(status, RunStatus::Error | RunStatus::Warning) {
        run.error_kind = out.error_kind;
    }
    run.finish(args.ctx.deps.clock.as_ref(), status, Some(out.last_exit));

    if let Some(jv) = supervision.job_view.take() {
        let jv_code = if status == RunStatus::Ok { 0 } else { 1 };
        let _ = jv.terminate(jv_code, run.summary_message.as_deref().unwrap_or(""));
    }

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
        if out.forget_succeeded
            && let Some(before) = &out.listed_before
        {
            let deleted: HashSet<&str> = args.canonical_ids.iter().map(String::as_str).collect();
            let remaining: Vec<ResticSnapshot> = before
                .iter()
                .filter(|s| !deleted.contains(s.id.as_str()))
                .cloned()
                .collect();
            let backup_ids: Vec<BackupId> = args.ctx.backups.iter().map(|b| b.id.clone()).collect();
            let configured: Vec<&str> = backup_ids.iter().map(BackupId::as_str).collect();
            let expected = expected_snapshots(&guard.caches.runs, &backup_ids, &dest.id);
            guard
                .caches
                .missing_snapshots
                .record(&expected, &remaining, &configured);
        }
        let _ = guard.upsert_run_cached(&run, &secret_strs);
        guard.claims.active_runs.remove(&run.id);
        guard.release_claim(&dest.id, &mut args.ctx.claim_guard);
        let state_dto = guard.push_tray_state();
        let notif_settings = guard.config.notifications.clone();
        (state_dto, notif_settings)
    };

    if let Some(mut inh) = logind_sleep_guard {
        inh.release();
    }
    if status == RunStatus::Error {
        super::maintenance::notify_maintenance_failed(&notif_settings, &dest.name, &run);
    }
    if let Some(conn) = args.conn_opt {
        emit_run_updated(&conn, &run);
        emit_status_changed(&conn, &state_dto);
    }

    start_pending_restores(&args.shared_worker, &dest.id);
    drain_queued_backups_async(&args.shared_worker);
}
