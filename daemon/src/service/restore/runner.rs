// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `StartRestore`: checks the request, the target and (at the original location or in a folder
//! with content) the preview, then runs `restic restore` as a run of the kind `Restore`.
//! Restores keep their own accounting: they run beside backups and other restores, wait for
//! maintenance of their destination, and maintenance waits for them.

use crate::dbus_api::RestoreRequest;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::i18n::{i18n, i18np, tr, tr_text};
use crate::job_view::{JobDestination, JobViewHandle};
use crate::notifications::{KesticEvent, send_event_notification};
use crate::service::backup::runner::{load_dest_secrets, secret_strs};
use crate::service::destination::availability::{
    apply_single_removable_probe, dispatch_uuid_mismatch_notices, maybe_emit_removable_safe_notice,
    probe_removable_for_run, unlockable_stale_lock_count,
};
use crate::service::error::{
    KesticServiceErr, backup_run_error_kind, invalid, localized_backup_run_error,
    service_error_kind,
};
use crate::service::removable::trigger_pending_removable_reprobe;
use crate::service::restore::preview::{RestoreContext, RestoreParams, check_params, fingerprint};
use crate::service::restore::snapshot_queries::QueryResult;
use crate::service::run::progress::{publish_run_progress, should_publish_error};
use crate::service::run::supervision::{
    JobViewProgress, RunSupervision, SupervisionConfig, update_job_view,
};
use crate::service::state::summary::{ActivatedRun, NewActiveRun};
use crate::service::state::{DaemonCore, Interruption, ResticDeps, STOPPING, probe_for_run};
use kestic_core::backup::{BackupRunError, SnapshotListAccess};
use kestic_core::destination::DestinationError;
use kestic_core::destination::local::file_url;
use kestic_core::maintenance::detect_stale_locks_after_host_key_check;
use kestic_core::model::{
    BackupId, DestinationId, PendingReason, RestoreStats, Run, RunId, RunStatus,
};
use kestic_core::mount::shorten_home;
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::{ReadLease, ResticBinaryGate};
use kestic_core::restic::{CancelHandle, ResticStatusMessage, redact_secrets};
use kestic_core::restore::preview::{
    blocked_above_selection, selection_reaches_folder, special_file_in_selection,
};
use kestic_core::restore::target::{
    PreviewAcceptance, PreviewMatchInput, TargetCheck, check_target, create_restore_folder,
    evaluate_preview_for_restore, lies_inside, preview_matches, preview_required,
    remove_empty_folders,
};
use kestic_core::restore::{
    RestorePlan, RestoreRun, RestoreStreamEvent, RestoreTarget, execute_restore, resolve_plan,
};
use kestic_core::run::log::kestic_error_line;
use kestic_core::snapshot::query_list::QueryState;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::transfer_speed::TransferSpeed;
use kestic_i18n::codes::{
    ErrorKind, RestoreTargetCode, RunKindCode, RunProgressPhase, ServiceErrorCode,
};
use kestic_i18n::messages::{Label, nothing_restored_message};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use zbus::Connection;

/// A restore waiting for maintenance of its destination to end.
pub(in crate::service) struct PendingRestore {
    pub(in crate::service) run: Run,
    setup: RestoreSetup,
}

/// What an accepted restore holds until its run ends.
pub(in crate::service) struct RestoreClaim {
    pub(in crate::service) destination_id: DestinationId,
    /// The resolved target folder; a second restore into it is refused meanwhile.
    pub(in crate::service) target: PathBuf,
}

/// Everything a restore run needs once it starts.
#[derive(Clone)]
struct RestoreSetup {
    ctx: RestoreContext,
    params: RestoreParams,
    target: RestoreTarget,
    check: TargetCheck,
    /// Plan, backup and kept files of the matching preview, when one was given.
    from_preview: Option<PreviewFacts>,
    /// The folders this restore created for its new folder, outermost first; they are removed
    /// again when the restore ends and they are still empty.
    created: Vec<PathBuf>,
}

#[derive(Clone)]
struct PreviewFacts {
    /// The preview ran the dry runs (it was made for a target that needed them).
    dry_run: bool,
    /// The target check of the preview; it may refuse a target the check without the snapshot
    /// accepts (a repository below it that the selection reaches).
    target_code: RestoreTargetCode,
    plan: RestorePlan,
    files_kept: u64,
    backup: Option<(BackupId, String)>,
}

/// A target the restore cannot write to is refused before any restic process starts.
fn refuse_unusable(check: &TargetCheck) -> Result<(), KesticServiceErr> {
    if !check.resolved_is_utf8() {
        return Err(invalid(format!(
            "{}: the real path of the target folder is not valid UTF-8",
            check.resolved.display()
        )));
    }
    if check.usable() {
        return Ok(());
    }
    Err(invalid(format!(
        "{}: {}",
        check.code.as_str(),
        check.resolved.display()
    )))
}

/// Creates the new folder of a restore (and the folder holding it); only this leaf is ever
/// created, never a missing original location.
fn create_new_folder(setup: &mut RestoreSetup) -> Result<(), KesticServiceErr> {
    if !(setup.check.missing && matches!(setup.target, RestoreTarget::NewFolder { .. })) {
        return Ok(());
    }
    let created = create_restore_folder(std::path::Path::new(setup.target.dir()))
        .map_err(|e| invalid(e.to_string()))?;
    setup.created.extend(created);
    Ok(())
}

/// Removes the folders the restore created while they are empty.
fn remove_created_if_empty(setup: &RestoreSetup) {
    remove_empty_folders(&setup.created);
}

/// Creates a missing new folder and checks it again. It runs after the restic probe, so a
/// start that fails before leaves no folder behind.
fn make_target(setup: &mut RestoreSetup) -> Result<(), KesticServiceErr> {
    if !setup.check.missing {
        return Ok(());
    }
    create_new_folder(setup)?;
    setup.check = check_target(&setup.target, setup.ctx.repositories());
    refuse_unusable(&setup.check)?;
    if setup.check.code == RestoreTargetCode::ExistsNotEmpty
        && !setup.from_preview.as_ref().is_some_and(|f| f.dry_run)
    {
        return Err(KesticServiceErr::PreviewRequired(
            "the new folder has content now".to_string(),
        ));
    }
    Ok(())
}

/// The facts of preview `preview_id` when it is done, at most ten minutes old (by the clock),
/// made for exactly these parameters and not used by another restore yet; `None` otherwise.
fn matching_preview(
    core: &DaemonCore,
    preview_id: Option<&str>,
    setup: &RestoreSetup,
) -> Option<PreviewFacts> {
    let query = core.ephemeral.snapshot_queries.peek(preview_id?)?;
    let result = query.result.as_ref()?.lock();
    let QueryResult::RestorePreview(preview) = &*result else {
        return None;
    };
    let wanted = fingerprint(&setup.ctx, &setup.params, &setup.target, &setup.check);
    preview_matches(&PreviewMatchInput {
        is_done: query.state == QueryState::Done,
        finished_at: query.finished_at,
        now: core.clock.now_utc(),
        used: preview.used,
        preview_fingerprint: &preview.fingerprint,
        wanted_fingerprint: &wanted,
    })
    .then(|| PreviewFacts {
        dry_run: preview.dry_run,
        target_code: preview.check.code,
        plan: preview.plan.clone(),
        files_kept: preview.classification.counts.kept_files,
        backup: preview.backup.clone(),
    })
}

/// Checks a `StartRestore` request and returns the setup, before anything is written or started.
fn prepare_setup(
    shared: &Arc<Mutex<DaemonCore>>,
    request: &RestoreRequest,
) -> Result<(RestoreSetup, ResticDeps, SupervisionConfig), KesticServiceErr> {
    let destination_id = DestinationId::parse(&request.destination_id).map_err(invalid)?;
    let params = check_params(
        &request.snapshot_id,
        &request.selection,
        Some(&request.target),
        request.overwrite,
    )?;
    let target = params
        .target
        .clone()
        .ok_or_else(|| invalid("restore without target"))?;
    let (ctx, deps, supervision) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&destination_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        (
            RestoreContext::from_config(&guard.config, dest, guard.timezone.clone())
                .with_kestic_dirs(&guard.config_path, &guard.state_dir),
            guard.restic_deps(),
            guard.supervision_config(),
        )
    };
    // Checked again right before the start, so a folder that went missing meanwhile is caught.
    let first_check = check_target(&target, ctx.repositories());
    refuse_unusable(&first_check)?;
    if lies_inside(&first_check.resolved, &ctx.kestic_dirs) {
        return Err(invalid(format!(
            "{}: {}",
            RestoreTargetCode::KesticData.as_str(),
            first_check.resolved.display()
        )));
    }
    let mut setup = RestoreSetup {
        ctx,
        params,
        target,
        check: first_check,
        from_preview: None,
        created: Vec::new(),
    };
    let required = preview_required(&setup.target, &setup.check);
    let facts = matching_preview(
        &shared.lock_unpoisoned(),
        request.preview_id.as_deref(),
        &setup,
    );
    match evaluate_preview_for_restore(
        required,
        facts.as_ref().map(|f| f.target_code),
        facts.as_ref().map(|f| f.dry_run),
    ) {
        PreviewAcceptance::Accepted => {}
        PreviewAcceptance::BlockedTarget(code) => {
            return Err(invalid(format!(
                "{}: {}",
                code.as_str(),
                setup.check.resolved.display()
            )));
        }
        PreviewAcceptance::PreviewRequired => {
            return Err(KesticServiceErr::PreviewRequired(
                "no finished, fresh preview with these parameters".to_string(),
            ));
        }
    }
    setup.from_preview = facts;
    Ok((setup, deps, supervision))
}

/// Accepts a checked restore: a second restore into the same target folder, a folder below it
/// or one above it is refused while the first one starts, waits or runs. Returns the new run,
/// not yet recorded.
fn claim(shared: &Arc<Mutex<DaemonCore>>, setup: &RestoreSetup) -> Result<Run, KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    let dest_id = &setup.ctx.destination.id;
    // Removed or changed while the request was checked: restic would run against the old
    // settings.
    match guard.config.destination(dest_id) {
        None => return Err(KesticServiceErr::NotFound(dest_id.to_string())),
        Some(current) if current != &setup.ctx.destination => {
            return Err(invalid(format!(
                "destination {dest_id} changed while the restore was checked; try again"
            )));
        }
        Some(_) => {}
    }
    // A target inside another restore's target, or holding it, would have the two runs write
    // the same files.
    let target = &setup.check.resolved;
    if guard.claims.has_overlapping_restore_target(target) {
        return Err(KesticServiceErr::AlreadyRunning(format!(
            "a restore into {} already runs or waits",
            target.display()
        )));
    }
    // The preview named the snapshot's backup already; without one the worker sets it once
    // restic has read the snapshot.
    let backup_id = setup
        .from_preview
        .as_ref()
        .and_then(|f| f.backup.as_ref())
        .map(|(id, _)| id.clone());
    let run = Run::new_pending_restore(
        guard.clock.as_ref(),
        setup.ctx.destination.id.clone(),
        backup_id,
        PendingReason::Queued,
    )
    .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    guard.claims.insert_restore_claim(
        run.id().clone(),
        RestoreClaim {
            destination_id: setup.ctx.destination.id.clone(),
            target: target.clone(),
        },
    );
    Ok(run)
}

struct ReadyRestic {
    resolved: ResolvedRestic,
    lease: ReadLease<'static>,
}

/// Probes restic and creates the new folder of a claimed restore.
fn accept(
    shared: &Arc<Mutex<DaemonCore>>,
    setup: &mut RestoreSetup,
    deps: &ResticDeps,
) -> Result<ReadyRestic, KesticServiceErr> {
    let mut lease = ResticBinaryGate::global().read();
    let resolved = match probe_for_run(
        &deps.provider,
        deps.secret_store.as_ref(),
        deps.program_search_path.as_deref(),
    ) {
        (_, Ok(resolved)) => resolved,
        (probe, Err(err)) => {
            shared.lock_unpoisoned().record_probe(probe);
            return Err(err);
        }
    };
    lease.bind(&resolved.binary);
    make_target(setup)?;
    Ok(ReadyRestic { resolved, lease })
}

/// Starts a restore (`StartRestore`); returns its run ID. While maintenance runs on the
/// destination, the run waits as `ausstehend` (queue) and starts after it.
pub(crate) fn start_restore_async(
    shared: &Arc<Mutex<DaemonCore>>,
    request_json: &str,
) -> Result<String, KesticServiceErr> {
    let request: RestoreRequest = serde_json::from_str(request_json)
        .map_err(|e| invalid(format!("invalid restore request JSON: {e}")))?;
    let (mut setup, deps, supervision) = prepare_setup(shared, &request)?;
    let mut run = claim(shared, &setup)?;
    let ready = match accept(shared, &mut setup, &deps) {
        Ok(ready) => ready,
        Err(err) => {
            remove_created_if_empty(&setup);
            shared.lock_unpoisoned().release_restore(run.id());
            maybe_emit_removable_safe_notice(shared, &setup.ctx.destination.id);
            return Err(err);
        }
    };

    let dest_id = setup.ctx.destination.id.clone();
    let launch_outcome = {
        let mut guard = shared.lock_unpoisoned();
        // The daemon stopped meanwhile: nothing would start or clean up this restore any more.
        if guard.stopping() {
            remove_created_if_empty(&setup);
            guard.release_restore(run.id());
            return Err(KesticServiceErr::Internal(STOPPING.to_string()));
        }
        // A preview shows what one restore would do; a second restore with it could overwrite
        // what the user changed after the first.
        if setup.from_preview.is_some()
            && let Some(id) = request.preview_id.as_deref()
        {
            guard.mark_preview_used(id);
        }
        let run_id = run.id().as_str().to_string();
        if guard.has_exclusive_run(&dest_id) {
            drop(ready);
            let _ = run.set_restore_stats(base_stats(&setup));
            if let Err(err) = guard.upsert_run_cached(&run, &[]) {
                remove_created_if_empty(&setup);
                guard.release_restore(run.id());
                Err(KesticServiceErr::Internal(err.to_string()))
            } else {
                let conn = guard.conn.clone();
                guard.ephemeral.pending_restores.push(PendingRestore {
                    run: run.clone(),
                    setup,
                });
                guard.push_state();
                if let Some(conn) = conn {
                    emit_run_updated(&conn, &run);
                }
                Ok(run_id)
            }
        } else {
            launch(shared, &mut guard, run, setup, deps, supervision, ready).map(|()| run_id)
        }
    };
    if launch_outcome.is_err() {
        maybe_emit_removable_safe_notice(shared, &dest_id);
    }
    launch_outcome
}

/// Registers `run` as active and starts its worker thread. A run that cannot be recorded ends
/// its claim and leaves no new folder behind.
fn launch(
    shared: &Arc<Mutex<DaemonCore>>,
    guard: &mut DaemonCore,
    mut run: Run,
    setup: RestoreSetup,
    deps: ResticDeps,
    supervision: SupervisionConfig,
    ready: ReadyRestic,
) -> Result<(), KesticServiceErr> {
    run.start(guard.clock.as_ref())
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    let _ = run.set_restore_stats(base_stats(&setup));
    if let Err(err) = guard.upsert_run_cached(&run, &[]) {
        remove_created_if_empty(&setup);
        guard.release_restore(run.id());
        return Err(KesticServiceErr::Internal(err.to_string()));
    }
    let ActivatedRun { cancel, conn_opt } = guard.activate_run(
        NewActiveRun {
            run: &run,
            backup_id: None,
            display_name: &setup.ctx.destination.name,
            dest_id: &setup.ctx.destination.id,
        },
        None,
    );
    let shared_worker = Arc::clone(shared);
    thread::spawn(move || {
        restore_worker(RestoreWorker {
            shared: shared_worker,
            run,
            setup,
            deps,
            supervision,
            resolved: ready.resolved,
            _run_lease: ready.lease,
            cancel,
            conn: conn_opt,
            speed: TransferSpeed::new(),
            errors: 0,
            last_elapsed_secs: 0,
            last_error_published_at: None,
        });
    });
    Ok(())
}

impl DaemonCore {
    /// Marks preview `preview_id` as used by an accepted restore.
    fn mark_preview_used(&mut self, preview_id: &str) {
        let now = self.clock.now_utc();
        if let Some(result) = self
            .ephemeral
            .snapshot_queries
            .fetch(preview_id, now)
            .and_then(|q| q.result.as_ref())
            && let QueryResult::RestorePreview(preview) = &mut *result.lock()
        {
            preview.used = true;
        }
    }

    /// Removes the empty new folders of the restores still waiting when the daemon stops; their
    /// runs count as interrupted at the next start.
    pub(in crate::service) fn drop_pending_restores(&mut self) {
        let pending = std::mem::take(&mut self.ephemeral.pending_restores);
        for p in &pending {
            remove_created_if_empty(&p.setup);
            self.release_restore(p.run.id());
        }
    }

    /// Ends the claim of restore `run_id` (its run has ended or never started).
    fn release_restore(&mut self, run_id: &RunId) {
        self.claims.release_restore(run_id);
    }

    /// Ends the waiting restore `run_id` as cancelled; `false` when no restore waits under it.
    pub(in crate::service) fn cancel_pending_restore(&mut self, run_id: &RunId) -> bool {
        let Some(mut pending) = self.ephemeral.take_pending_restore(run_id) else {
            return false;
        };
        let clock = Arc::clone(&self.clock);
        let _ = pending.run.finish_cancelled(clock.as_ref(), None);
        pending
            .run
            .set_summary_message(Some(tr(&ErrorKind::Cancelled.message(None, false))));
        self.end_pending(&pending.run, &pending.setup);
        true
    }

    /// Records the end of a restore that never started and ends its claim.
    fn end_pending(&mut self, run: &Run, setup: &RestoreSetup) {
        remove_created_if_empty(setup);
        self.release_restore(run.id());
        if let Err(err) = self.upsert_run_cached(run, &[]) {
            eprintln!(
                "kestic-daemon: failed to record restore {}: {err}",
                run.id()
            );
        }
        let conn = self.conn.clone();
        self.push_state();
        if let Some(conn) = conn {
            emit_run_updated(&conn, run);
        }
    }
}

/// Checks the target of a restore again right before restic starts: the folder must still be
/// the one that was checked (and previewed), it must exist, and where it now needs a preview,
/// the one the restore was accepted with must have run the dry runs. The age of that preview
/// counted when the restore was accepted. The reason goes into the run history, so it is said
/// in the daemon's language.
fn recheck_target(setup: &mut RestoreSetup) -> Result<(), String> {
    let accepted = setup.check.resolved.clone();
    setup.check = check_target(&setup.target, setup.ctx.repositories());
    let path = setup.check.resolved.to_string_lossy().into_owned();
    if !setup.check.resolved_is_utf8() || setup.check.resolved != accepted {
        return Err(tr_text(&ErrorKind::InvalidTarget.text(Some(&path))));
    }
    // The folder was there (or created) when the restore was accepted; restic would create a
    // missing one with all its parents.
    let code = if setup.check.missing {
        RestoreTargetCode::MissingMappedDir
    } else {
        setup.check.code
    };
    if !matches!(
        code,
        RestoreTargetCode::Ok | RestoreTargetCode::ExistsNotEmpty
    ) {
        return Err(code.message(&path).map_or_else(|| path.clone(), |m| tr(&m)));
    }
    // Kestic's own folders, which may have moved under the target since it was accepted.
    if lies_inside(&setup.check.resolved, &setup.ctx.kestic_dirs) {
        return Err(RestoreTargetCode::KesticData
            .message(&path)
            .map_or_else(|| path.clone(), |m| tr(&m)));
    }
    if preview_required(&setup.target, &setup.check)
        && !setup.from_preview.as_ref().is_some_and(|f| f.dry_run)
    {
        return Err(tr(&ServiceErrorCode::PreviewRequired.message()));
    }
    Ok(())
}

/// What changed at the target since the preview and makes restic write elsewhere, fail midway,
/// hang, or write into a repository or Kestic's own folders; checked without the walked tree,
/// for the selected entries. `None` when restic may start.
fn refused_right_before_run(plan: &RestorePlan, setup: &RestoreSetup) -> Option<BackupRunError> {
    let selection = &setup.params.selection;
    let target = &setup.check.resolved;
    let invalid_target = |path: String| BackupRunError::InvalidTarget {
        reason: tr_text(&ErrorKind::InvalidTarget.text(Some(&path))),
        path,
    };
    // A folder above the selection that became a link or a file; a FIFO, socket or device in
    // place of a selected entry, where restic would hang.
    if let Some(path) = blocked_above_selection(plan, selection, target)
        .into_iter()
        .next()
        .or_else(|| special_file_in_selection(plan, selection, target))
    {
        return Some(invalid_target(path));
    }
    let folders = [
        (
            setup.ctx.repositories(),
            RestoreTargetCode::InsideRepository,
        ),
        (&setup.ctx.kestic_dirs[..], RestoreTargetCode::KesticData),
    ];
    folders.into_iter().find_map(|(dirs, code)| {
        selection_reaches_folder(plan, selection, target, dirs).map(|path| {
            let shown = target.to_string_lossy().into_owned();
            BackupRunError::InvalidTarget {
                reason: code
                    .message(&shown)
                    .map_or_else(|| shown.clone(), |m| tr(&m)),
                path,
            }
        })
    })
}

/// Starts the waiting restores of every destination (after waking up).
pub(in crate::service) fn start_all_pending_restores(shared: &Arc<Mutex<DaemonCore>>) {
    let mut dests: Vec<DestinationId> = Vec::new();
    for pending in &shared.lock_unpoisoned().ephemeral.pending_restores {
        if !dests.contains(pending.run.destination_id()) {
            dests.push(pending.run.destination_id().clone());
        }
    }
    for dest in dests {
        start_pending_restores(shared, &dest);
    }
}

/// Starts the restores that waited for maintenance on `dest_id` to end.
pub(in crate::service) fn start_pending_restores(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
) {
    let waiting: Vec<RunId> = shared
        .lock_unpoisoned()
        .ephemeral
        .pending_restores
        .iter()
        .filter(|p| p.run.destination_id() == dest_id)
        .map(|p| p.run.id().clone())
        .collect();
    for run_id in waiting {
        start_pending_restore(shared, dest_id, &run_id);
    }
}

/// Starts the waiting restore `run_id`. It stays in the queue (and so can be cancelled) while
/// its target is checked and restic is probed; only under the lock it leaves the queue and
/// becomes active in one step.
fn start_pending_restore(shared: &Arc<Mutex<DaemonCore>>, dest_id: &DestinationId, run_id: &RunId) {
    let (mut setup, deps) = {
        let guard = shared.lock_unpoisoned();
        // Nothing starts while the system goes to sleep (waking up starts the waiting ones) or
        // the daemon stops.
        if guard.sleep_in_progress || guard.stopping() || guard.has_exclusive_run(dest_id) {
            return;
        }
        let Some(pending) = guard
            .ephemeral
            .pending_restores
            .iter()
            .find(|p| p.run.id() == run_id)
        else {
            return;
        };
        (pending.setup.clone(), guard.restic_deps())
    };
    // Like a run that fails, a restore that cannot start says why in the daemon's language and
    // keeps its error code for the run detail.
    let ready = recheck_target(&mut setup)
        .map_err(|reason| (reason, ErrorKind::InvalidTarget))
        .and_then(|()| {
            let mut lease = ResticBinaryGate::global().read();
            probe_for_run(
                &deps.provider,
                deps.secret_store.as_ref(),
                deps.program_search_path.as_deref(),
            )
            .1
            .map(|resolved| {
                lease.bind(&resolved.binary);
                ReadyRestic { resolved, lease }
            })
            .map_err(|e| localized_start_failure(&e))
        });
    let mut guard = shared.lock_unpoisoned();
    // Maintenance or a backup's `forget` may have claimed the destination meanwhile.
    if guard.sleep_in_progress || guard.stopping() || guard.has_exclusive_run(dest_id) {
        return;
    }
    let Some(PendingRestore { mut run, .. }) = guard.ephemeral.take_pending_restore(run_id) else {
        return;
    };
    let supervision = guard.supervision_config();
    let started = ready.and_then(|ready| {
        launch(
            shared,
            &mut guard,
            run.clone(),
            setup.clone(),
            deps,
            supervision,
            ready,
        )
        .map_err(|e| localized_start_failure(&e))
    });
    if let Err((text, kind)) = started {
        let clock = Arc::clone(&guard.clock);
        let _ = run.set_restore_stats(RestoreStats {
            error_kind: Some(kind),
            ..base_stats(&setup)
        });
        run.set_summary_message(Some(text));
        let _ = run.finish_error(clock.as_ref(), None, Some(kind));
        guard
            .ephemeral
            .pending_removable_safe_notice
            .remove(dest_id);
        guard.end_pending(&run, &setup);
        let window_active = guard.window_active;
        drop(guard);
        if !window_active {
            notify_restore_finished(&setup.ctx.destination.name, &run);
        }
        maybe_emit_removable_safe_notice(shared, dest_id);
    }
}

/// The text and error code of a waiting restore that could not start.
fn localized_start_failure(err: &KesticServiceErr) -> (String, ErrorKind) {
    let kind = service_error_kind(err);
    if kind == ErrorKind::Unknown {
        eprintln!("kestic-daemon: waiting restore could not start: {err}");
    }
    (tr(&kind.message(None, false)), kind)
}

/// Tells the user that a restore from `destination_name` ended, with its summary.
fn notify_restore_finished(destination_name: &str, run: &Run) {
    let title = i18n("Restore from %1 finished").subs(&[destination_name]);
    let body = run.summary_message().unwrap_or_default();
    let _ = send_event_notification(restore_finished_event(run.status()), &title, body);
}

/// The notification event of a restore that ended with `status`: an error stays on screen.
fn restore_finished_event(status: RunStatus) -> KesticEvent {
    if status == RunStatus::Error {
        KesticEvent::RestoreFailed
    } else {
        KesticEvent::RestoreFinished
    }
}

struct RestoreWorker {
    shared: Arc<Mutex<DaemonCore>>,
    run: Run,
    setup: RestoreSetup,
    deps: ResticDeps,
    supervision: SupervisionConfig,
    resolved: ResolvedRestic,
    /// Held until the restore has ended, so the app-managed restic is not replaced between its
    /// restic processes.
    _run_lease: ReadLease<'static>,
    cancel: CancelHandle,
    conn: Option<Connection>,
    /// The speed from the growth of the bytes restored between status lines.
    speed: TransferSpeed,
    errors: u64,
    last_elapsed_secs: u64,
    last_error_published_at: Option<time::OffsetDateTime>,
}

/// What the restic part of a restore ended with.
struct RestoreOutcome {
    plan: Option<RestorePlan>,
    result: Result<RestoreRun, BackupRunError>,
}

impl RestoreOutcome {
    /// A restore that ended before restic restored anything.
    fn failed(err: BackupRunError) -> Self {
        Self {
            plan: None,
            result: Err(err),
        }
    }
}

impl RestoreWorker {
    /// Shows the backup of the snapshot on the run once restic named it.
    fn set_backup(&mut self, backup: Option<(BackupId, String)>) {
        let Some((backup_id, name)) = backup else {
            return;
        };
        let _ = self.run.attach_restore_backup(backup_id);
        let mut guard = self.shared.lock_unpoisoned();
        let _ = guard.upsert_run_cached(&self.run, &[]);
        if let Some(entry) = guard.claims.active_runs.get_mut(self.run.id()) {
            entry.run = self.run.clone();
            entry.backup_name.clone_from(&name);
            entry.progress.backup_name = name;
            // Only the progress names the backup: the run must not count as that backup running.
            entry.progress.backup_id = self.run.backup_id().map(|id| id.as_str().to_string());
        }
        drop(guard);
        if let Some(conn) = &self.conn {
            emit_run_updated(conn, &self.run);
        }
    }

    fn publish_job_view(
        job_view: Option<&JobViewHandle>,
        p: &crate::dbus_api::ActiveRunProgressDto,
        elapsed_secs: u64,
    ) {
        if let Some(jv) = job_view {
            update_job_view(
                jv,
                &JobViewProgress {
                    name: &p.backup_name,
                    kind: RunKindCode::Restore,
                    phase: p.phase,
                    percent_done: p.percent_done,
                    bytes_done: p.bytes_done,
                    total_bytes: p.total_bytes,
                    speed_bps: p.speed_bps,
                    elapsed_secs,
                    errors: p.errors,
                },
            );
        }
    }

    fn report(&mut self, status: &ResticStatusMessage, job_view: Option<&JobViewHandle>) {
        let now = self.deps.clock.now_utc();
        let speed = self.speed.update(now, status.bytes_done.unwrap_or(0));
        let elapsed_secs = status.seconds_elapsed.unwrap_or(0);
        self.last_elapsed_secs = elapsed_secs;
        self.last_error_published_at = Some(now);
        let errors = self.errors;
        let progress = publish_run_progress(&self.shared, self.run.id(), self.conn.as_ref(), |p| {
            let total = status.total_bytes.unwrap_or(0);
            p.phase = if total > 0 {
                RunProgressPhase::ScanFinished
            } else {
                RunProgressPhase::Scanning
            };
            let percent = (status.percent_done * 100.0).clamp(0.0, 100.0);
            p.percent_done = p.percent_done.max(percent);
            p.bytes_done = status.bytes_done.unwrap_or(0);
            p.total_bytes = total;
            p.files_done = status.files_done.unwrap_or(0);
            p.seconds_remaining = status.seconds_remaining.unwrap_or(0);
            p.speed_bps = speed.unwrap_or(0);
            p.errors = errors;
        });
        if let Some(p) = &progress {
            Self::publish_job_view(job_view, p, elapsed_secs);
        }
    }

    fn report_error(&mut self, job_view: Option<&JobViewHandle>) {
        let now = self.deps.clock.now_utc();
        self.errors = self.errors.saturating_add(1);
        if !should_publish_error(self.errors, self.last_error_published_at, now) {
            return;
        }
        self.last_error_published_at = Some(now);
        let errors = self.errors;
        let progress = publish_run_progress(&self.shared, self.run.id(), self.conn.as_ref(), |p| {
            p.errors = errors;
        });
        if let Some(p) = &progress {
            Self::publish_job_view(job_view, p, self.last_elapsed_secs);
        }
    }

    fn execute(&mut self, job_view: Option<&JobViewHandle>) -> RestoreOutcome {
        let deps = self.deps.clone();
        let resolved = self.resolved.clone();
        let destination = self.setup.ctx.destination.clone();
        let runtime = deps.runtime(&resolved);
        let access = SnapshotListAccess::from_runtime(&runtime, &destination, &[]);
        let plan = match self.setup.from_preview.clone() {
            Some(facts) => {
                self.set_backup(facts.backup);
                facts.plan
            }
            None => match resolve_plan(
                &access,
                &self.setup.params.snapshot_id,
                &self.setup.params.selection,
                self.setup.target.kind(),
                Some(&self.cancel),
            ) {
                Ok(resolved) => {
                    self.set_backup(self.setup.ctx.backup_of(&resolved.snapshot));
                    resolved.plan
                }
                Err(err) => {
                    return RestoreOutcome::failed(err);
                }
            },
        };
        // The probe and the plan may have taken a while (the password store, restic reading
        // the snapshot): the folder is checked once more right before restic writes into it.
        if let Err(reason) = recheck_target(&mut self.setup) {
            return RestoreOutcome::failed(BackupRunError::InvalidTarget {
                path: self.setup.check.resolved.to_string_lossy().into_owned(),
                reason,
            });
        }
        if let Some(err) = refused_right_before_run(&plan, &self.setup) {
            return RestoreOutcome::failed(err);
        }
        // Cancelled while the target was checked: restic does not start at all.
        if self.cancel.is_cancelled() {
            return RestoreOutcome::failed(BackupRunError::Cancelled);
        }
        let target = self.setup.check.resolved.clone();
        let overwrite = self.setup.params.overwrite;
        let cancel = self.cancel.clone();
        let result = execute_restore(
            &access,
            &plan,
            &target,
            overwrite,
            Some(&cancel),
            &mut |ev| match ev {
                RestoreStreamEvent::Status(st) => self.report(st, job_view),
                RestoreStreamEvent::Error(_) => self.report_error(job_view),
            },
        );
        RestoreOutcome {
            plan: Some(plan),
            result,
        }
    }
}

fn restore_worker(mut worker: RestoreWorker) {
    let target_path = &worker.setup.check.resolved;
    let destination = JobDestination {
        label_name: tr(&Label::Folder.message()),
        display_path: shorten_home(&target_path.to_string_lossy()),
        dest_url: file_url(target_path),
    };
    let mut supervision = RunSupervision::start_with_destination(
        &worker.supervision,
        &i18n("Restoring from %1").subs(&[&worker.setup.ctx.destination.name]),
        &worker.cancel,
        Some(destination),
    );
    let old_kind = worker.setup.ctx.destination.kind.clone();
    let rem_probe = probe_removable_for_run(
        &worker.shared,
        &mut worker.setup.ctx.destination,
        worker.deps.clock.now_unix_secs(),
    );
    let new_kind = worker.setup.ctx.destination.kind.clone();
    worker
        .setup
        .ctx
        .replace_repository_path(&old_kind, &new_kind);
    let unreachable_err = if let Some(probe) = rem_probe {
        let (notices, unreachable_detail, notif_settings) = {
            let mut guard = worker.shared.lock_unpoisoned();
            let now = guard.clock.now_utc();
            let (notices, unreachable_detail) = apply_single_removable_probe(
                &mut guard,
                &worker.setup.ctx.destination.id,
                probe,
                now,
                false,
            );
            (
                notices,
                unreachable_detail,
                guard.config.notifications.clone(),
            )
        };
        dispatch_uuid_mismatch_notices(notices, notif_settings);
        unreachable_detail
    } else {
        None
    };
    let (dir_guard, outcome) = if let Some(detail) = unreachable_err {
        (
            None,
            RestoreOutcome::failed(BackupRunError::Destination(DestinationError::Unreachable(
                detail,
            ))),
        )
    } else {
        let dir_guard =
            crate::removable_drives::RemovableDirGuard::open(&worker.setup.ctx.destination);
        let outcome = worker.execute(supervision.job_view.as_ref());
        (Some(dir_guard), outcome)
    };
    supervision.stop_cancel_watcher();

    let secrets_owned = load_dest_secrets(
        &worker.setup.ctx.destination,
        worker.deps.secret_store.as_ref(),
    );
    let secrets = secret_strs(&secrets_owned);
    let mut run = worker.run.clone();
    record_and_finish_outcome(
        &mut run,
        &worker.setup,
        outcome,
        &secrets,
        &worker.shared,
        worker.deps.clock.as_ref(),
    );
    let detected_stale_locks = if run.status() == RunStatus::Error
        && !worker.cancel.is_cancelled()
        && !worker.setup.ctx.destination.read_only
        && (run.exit_code() == Some(11) || run.error_kind() == Some(ErrorKind::Locked))
    {
        let runtime = worker.deps.runtime(&worker.resolved);
        detect_stale_locks_after_host_key_check(&worker.setup.ctx.destination, &runtime, &[])
            .ok()
            .map(|lock_class| unlockable_stale_lock_count(&lock_class))
    } else {
        None
    };
    if let Some(jv) = supervision.job_view.take() {
        let code = u32::from(run.status() != RunStatus::Ok);
        let _ = jv.terminate(code, run.summary_message().unwrap_or_default());
    }
    if let Some(inh) = supervision.logind.as_mut() {
        inh.release();
    }
    drop(dir_guard);
    finalize(&worker, &run, &secrets, detected_stale_locks);
}

/// The restore stats of `setup` before restic reported anything.
fn base_stats(setup: &RestoreSetup) -> RestoreStats {
    RestoreStats {
        target_dir: setup.check.resolved.to_string_lossy().into_owned(),
        overwrite: setup.params.overwrite,
        selection_count: setup.params.selection.len() as u64,
        files_kept: setup.from_preview.as_ref().map_or(0, |f| f.files_kept),
        ..RestoreStats::default()
    }
}

/// Fills the result of `run` from the restic outcome and transitions it to its terminal state.
/// A restore that failed midway keeps its counts, its restic call and restic's output.
fn record_and_finish_outcome(
    run: &mut Run,
    setup: &RestoreSetup,
    outcome: RestoreOutcome,
    secrets: &[&str],
    shared: &Arc<Mutex<DaemonCore>>,
    clock: &dyn kestic_core::clock::Clock,
) {
    let mut stats = base_stats(setup);
    let mut exit_code = None;
    let (failure, restic_lines) = match outcome.result {
        Ok(RestoreRun {
            result,
            execution,
            failure,
        }) => {
            stats.files_new = result.files_new;
            stats.files_overwritten = result.files_overwritten;
            stats.bytes_restored = result.bytes_restored;
            exit_code = Some(execution.exit_code);
            let log_lines = execution.timed_log_lines();
            run.set_commands(vec![execution.command_record]);
            let Some(err) = failure else {
                let log_path = write_log(shared, run.id(), &log_lines, secrets);
                run.set_log_path(log_path);
                let _ = run.set_restore_stats(stats);
                if result.nothing_matched {
                    run.set_summary_message(Some(tr(&nothing_restored_message())));
                    let _ = run.finish_warning(clock, exit_code, None);
                } else {
                    let files = result.files_new + result.files_overwritten;
                    run.set_summary_message(Some(i18np(
                        "Restored %1 file",
                        "Restored %1 files",
                        files,
                        &[],
                    )));
                    let _ = run.finish_ok(clock, exit_code);
                }
                return;
            };
            (err, log_lines)
        }
        Err(err) => (err, Vec::new()),
    };
    let had_plan = outcome.plan.is_some();
    let interruption = shared.lock_unpoisoned().run_interruption(run.id());
    match failure {
        // Stopped because the system goes to sleep or the daemon ends: interrupted, not
        // cancelled by the user.
        // Sleep turns only the cancel into it; the stop also a restic it no longer starts.
        _ if interruption == Some(Interruption::Stop)
            || (interruption.is_some() && matches!(failure, BackupRunError::Cancelled)) =>
        {
            run.set_summary_message(interruption.map(Interruption::summary));
            if had_plan {
                let _ = run.set_restore_stats(stats);
            }
            let _ =
                run.finish_interrupted(clock, exit_code, interruption.map(Interruption::reason));
        }
        BackupRunError::Cancelled => {
            run.set_summary_message(Some(tr(&ErrorKind::Cancelled.message(None, false))));
            if had_plan {
                let _ = run.set_restore_stats(stats);
            }
            let _ = run.finish_cancelled(clock, exit_code);
        }
        err => {
            let text = match &err {
                BackupRunError::PathNotInSnapshot(_) => {
                    tr(&backup_run_error_kind(&err).message(None, false))
                }
                // The target check right before the run says why, in the daemon's language.
                BackupRunError::InvalidTarget { reason, .. } => reason.clone(),
                other => localized_backup_run_error(other),
            };
            // The stats keep the error code for the run detail, also of a restore that never
            // reached restic.
            let err_kind = Some(backup_run_error_kind(&err));
            stats.error_kind = err_kind;
            let _ = run.set_restore_stats(stats);
            run.set_summary_message(Some(redact_secrets(&text, secrets)));
            let now = shared.lock_unpoisoned().clock.now_utc();
            let mut lines = vec![kestic_error_line(
                now,
                &redact_secrets(&err.to_string(), secrets),
            )];
            lines.extend(restic_lines);
            if let BackupRunError::Destination(
                kestic_core::destination::DestinationError::CommandFailed {
                    exit_code: code, ..
                },
            ) = err
            {
                exit_code = Some(code);
            }
            let log_path = write_log(shared, run.id(), &lines, secrets);
            run.set_log_path(log_path);
            let _ = run.finish_error(clock, exit_code, err_kind);
        }
    }
}

/// Writes the log of restore `run_id` with `secrets` redacted; its path, when it was written.
fn write_log(
    shared: &Arc<Mutex<DaemonCore>>,
    run_id: &RunId,
    lines: &[String],
    secrets: &[&str],
) -> Option<PathBuf> {
    shared
        .lock_unpoisoned()
        .history
        .write_redacted_log(run_id, lines, secrets)
        .ok()
}

fn finalize(
    worker: &RestoreWorker,
    run: &Run,
    secrets: &[&str],
    detected_stale_locks: Option<usize>,
) {
    let run_id: RunId = run.id().clone();
    let (state_dto, window_active) = {
        let mut guard = worker.shared.lock_unpoisoned();
        guard.claims.active_runs.remove(&run_id);
        remove_created_if_empty(&worker.setup);
        guard.release_restore(&run_id);
        if run.status() != RunStatus::Ok {
            guard
                .ephemeral
                .pending_removable_safe_notice
                .remove(&worker.setup.ctx.destination.id);
        }
        if let Some(stale_count) = detected_stale_locks {
            guard
                .caches
                .dest_stale_locks
                .insert(worker.setup.ctx.destination.id.clone(), stale_count);
        }
        if let Err(err) = guard.upsert_run_cached(run, secrets) {
            eprintln!("kestic-daemon: failed to record finished restore {run_id}: {err}");
        }
        (guard.push_tray_state(), guard.window_active)
    };
    if let Some(conn) = &worker.conn {
        emit_run_updated(conn, run);
        emit_status_changed(conn, &state_dto);
    }
    if !window_active {
        notify_restore_finished(&worker.setup.ctx.destination.name, run);
    }
    maybe_emit_removable_safe_notice(&worker.shared, &worker.setup.ctx.destination.id);
    trigger_pending_removable_reprobe(&worker.shared, &worker.setup.ctx.destination.id);
}

#[cfg(test)]
impl DaemonCore {
    /// Seeds a pending restore for `dest` so unit tests can verify `KeyFlowMark::drop` runs
    /// both pending restores and queued backup draining.
    pub(in crate::service) fn push_test_pending_restore(
        &mut self,
        dest: kestic_core::model::Destination,
        target_dir: &std::path::Path,
    ) {
        use kestic_core::schedule::scheduler::TimezoneSpec;
        use kestic_i18n::codes::RestoreOverwrite;

        let target_str = target_dir.to_string_lossy().into_owned();
        let ctx = RestoreContext::from_config(&self.config, dest.clone(), TimezoneSpec::System);
        let target = RestoreTarget::NewFolder { dir: target_str };
        let check = check_target(&target, ctx.repositories());
        let params = RestoreParams {
            snapshot_id: kestic_core::model::SnapshotId::parse(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            )
            .expect("snapshot id"),
            selection: Vec::new(),
            target: Some(target.clone()),
            overwrite: RestoreOverwrite::Always,
        };
        let run = Run::new_restore(self.clock.as_ref(), dest.id, None).expect("restore run");
        self.ephemeral.pending_restores.push(PendingRestore {
            run,
            setup: RestoreSetup {
                ctx,
                params,
                target,
                check,
                from_preview: None,
                created: Vec::new(),
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-M6-25-2: a restore that ends with an error sends the event that stays on screen; any
    /// other end sends the one that expires.
    #[test]
    fn ac_m6_25_2_failed_restore_notifies_with_the_persistent_event() {
        assert_eq!(
            restore_finished_event(RunStatus::Error),
            KesticEvent::RestoreFailed
        );
        assert_eq!(
            restore_finished_event(RunStatus::Ok),
            KesticEvent::RestoreFinished
        );
        assert_eq!(
            restore_finished_event(RunStatus::Warning),
            KesticEvent::RestoreFinished
        );
    }
}
