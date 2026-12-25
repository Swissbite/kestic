// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Metadata snapshots: which destination holds the current document of which backup, when the
//! scheduler writes a missing one, and the run that writes it.
//!
//! A metadata run waits for every other run on its destination to end, but a backup may start
//! beside it: both only take restic's shared lock. Its own `forget` needs the exclusive lock, so
//! it runs only while nothing else uses the destination and is skipped otherwise; a metadata run
//! with only that `forget` catches up once the destination is free (after a restart of the
//! daemon, the next write's `forget` does).
//!
//! After a backup run ended well, the daemon checks that the destination still holds the
//! metadata snapshots of that backup. The check holds the destination like a metadata run, so
//! maintenance and key flows wait for it; while something else uses the destination, the
//! scheduler runs it later.

use super::backup::runner::{failed_run_exit_code, load_dest_secrets, secret_strs};
use super::destination::availability::{
    apply_single_removable_probe, dispatch_uuid_mismatch_notices, drain_queued_backups_async,
    maybe_emit_removable_safe_notice, probe_removable_for_run,
};
use super::error::{KesticServiceErr, backup_run_error_kind, localized_backup_run_error};
use super::restore::runner::start_pending_restores;
use super::state::summary::NewActiveRun;
use super::state::{DaemonCore, Interruption, ResticDeps, probe_for_run};
use crate::dbus_api::DestinationAvailabilityDto;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use kestic_core::backup::{
    BackupRunError, SnapshotListAccess, list_meta_snapshots_after_host_key_check,
    list_meta_snapshots_for_backup,
};
use kestic_core::destination::DestinationError;
use kestic_core::meta_snapshot::{
    MetaWriteAccess, MetaWriteRun, execute_meta_forget, execute_meta_write, try_meta_fingerprint,
};
use kestic_core::model::{Backup, BackupId, Destination, DestinationId, Run, RunStatus};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticFailureKind, ResticRuntime, redact_secrets};
use kestic_core::run::history::{MetaStateRow, PauseState, RunHistory};
use kestic_core::run::log::kestic_error_line;
use kestic_core::schedule::scheduler::is_pause_active;
use kestic_core::sync::LockUnpoisoned;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread;
use time::OffsetDateTime;

/// What the daemon knows about the metadata snapshots on the destinations.
pub(super) struct MetaTracker {
    enabled: bool,
    /// The fingerprint of the document each destination holds, per backup.
    written: HashMap<(BackupId, DestinationId), String>,
    /// Backups whose last metadata run failed; they wait for the next contact with the
    /// destination.
    retry_gates: HashMap<BackupId, RetryGate>,
    /// Written documents whose `forget` was skipped.
    forget_due: HashSet<(BackupId, DestinationId)>,
    /// Backups whose check of the listing after a backup run waits for the destination.
    recheck_due: HashSet<(BackupId, DestinationId)>,
}

/// A failed metadata run of one document.
struct RetryGate {
    destination: DestinationId,
    fingerprint: String,
    /// The destination was unreachable: a reachable availability check opens the gate.
    unreachable: bool,
}

impl MetaTracker {
    /// The recorded documents from the history; `enabled` off writes none and reports none as
    /// pending.
    pub(super) fn load(enabled: bool, history: &RunHistory) -> Self {
        let written = match history.meta_states() {
            Ok(rows) => rows
                .into_iter()
                .map(|row| ((row.backup_id, row.destination_id), row.written_sha256))
                .collect(),
            Err(err) => {
                eprintln!("kestic-daemon: failed to read the metadata snapshot state: {err}");
                HashMap::new()
            }
        };
        Self {
            enabled,
            written,
            retry_gates: HashMap::new(),
            forget_due: HashSet::new(),
            recheck_due: HashSet::new(),
        }
    }

    /// A backup on `dest` ended well: failed metadata runs of that destination may retry.
    fn contact(&mut self, dest: &DestinationId) {
        self.retry_gates.retain(|_, gate| &gate.destination != dest);
    }

    /// Forgets everything about the removed backup `id`.
    pub(super) fn remove_backup(&mut self, id: &BackupId) {
        self.written.retain(|(backup, _), _| backup != id);
        self.retry_gates.remove(id);
        self.forget_due.retain(|(backup, _)| backup != id);
        self.recheck_due.retain(|(backup, _)| backup != id);
    }

    /// Forgets metadata state associated with `dest_id`.
    pub(super) fn remove_destination(&mut self, dest_id: &DestinationId) {
        self.written.retain(|(_, dest), _| dest != dest_id);
        self.retry_gates
            .retain(|_, gate| &gate.destination != dest_id);
        self.forget_due.retain(|(_, dest)| dest != dest_id);
        self.recheck_due.retain(|(_, dest)| dest != dest_id);
    }
}

/// What a metadata worker does for one backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetaWork {
    /// Writes the current document (and runs its `forget` when it may).
    Write,
    /// Checks that the destination still holds a metadata snapshot of the backup.
    Recheck,
    /// Runs the `forget` a write skipped.
    Forget,
}

/// Metadata work the scheduler chose; it runs on a worker thread.
pub(super) struct MetaDispatch {
    backup_id: BackupId,
    destination_id: DestinationId,
    work: MetaWork,
}

impl DaemonCore {
    /// Whether the destination of `backup` lacks its current metadata snapshot.
    pub(super) fn meta_pending(&self, backup: &Backup) -> bool {
        if !self.meta.enabled {
            return false;
        }
        let Some(dest) = self.config.destination(&backup.destination_id) else {
            return false;
        };
        if dest.read_only {
            return false;
        }
        let Ok(fingerprint) = fingerprint_of(backup, dest) else {
            return false;
        };
        self.meta
            .written
            .get(&(backup.id.clone(), dest.id.clone()))
            .is_none_or(|written| *written != fingerprint)
    }

    /// Whether a metadata run runs on `dest_id`; maintenance, unlock and key flows wait for it.
    pub(super) fn has_active_meta(&self, dest_id: &DestinationId) -> bool {
        self.claims.has_active_meta(dest_id)
    }

    /// Refuses to take `dest` while a metadata run runs on it.
    pub(super) fn refuse_while_meta(&self, dest: &Destination) -> Result<(), KesticServiceErr> {
        self.claims.refuse_while_meta(dest)
    }

    /// Whether anything but a restore uses or claims `dest_id`: a metadata run does not start.
    fn meta_destination_busy(&self, dest_id: &DestinationId) -> bool {
        self.claims.meta_destination_busy(dest_id)
    }

    /// Lets the metadata run `run_id` take the exclusive lock for its `forget` when it is alone
    /// on `dest_id`.
    fn claim_meta_forget(
        &mut self,
        run_id: &kestic_core::model::RunId,
        dest_id: &DestinationId,
    ) -> bool {
        let stopping = self.stopping();
        self.claims.claim_meta_forget(run_id, dest_id, stopping)
    }

    /// Whether a failed metadata run of `backup` still waits for contact with its destination.
    fn meta_retry_blocked(&self, backup: &Backup, fingerprint: &str) -> bool {
        let Some(gate) = self.meta.retry_gates.get(&backup.id) else {
            return false;
        };
        if gate.destination != backup.destination_id || gate.fingerprint != fingerprint {
            return false;
        }
        !(gate.unreachable
            && self
                .probes
                .dest_availability
                .get(&backup.destination_id)
                .is_some_and(|a| a.reachable))
    }

    /// Whether `dest_id` has pending metadata work (`Write`, `Recheck`, or `Forget`) ready to run.
    pub(in crate::service) fn has_pending_meta_for_destination(
        &self,
        dest_id: &DestinationId,
        global_pause: Option<&PauseState>,
        now: OffsetDateTime,
    ) -> bool {
        self.meta.enabled
            && !self.scheduled_probe_blocked(now)
            && self.config.backups.iter().any(|b| {
                &b.destination_id == dest_id && self.meta_work(b, global_pause, now).is_some()
            })
    }

    /// The metadata work for `backup` that may start now, if any. Pause, other runs on the
    /// destination and a destination last seen unreachable hold every kind back; one not checked
    /// yet is tried, and the work itself finds out whether it answers. A pending document comes
    /// first, unless a failed earlier attempt waits for contact; a skipped `forget` also waits
    /// for restores to end, since it takes the exclusive lock.
    fn meta_work(
        &self,
        backup: &Backup,
        global_pause: Option<&PauseState>,
        now: OffsetDateTime,
    ) -> Option<MetaWork> {
        let dest = self.config.destination(&backup.destination_id)?;
        if dest.read_only {
            return None;
        }
        if is_pause_active(global_pause, now)
            || is_pause_active(self.backup_runtime_state(&backup.id).pause.as_ref(), now)
            || self.meta_destination_busy(&dest.id)
            || self
                .probes
                .dest_availability
                .get(&dest.id)
                .is_some_and(|a| !a.reachable)
        {
            return None;
        }
        let key = (backup.id.clone(), dest.id.clone());
        let Ok(fingerprint) = fingerprint_of(backup, dest) else {
            return None;
        };
        let pending = self
            .meta
            .written
            .get(&key)
            .is_none_or(|written| *written != fingerprint);
        if pending {
            return (!self.meta_retry_blocked(backup, &fingerprint)).then_some(MetaWork::Write);
        }
        if self.meta.recheck_due.contains(&key) {
            return Some(MetaWork::Recheck);
        }
        let alone = !self.claims.has_active_mount(&dest.id)
            && !self
                .claims
                .active_runs
                .values()
                .any(|e| e.run.destination_id() == &dest.id);
        (self.meta.forget_due.contains(&key) && alone).then_some(MetaWork::Forget)
    }
}

/// Whether `err` says the destination did not answer, rather than that it refused the write.
fn is_unreachable(err: &BackupRunError) -> bool {
    match err {
        BackupRunError::Destination(
            DestinationError::Unreachable(_) | DestinationError::NotResponding(_),
        ) => true,
        BackupRunError::Destination(DestinationError::CommandFailed { kind, .. }) => matches!(
            kind,
            ResticFailureKind::DestinationUnreachable | ResticFailureKind::DnsResolutionFailed
        ),
        _ => false,
    }
}

fn fingerprint_of(backup: &Backup, dest: &Destination) -> Result<String, serde_json::Error> {
    try_meta_fingerprint(backup, dest.recovery_kit_key())
}

/// Chooses the metadata work to start in this scheduler tick: at most one per destination.
/// Run conditions and «manual only» do not hold them back; pause, a locked password store, an
/// unreachable destination and every other run on it do.
pub(super) fn plan_meta_writes(
    guard: &mut DaemonCore,
    global_pause: Option<&PauseState>,
    now: OffsetDateTime,
) -> Vec<MetaDispatch> {
    if !guard.meta.enabled
        || guard.stopping()
        || guard.sleep_in_progress
        || guard.scheduled_probe_blocked(now)
    {
        return Vec::new();
    }
    let mut chosen = Vec::new();
    for backup in &guard.config.backups {
        if guard
            .claims
            .meta_dispatching
            .contains(&backup.destination_id)
        {
            continue;
        }
        let Some(work) = guard.meta_work(backup, global_pause, now) else {
            continue;
        };
        guard
            .claims
            .meta_dispatching
            .insert(backup.destination_id.clone());
        chosen.push(MetaDispatch {
            backup_id: backup.id.clone(),
            destination_id: backup.destination_id.clone(),
            work,
        });
    }
    chosen
}

/// Starts each chosen metadata run on its own worker thread.
pub(super) fn dispatch_meta_writes(shared: &Arc<Mutex<DaemonCore>>, writes: Vec<MetaDispatch>) {
    for dispatch in writes {
        let shared = Arc::clone(shared);
        thread::spawn(move || run_meta_write(&shared, &dispatch));
    }
}

/// Guards a `claims.meta_dispatching` entry so it is always cleared on exit or panic and
/// publishes `StatusChanged` when released without handing off to an active run.
pub(super) struct MetaDispatchGuard {
    shared: Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
    armed: bool,
}

impl MetaDispatchGuard {
    fn acquire(
        guard: &mut DaemonCore,
        shared: &Arc<Mutex<DaemonCore>>,
        dest_id: DestinationId,
    ) -> Self {
        guard.claims.meta_dispatching.insert(dest_id.clone());
        Self {
            shared: Arc::clone(shared),
            dest_id,
            armed: true,
        }
    }

    fn from_existing(shared: &Arc<Mutex<DaemonCore>>, dest_id: DestinationId) -> Self {
        Self {
            shared: Arc::clone(shared),
            dest_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for MetaDispatchGuard {
    fn drop(&mut self) {
        if self.armed {
            let pub_state = {
                let mut guard = self.shared.lock_unpoisoned();
                guard.claims.meta_dispatching.remove(&self.dest_id);
                if guard.stopping() {
                    return;
                }
                guard.state_publication()
            };
            pub_state.publish();
            maybe_emit_removable_safe_notice(&self.shared, &self.dest_id);
            super::removable::trigger_pending_removable_reprobe(&self.shared, &self.dest_id);
        }
    }
}

/// A registered metadata run and what its worker needs.
struct MetaStart {
    work: MetaWork,
    run: Run,
    backup: Backup,
    dest: Destination,
    deps: ResticDeps,
    cancel: CancelHandle,
    conn_opt: Option<zbus::Connection>,
}

fn run_meta_write(shared: &Arc<Mutex<DaemonCore>>, dispatch: &MetaDispatch) {
    let mut dispatch_guard =
        MetaDispatchGuard::from_existing(shared, dispatch.destination_id.clone());
    // Held until the metadata run (or deferred recheck) has ended, so the app-managed restic is
    // not replaced between its restic processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let (provider, secret_store, search_path) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.config.restic_provider.clone(),
            Arc::clone(&guard.secret_store),
            guard.program_search_path(),
        )
    };
    let (probe, resolved) = probe_for_run(&provider, secret_store.as_ref(), search_path.as_deref());
    let Ok(resolved) = resolved else {
        shared.lock_unpoisoned().record_probe(probe);
        return;
    };
    run_lease.bind(&resolved.binary);
    let _run_lease = run_lease;
    if dispatch.work == MetaWork::Recheck {
        run_deferred_recheck(shared, dispatch, &resolved, dispatch_guard);
        return;
    }
    let Some(start) = register_meta_run(shared, dispatch, &mut dispatch_guard) else {
        return;
    };
    execute_meta_run(shared, start, &resolved);
}

/// Runs a check of the listing that waited for the destination, unless the situation changed.
fn run_deferred_recheck(
    shared: &Arc<Mutex<DaemonCore>>,
    dispatch: &MetaDispatch,
    resolved: &ResolvedRestic,
    mut dispatch_guard: MetaDispatchGuard,
) {
    let (dest, deps) = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .claims
            .meta_dispatching
            .remove(&dispatch.destination_id);
        let now = guard.clock.now_utc();
        let global_pause = guard.global_pause_cached();
        let valid = guard
            .config
            .backup(&dispatch.backup_id)
            .cloned()
            .filter(|backup| {
                backup.destination_id == dispatch.destination_id
                    && !guard.stopping()
                    && !guard.sleep_in_progress
                    && guard.meta_work(backup, global_pause.as_ref(), now)
                        == Some(MetaWork::Recheck)
            })
            .and_then(|backup| {
                guard
                    .config
                    .destination(&backup.destination_id)
                    .cloned()
                    .map(|dest| (backup, dest))
            });
        let Some((backup, dest)) = valid else {
            dispatch_guard.disarm();
            if guard.stopping() {
                return;
            }
            let pub_state = guard.state_publication();
            drop(guard);
            pub_state.publish();
            maybe_emit_removable_safe_notice(shared, &dispatch.destination_id);
            return;
        };
        guard.meta.recheck_due.remove(&(backup.id, dest.id.clone()));
        guard.claims.meta_dispatching.insert(dest.id.clone());
        (dest, guard.restic_deps())
    };
    let runtime = deps.runtime(resolved);
    recheck_listing(
        shared,
        &dispatch.backup_id,
        &dest,
        &runtime,
        dispatch_guard,
        true,
    );
}

/// Records the run and makes it active, unless the situation changed since the tick chose it.
fn register_meta_run(
    shared: &Arc<Mutex<DaemonCore>>,
    dispatch: &MetaDispatch,
    dispatch_guard: &mut MetaDispatchGuard,
) -> Option<MetaStart> {
    let result = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .claims
            .meta_dispatching
            .remove(&dispatch.destination_id);
        dispatch_guard.disarm();
        let start = register_meta_run_locked(&mut guard, dispatch);
        match start {
            Some(s) => Ok(s),
            None => {
                if guard.stopping() {
                    return None;
                }
                Err(guard.state_publication())
            }
        }
    };
    match result {
        Ok(start) => Some(start),
        Err(pub_state) => {
            pub_state.publish();
            maybe_emit_removable_safe_notice(shared, &dispatch.destination_id);
            None
        }
    }
}

fn register_meta_run_locked(guard: &mut DaemonCore, dispatch: &MetaDispatch) -> Option<MetaStart> {
    let now = guard.clock.now_utc();
    let backup = guard.config.backup(&dispatch.backup_id).cloned()?;
    let global_pause = guard.global_pause_cached();
    if backup.destination_id != dispatch.destination_id
        || guard.stopping()
        || guard.sleep_in_progress
        || guard.meta_work(&backup, global_pause.as_ref(), now) != Some(dispatch.work)
    {
        return None;
    }
    let dest = guard.config.destination(&backup.destination_id).cloned()?;
    let run = Run::new_meta(
        guard.clock.as_ref(),
        dest.id.clone(),
        Some(backup.id.clone()),
    )
    .ok()?;
    if let Err(err) = guard.upsert_run_cached(&run, &[]) {
        eprintln!(
            "kestic-daemon: failed to record metadata run {}: {err}",
            run.id()
        );
        return None;
    }
    let activated = guard.activate_run(
        NewActiveRun {
            run: &run,
            backup_id: None,
            display_name: &backup.name,
            dest_id: &dest.id,
        },
        None,
    );
    // A `forget` alone takes the exclusive lock from the start; `meta_work` chose it only while
    // no other run uses the destination.
    if dispatch.work == MetaWork::Forget
        && let Some(entry) = guard.claims.active_runs.get_mut(run.id())
    {
        entry.exclusive = true;
    }
    Some(MetaStart {
        work: dispatch.work,
        run,
        backup,
        dest,
        deps: guard.restic_deps(),
        cancel: activated.cancel,
        conn_opt: activated.conn_opt,
    })
}

fn execute_meta_run(shared: &Arc<Mutex<DaemonCore>>, start: MetaStart, resolved: &ResolvedRestic) {
    let MetaStart {
        work,
        mut run,
        backup,
        dest,
        deps,
        cancel,
        conn_opt,
    } = start;
    let runtime = deps.runtime(resolved);
    let secrets_owned = load_dest_secrets(&dest, deps.secret_store.as_ref());
    let secrets = secret_strs(&secrets_owned);
    let run_id = run.id().clone();
    let mut dest = dest;
    let (probe_unreachable, outcome, dir_guard) = if let Some(detail) =
        probe_and_apply_removable_for_meta(shared, &mut dest, deps.clock.now_unix_secs())
    {
        (
            true,
            MetaWriteRun {
                results: Vec::new(),
                written: None,
                forget_failed: false,
                forget_skipped: false,
                cancelled: false,
                error: Some(BackupRunError::Destination(DestinationError::Unreachable(
                    detail,
                ))),
            },
            None,
        )
    } else {
        let may_forget = || {
            shared
                .lock_unpoisoned()
                .claim_meta_forget(&run_id, &dest.id)
        };
        let access = MetaWriteAccess {
            runtime: &runtime,
            cancel: Some(&cancel),
            extra_env: &[],
            recovery_kit_key_id: dest.recovery_kit_key(),
            may_forget: &may_forget,
        };
        let dir_guard = crate::removable_drives::RemovableDirGuard::open(&dest);
        let outcome = match work {
            MetaWork::Forget => execute_meta_forget(&backup.id, &dest, &access),
            MetaWork::Write | MetaWork::Recheck => execute_meta_write(&backup, &dest, &access),
        };
        (false, outcome, Some(dir_guard))
    };
    let interruption = shared.lock_unpoisoned().run_interruption(&run_id);
    let status = meta_run_status(work, &outcome, interruption, cancel.is_cancelled());
    let mut logs = Vec::new();
    for res in &outcome.results {
        run.push_command(res.command_record.clone());
        logs.extend(res.timed_log_lines());
    }
    let exit_code = outcome.results.last().map(|res| res.exit_code);
    let mut error_kind = None;
    if let Some(err) = &outcome.error {
        let message = redact_secrets(&localized_backup_run_error(err), &secrets);
        logs.push(kestic_error_line(deps.clock.now_utc(), &message));
        run.set_summary_message(Some(message));
        if matches!(status, RunStatus::Error | RunStatus::Warning) {
            error_kind = Some(backup_run_error_kind(err));
        }
    }
    let interruption_reason =
        if let Some(reason) = interruption.filter(|_| status == RunStatus::Interrupted) {
            run.set_summary_message(Some(reason.summary()));
            Some(reason.reason())
        } else {
            None
        };
    let log_path = super::run::supervision::write_run_log_best_effort(
        shared, &run_id, &logs, &secrets, "metadata",
    );
    run.set_log_path(log_path);
    // A destination that did not answer leaves no restic exit code worth showing; an error found
    // before or between the restic calls is recorded like that of a backup run, so the run's
    // detail reads its cause.
    let exit_code = match &outcome.error {
        Some(err) if is_unreachable(err) => None,
        Some(err) if status == RunStatus::Error && matches!(exit_code, None | Some(0)) => {
            failed_run_exit_code(err)
        }
        _ => exit_code,
    };
    super::run::supervision::finish_run_with_status(
        &mut run,
        deps.clock.as_ref(),
        status,
        exit_code,
        error_kind,
        interruption_reason,
        "metadata",
    );
    drop(dir_guard);
    if work == MetaWork::Forget {
        finalize_meta_forget(shared, &run, &backup, &dest, &secrets);
    } else {
        finalize_meta_run(
            shared,
            &run,
            &backup,
            &dest,
            &outcome,
            &secrets,
            probe_unreachable,
        );
    }
    if let Some(conn) = &conn_opt {
        let state = shared.lock_unpoisoned().push_tray_state();
        emit_run_updated(conn, &run);
        emit_status_changed(conn, &state);
    }
    start_pending_restores(shared, &dest.id);
    drain_queued_backups_async(shared);
    if !probe_unreachable {
        maybe_emit_removable_safe_notice(shared, &dest.id);
    }
    super::removable::trigger_pending_removable_reprobe(shared, &dest.id);
}

/// Probes a removable destination before metadata I/O, applies the probe result without arming
/// `OnConnect` backups, dispatches any UUID-mismatch notice, and returns the unreachable detail
/// when the destination must not be touched.
fn probe_and_apply_removable_for_meta(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    now_unix: i64,
) -> Option<String> {
    let probe = probe_removable_for_run(shared, dest, now_unix)?;
    let (notices, unreachable, notif_settings) = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let (notices, unreachable) =
            apply_single_removable_probe(&mut guard, &dest.id, probe, now, false);
        (notices, unreachable, guard.config.notifications.clone())
    };
    dispatch_uuid_mismatch_notices(notices, notif_settings);
    unreachable
}

/// A written document counts even when the run was stopped during its `forget`; a `forget` alone
/// succeeds without writing one.
fn meta_run_status(
    work: MetaWork,
    outcome: &MetaWriteRun,
    interruption: Option<Interruption>,
    cancelled: bool,
) -> RunStatus {
    let done = match work {
        MetaWork::Forget => outcome.error.is_none() && !outcome.cancelled && !cancelled,
        MetaWork::Write | MetaWork::Recheck => outcome.written.is_some(),
    };
    if done {
        if outcome.forget_failed {
            RunStatus::Warning
        } else {
            RunStatus::Ok
        }
    } else if interruption.is_some() {
        RunStatus::Interrupted
    } else if cancelled || outcome.cancelled {
        RunStatus::Cancelled
    } else {
        RunStatus::Error
    }
}

/// Records the written document, or the failure the next attempt waits on.
fn finalize_meta_run(
    shared: &Arc<Mutex<DaemonCore>>,
    run: &Run,
    backup: &Backup,
    dest: &Destination,
    outcome: &MetaWriteRun,
    secrets: &[&str],
    probe_unreachable: bool,
) {
    let mut guard = shared.lock_unpoisoned();
    guard.claims.active_runs.remove(run.id());
    let fingerprint = match fingerprint_of(backup, dest) {
        Ok(fp) => Some(fp),
        Err(err) => {
            eprintln!(
                "kestic-daemon: failed to compute metadata fingerprint for {}: {err}",
                backup.id
            );
            None
        }
    };
    // A backup or destination removed or moved elsewhere meanwhile keeps nothing of this run.
    let still_configured = guard
        .config
        .backup(&backup.id)
        .is_some_and(|b| b.destination_id == dest.id)
        && guard
            .config
            .destination(&dest.id)
            .is_some_and(|d| d.kind == dest.kind);
    if outcome.written.is_some()
        && still_configured
        && let Some(fingerprint) = fingerprint
    {
        let row = MetaStateRow {
            backup_id: backup.id.clone(),
            destination_id: dest.id.clone(),
            written_sha256: fingerprint,
            written_at: run.finished_at().unwrap_or_else(|| run.started_at()),
        };
        // The snapshot is in the repository either way; without the database row it is
        // written again only after a restart, not on every tick.
        if let Err(err) = guard.history.set_meta_state(&row) {
            eprintln!(
                "kestic-daemon: failed to record the metadata snapshot of {}: {err}",
                backup.id
            );
        }
        guard.meta.retry_gates.remove(&backup.id);
        let key = (row.backup_id, row.destination_id);
        guard.meta.recheck_due.remove(&key);
        if outcome.forget_skipped {
            guard.meta.forget_due.insert(key.clone());
        } else {
            guard.meta.forget_due.remove(&key);
        }
        guard.meta.written.insert(key, row.written_sha256);
    } else if outcome.written.is_none()
        && still_configured
        && matches!(run.status(), RunStatus::Error | RunStatus::Cancelled)
        && let Some(fingerprint) = fingerprint
    {
        let unreachable = outcome.error.as_ref().is_some_and(is_unreachable);
        if unreachable && !probe_unreachable && !guard.probes.dest_uuid_mismatch.contains(&dest.id)
        {
            let checked_at_unix = run
                .finished_at()
                .unwrap_or_else(|| run.started_at())
                .unix_timestamp();
            guard.probes.record_dest_availability(
                dest.id.clone(),
                DestinationAvailabilityDto {
                    destination_id: dest.id.as_str().to_string(),
                    reachable: false,
                    detail: run.summary_message().map(str::to_owned),
                    checked_at_unix,
                },
            );
        }
        guard.meta.retry_gates.insert(
            backup.id.clone(),
            RetryGate {
                destination: dest.id.clone(),
                fingerprint,
                unreachable,
            },
        );
    }
    if run.status() != RunStatus::Ok {
        guard
            .ephemeral
            .pending_removable_safe_notice
            .remove(&dest.id);
    }
    if let Err(err) = guard.upsert_run_cached(run, secrets) {
        eprintln!(
            "kestic-daemon: failed to record metadata run {} in history: {err}",
            run.id()
        );
    }
}

/// Records a run of a skipped `forget`. Whatever its result, the next write's own `forget`
/// takes over, so a failing one is not repeated on every tick.
fn finalize_meta_forget(
    shared: &Arc<Mutex<DaemonCore>>,
    run: &Run,
    backup: &Backup,
    dest: &Destination,
    secrets: &[&str],
) {
    let mut guard = shared.lock_unpoisoned();
    guard.claims.active_runs.remove(run.id());
    guard
        .meta
        .forget_due
        .remove(&(backup.id.clone(), dest.id.clone()));
    if run.status() != RunStatus::Ok {
        guard
            .ephemeral
            .pending_removable_safe_notice
            .remove(&dest.id);
    }
    if let Err(err) = guard.upsert_run_cached(run, secrets) {
        eprintln!(
            "kestic-daemon: failed to record metadata run {} in history: {err}",
            run.id()
        );
    }
}

/// Atomically claims `meta_dispatching` for the post-backup metadata recheck while the daemon
/// lock is still held during run finalization, so `DestinationSummaryDto.busy` never drops to
/// `false` before the recheck begins and the recheck reads the current destination config.
pub(super) fn claim_post_backup_recheck(
    guard: &mut DaemonCore,
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &BackupId,
    dest_id: &DestinationId,
) -> Option<(Destination, MetaDispatchGuard)> {
    guard.meta.contact(dest_id);
    let key = (backup_id.clone(), dest_id.clone());
    if !guard.meta.enabled || guard.stopping() || !guard.meta.written.contains_key(&key) {
        return None;
    }
    let dest = guard
        .config
        .backup(backup_id)
        .filter(|b| &b.destination_id == dest_id)
        .and_then(|_| guard.config.destination(dest_id))
        .cloned()?;
    if guard.meta_destination_busy(dest_id) {
        guard.meta.recheck_due.insert(key);
        return None;
    }
    guard.meta.recheck_due.remove(&key);
    let dispatch_guard = MetaDispatchGuard::acquire(guard, shared, dest_id.clone());
    Some((dest, dispatch_guard))
}

/// Runs the post-backup metadata listing recheck claimed by [`claim_post_backup_recheck`].
pub(super) fn run_post_backup_recheck(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &BackupId,
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    dispatch_guard: MetaDispatchGuard,
) {
    recheck_listing(shared, backup_id, dest, runtime, dispatch_guard, false);
}

/// Lists the metadata snapshots of `backup_id` on `dest` while holding the destination in
/// `meta_dispatching`, then releases it and publishes updated state. When none is left, the
/// recorded document is forgotten, so it is written again.
fn recheck_listing(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &BackupId,
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    dispatch_guard: MetaDispatchGuard,
    verify_host_key: bool,
) {
    let mut resolved_dest = dest.clone();
    let probe_unreachable = probe_and_apply_removable_for_meta(
        shared,
        &mut resolved_dest,
        runtime.clock.now_unix_secs(),
    )
    .is_some();
    execute_recheck_listing(
        shared,
        backup_id,
        &resolved_dest,
        runtime,
        dispatch_guard,
        verify_host_key,
        probe_unreachable,
    );
}

fn execute_recheck_listing(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &BackupId,
    resolved_dest: &Destination,
    runtime: &ResticRuntime<'_>,
    mut dispatch_guard: MetaDispatchGuard,
    verify_host_key: bool,
    probe_unreachable: bool,
) {
    if probe_unreachable {
        let pub_state = {
            let mut guard = shared.lock_unpoisoned();
            guard.claims.meta_dispatching.remove(&resolved_dest.id);
            dispatch_guard.disarm();
            guard
                .meta
                .recheck_due
                .insert((backup_id.clone(), resolved_dest.id.clone()));
            if guard.stopping() {
                return;
            }
            guard.state_publication()
        };
        pub_state.publish();
        return;
    }
    let dir_guard = crate::removable_drives::RemovableDirGuard::open(resolved_dest);
    let access = SnapshotListAccess::from_runtime(runtime, resolved_dest, &[]);
    let listing = if verify_host_key {
        list_meta_snapshots_for_backup(backup_id, &access)
    } else {
        list_meta_snapshots_after_host_key_check(backup_id, &access)
    };
    drop(dir_guard);
    let pub_state = {
        let mut guard = shared.lock_unpoisoned();
        guard.claims.meta_dispatching.remove(&resolved_dest.id);
        dispatch_guard.disarm();
        if guard.stopping() {
            return;
        }
        if listing.is_ok_and(|snapshots| snapshots.is_empty()) {
            match guard
                .history
                .delete_meta_state(backup_id, &resolved_dest.id)
            {
                Ok(()) => {
                    guard
                        .meta
                        .written
                        .remove(&(backup_id.clone(), resolved_dest.id.clone()));
                }
                Err(err) => eprintln!(
                    "kestic-daemon: failed to reset the metadata snapshot state of {backup_id}: {err}"
                ),
            }
        }
        guard.state_publication()
    };
    pub_state.publish();
    maybe_emit_removable_safe_notice(shared, &resolved_dest.id);
    super::removable::trigger_pending_removable_reprobe(shared, &resolved_dest.id);
}

/// Records that `dest` holds the current document of `backup`, written at `at` by a run that
/// is not a metadata run (taking a backup over writes its first document).
pub(super) fn record_written(
    guard: &mut DaemonCore,
    backup: &Backup,
    dest: &Destination,
    at: OffsetDateTime,
) {
    let written_sha256 = match fingerprint_of(backup, dest) {
        Ok(fp) => fp,
        Err(err) => {
            eprintln!(
                "kestic-daemon: failed to compute metadata fingerprint for {}: {err}",
                backup.id
            );
            return;
        }
    };
    let row = MetaStateRow {
        backup_id: backup.id.clone(),
        destination_id: dest.id.clone(),
        written_sha256,
        written_at: at,
    };
    if let Err(err) = guard.history.set_meta_state(&row) {
        eprintln!(
            "kestic-daemon: failed to record the metadata snapshot of {}: {err}",
            backup.id
        );
    }
    guard
        .meta
        .written
        .insert((row.backup_id, row.destination_id), row.written_sha256);
}

/// Marks the metadata snapshots of every backup on `dest_id` as due: the repository may now be
/// opened with another daily key, which the documents name.
pub(super) fn reset_destination(shared: &Arc<Mutex<DaemonCore>>, dest_id: &DestinationId) {
    let mut guard = shared.lock_unpoisoned();
    if let Err(err) = guard.history.delete_meta_states_of_destination(dest_id) {
        eprintln!("kestic-daemon: failed to reset the metadata snapshot state of {dest_id}: {err}");
    }
    guard.meta.remove_destination(dest_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::state::DaemonRunConfig;
    use kestic_core::model::DestinationKind;
    use std::sync::atomic::Ordering;

    /// AC-M1-12-3: when `shutdown_flag` is set, `MetaDispatchGuard::drop` clears
    /// `meta_dispatching` and exits without calling `state_publication()`.
    #[test]
    fn ac_m1_12_3_meta_dispatch_guard_clears_claim_and_bails_when_stopping() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            ..Default::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("daemon core");
        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: dir.path().join("repo"),
            },
        )
        .expect("dest");
        core.config.destinations.push(dest.clone());
        let shared = Arc::new(Mutex::new(core));
        let dispatch_guard = {
            let mut guard = shared.lock_unpoisoned();
            let dg = MetaDispatchGuard::acquire(&mut guard, &shared, dest.id.clone());
            guard.shutdown_flag.store(true, Ordering::SeqCst);
            dg
        };
        drop(dispatch_guard);
        assert!(
            !shared
                .lock_unpoisoned()
                .claims
                .meta_dispatching
                .contains(&dest.id),
            "meta_dispatching must still be cleared on drop while stopping"
        );
    }

    /// AC-M9-706-3: `execute_recheck_listing` and `probe_and_apply_removable_for_meta` abort before
    /// invoking `restic` on a UUID-mismatched removable drive, record `dest_uuid_mismatch`,
    /// preserve `availability.detail`, re-queue `recheck_due`, and clear `meta_dispatching`.
    #[test]
    fn ac_m9_706_3_recheck_listing_aborts_on_uuid_mismatch_without_restic() {
        use crate::removable_drives::probe_local_destination;
        use kestic_core::clock::SystemClock;
        use kestic_core::model::{Backup, Source};
        use kestic_core::mount::MountInspector;
        use kestic_core::secrets::{InMemorySecretStore, SecretStore};
        use std::path::Path;

        struct MismatchMountInspector {
            mount_point: String,
        }

        impl MountInspector for MismatchMountInspector {
            fn read_mountinfo(&self) -> std::io::Result<String> {
                Ok(format!(
                    "100 1 8:17 / {} rw,relatime shared:1 - ext4 /dev/sdb1 rw\n",
                    self.mount_point
                ))
            }

            fn fs_uuid_for_device(
                &self,
                _mount_source: &str,
                _major_minor: &str,
            ) -> Option<(String, Option<String>)> {
                Some((
                    "uuid-foreign-recheck".to_string(),
                    Some("Decoy".to_string()),
                ))
            }
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let mount_dir = dir.path().join("media/Drive");
        let repo_dir = mount_dir.join("repo");
        let src_dir = dir.path().join("src");
        let marker = dir.path().join("restic-ran");
        let fake_restic = dir.path().join("fake-restic");
        std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");
        std::fs::write(
            &fake_restic,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .expect("write fake restic");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&fake_restic).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&fake_restic, perms).expect("chmod");
        }

        let cfg = DaemonRunConfig {
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            ..Default::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("daemon core");
        let inspector = MismatchMountInspector {
            mount_point: mount_dir.to_string_lossy().into_owned(),
        };
        let mut dest =
            Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("dest");
        dest.is_removable = true;
        dest.fs_uuid = Some("uuid-expected-recheck".to_string());
        dest.mount_relative_path = Some(std::path::PathBuf::from("repo"));
        let backup = Backup::new("Photos", Source::folder(src_dir), dest.id.clone()).expect("bk");
        core.config.destinations.push(dest.clone());
        core.config.backups.push(backup.clone());
        let shared = Arc::new(Mutex::new(core));
        let dispatch_guard = {
            let mut guard = shared.lock_unpoisoned();
            MetaDispatchGuard::acquire(&mut guard, &shared, dest.id.clone())
        };
        let probe = probe_local_destination(&dest, None, &inspector, 1_700_000_000);
        let unreachable = {
            let mut guard = shared.lock_unpoisoned();
            let now = guard.clock.now_utc();
            let (_notices, unreachable) =
                apply_single_removable_probe(&mut guard, &dest.id, probe, now, false);
            unreachable.is_some()
        };
        assert!(unreachable, "mismatch probe must report unreachable");

        let resolved =
            kestic_core::provider::resolved_from_report(&fake_restic.to_string_lossy(), "0.20.0")
                .expect("resolved");
        let clock = SystemClock;
        let secrets = InMemorySecretStore::default();
        let runtime = ResticRuntime {
            resolved: &resolved,
            kestic_binary: Path::new("/bin/false"),
            secret_store: &secrets as &dyn SecretStore,
            clock: &clock,
            ssh_config: None,
            cache_dir: None,
            runtime_dir: None,
        };
        execute_recheck_listing(
            &shared,
            &backup.id,
            &dest,
            &runtime,
            dispatch_guard,
            false,
            unreachable,
        );

        assert!(!marker.exists(), "restic must not run on UUID mismatch");
        let guard = shared.lock_unpoisoned();
        assert!(!guard.claims.meta_dispatching.contains(&dest.id));
        assert!(guard.probes.dest_uuid_mismatch.contains(&dest.id));
        assert!(
            guard
                .meta
                .recheck_due
                .contains(&(backup.id, dest.id.clone())),
            "unreachable recheck must remain queued in recheck_due"
        );
        let avail = guard
            .probes
            .dest_availability
            .get(&dest.id)
            .expect("availability recorded");
        assert!(!avail.reachable);
        assert!(avail.detail.is_some());
    }
}
