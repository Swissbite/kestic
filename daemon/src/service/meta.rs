// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Metadata snapshots: which destination holds the current document of which backup, when the
//! scheduler writes a missing one, and the run that writes it.
//!
//! A metadata run waits for every other run on its destination to end, but a backup may start
//! beside it: both only take restic's shared lock. Its own `forget` needs the exclusive lock, so
//! it runs only while nothing else uses the destination and is skipped otherwise; the next
//! metadata run catches up.

use super::backup::runner::{failed_run_exit_code, load_dest_secrets, secret_strs};
use super::destination::availability::drain_queued_backups_async;
use super::error::{KesticServiceErr, localized_backup_run_error};
use super::restore::runner::start_pending_restores;
use super::state::summary::NewActiveRun;
use super::state::{DaemonCore, Interruption, ResticDeps, probe_for_run};
use crate::dbus_api::DestinationAvailabilityDto;
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use kestic_core::backup::{BackupRunError, SnapshotListAccess, list_meta_snapshots_for_backup};
use kestic_core::destination::DestinationError;
use kestic_core::meta_snapshot::{
    MetaWriteAccess, MetaWriteRun, execute_meta_write, meta_fingerprint,
};
use kestic_core::model::{Backup, BackupId, Destination, DestinationId, Run, RunKind, RunStatus};
use kestic_core::provider::ResolvedRestic;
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
    /// Destinations whose metadata run is being started on a worker thread.
    dispatching: HashSet<DestinationId>,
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
            dispatching: HashSet::new(),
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
    }
}

/// A metadata run the scheduler chose; it starts on a worker thread.
pub(super) struct MetaDispatch {
    backup_id: BackupId,
    destination_id: DestinationId,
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
        self.meta
            .written
            .get(&(backup.id.clone(), dest.id.clone()))
            .is_none_or(|written| *written != fingerprint_of(backup, dest))
    }

    /// Whether a metadata run runs on `dest_id`; maintenance, unlock and key flows wait for it.
    pub(super) fn has_active_meta(&self, dest_id: &DestinationId) -> bool {
        self.meta.dispatching.contains(dest_id)
            || self
                .active_runs
                .values()
                .any(|e| &e.run.destination_id == dest_id && e.is_meta())
    }

    /// Refuses to take `dest` while a metadata run runs on it.
    pub(super) fn refuse_while_meta(&self, dest: &Destination) -> Result<(), KesticServiceErr> {
        if self.has_active_meta(&dest.id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "the metadata snapshot of destination '{}' is being written",
                dest.name
            )));
        }
        Ok(())
    }

    /// Whether anything but a restore uses or claims `dest_id`: a metadata run does not start.
    fn meta_destination_busy(&self, dest_id: &DestinationId) -> bool {
        self.claiming_destinations.contains(dest_id)
            || self.scheduled_dispatch.contains_key(dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.meta.dispatching.contains(dest_id)
            || self
                .active_runs
                .values()
                .any(|e| &e.run.destination_id == dest_id && !e.is_restore())
    }

    /// Lets the metadata run `run_id` take the exclusive lock for its `forget` when it is alone
    /// on `dest_id`.
    fn claim_meta_forget(
        &mut self,
        run_id: &kestic_core::model::RunId,
        dest_id: &DestinationId,
    ) -> bool {
        let others = self
            .active_runs
            .iter()
            .any(|(id, e)| id != run_id && &e.run.destination_id == dest_id);
        if others
            || self.claiming_destinations.contains(dest_id)
            || self.scheduled_dispatch.contains_key(dest_id)
            || self.key_flow_destinations.contains(dest_id)
            || self.stopping()
        {
            return false;
        }
        match self.active_runs.get_mut(run_id) {
            Some(entry) => {
                entry.exclusive = true;
                true
            }
            None => false,
        }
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
                .dest_availability
                .get(&backup.destination_id)
                .is_some_and(|a| a.reachable))
    }

    /// Whether a metadata run of `backup` may start now (pause, other runs, a failed earlier
    /// attempt). A destination last seen unreachable waits for the next successful contact; one
    /// not checked yet is tried, and the run itself finds out whether it answers.
    fn meta_may_start(
        &self,
        backup: &Backup,
        global_pause: Option<&PauseState>,
        now: OffsetDateTime,
    ) -> bool {
        let Some(dest) = self.config.destination(&backup.destination_id) else {
            return false;
        };
        if is_pause_active(global_pause, now)
            || is_pause_active(self.backup_runtime_state(&backup.id).pause.as_ref(), now)
            || self.meta_destination_busy(&dest.id)
            || self
                .dest_availability
                .get(&dest.id)
                .is_some_and(|a| !a.reachable)
        {
            return false;
        }
        let fingerprint = fingerprint_of(backup, dest);
        let pending = self
            .meta
            .written
            .get(&(backup.id.clone(), dest.id.clone()))
            .is_none_or(|written| *written != fingerprint);
        pending && !self.meta_retry_blocked(backup, &fingerprint)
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

fn fingerprint_of(backup: &Backup, dest: &Destination) -> String {
    meta_fingerprint(backup, dest.recovery_kit_key_id.as_deref())
}

/// Chooses the metadata runs to start in this scheduler tick: at most one per destination.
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
        if guard.meta.dispatching.contains(&backup.destination_id)
            || !guard.meta_may_start(backup, global_pause, now)
        {
            continue;
        }
        guard.meta.dispatching.insert(backup.destination_id.clone());
        chosen.push(MetaDispatch {
            backup_id: backup.id.clone(),
            destination_id: backup.destination_id.clone(),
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

/// A registered metadata run and what its worker needs.
struct MetaStart {
    run: Run,
    backup: Backup,
    dest: Destination,
    deps: ResticDeps,
    cancel: CancelHandle,
    conn_opt: Option<zbus::Connection>,
}

fn run_meta_write(shared: &Arc<Mutex<DaemonCore>>, dispatch: &MetaDispatch) {
    let (provider, secret_store) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.config.restic_provider.clone(),
            Arc::clone(&guard.secret_store),
        )
    };
    let (probe, resolved) = probe_for_run(&provider, secret_store.as_ref());
    let resolved = match resolved {
        Ok(resolved) => resolved,
        Err(_) => {
            let mut guard = shared.lock_unpoisoned();
            guard.record_probe(probe);
            guard.meta.dispatching.remove(&dispatch.destination_id);
            return;
        }
    };
    let Some(start) = register_meta_run(shared, dispatch) else {
        return;
    };
    execute_meta_run(shared, start, &resolved);
}

/// Records the run and makes it active, unless the situation changed since the tick chose it.
fn register_meta_run(
    shared: &Arc<Mutex<DaemonCore>>,
    dispatch: &MetaDispatch,
) -> Option<MetaStart> {
    let mut guard = shared.lock_unpoisoned();
    guard.meta.dispatching.remove(&dispatch.destination_id);
    let now = guard.clock.now_utc();
    let backup = guard.config.backup(&dispatch.backup_id).cloned()?;
    let global_pause = guard.global_pause_cached();
    if backup.destination_id != dispatch.destination_id
        || guard.stopping()
        || guard.sleep_in_progress
        || !guard.meta_may_start(&backup, global_pause.as_ref(), now)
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
            run.id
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
    Some(MetaStart {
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
    let run_id = run.id.clone();
    let may_forget = || {
        shared
            .lock_unpoisoned()
            .claim_meta_forget(&run_id, &dest.id)
    };
    let outcome = execute_meta_write(
        &backup,
        &dest,
        &MetaWriteAccess {
            runtime: &runtime,
            cancel: Some(&cancel),
            extra_env: &[],
            recovery_kit_key_id: dest.recovery_kit_key_id.as_deref(),
            may_forget: &may_forget,
        },
    );
    let interruption = shared.lock_unpoisoned().run_interruption(&run_id);
    let status = meta_run_status(&outcome, interruption, cancel.is_cancelled());
    let mut logs = Vec::new();
    for res in &outcome.results {
        run.commands.push(res.command_record.clone());
        logs.extend(res.timed_log_lines());
    }
    let exit_code = outcome.results.last().map(|res| res.exit_code);
    if let Some(err) = &outcome.error {
        let message = redact_secrets(&localized_backup_run_error(err), &secrets);
        logs.push(kestic_error_line(deps.clock.now_utc(), &message));
        run.summary_message = Some(message);
    }
    if let Some(reason) = interruption.filter(|_| status == RunStatus::Interrupted) {
        run.summary_message = Some(reason.summary());
    }
    run.log_path = {
        let guard = shared.lock_unpoisoned();
        match guard.history.write_redacted_log(&run_id, &logs, &secrets) {
            Ok(path) => Some(path),
            Err(err) => {
                eprintln!("kestic-daemon: failed to write metadata run log {run_id}: {err}");
                None
            }
        }
    };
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
    run.finish(deps.clock.as_ref(), status, exit_code);
    finalize_meta_run(shared, &run, &backup, &dest, &outcome, &secrets);
    if let Some(conn) = &conn_opt {
        let state = shared.lock_unpoisoned().push_tray_state();
        emit_run_updated(conn, &run);
        emit_status_changed(conn, &state);
    }
    start_pending_restores(shared, &dest.id);
    drain_queued_backups_async(shared);
}

/// A written document counts even when the run was stopped during its `forget`.
fn meta_run_status(
    outcome: &MetaWriteRun,
    interruption: Option<Interruption>,
    cancelled: bool,
) -> RunStatus {
    if outcome.written.is_some() {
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
) {
    let mut guard = shared.lock_unpoisoned();
    guard.active_runs.remove(&run.id);
    let fingerprint = fingerprint_of(backup, dest);
    // A backup removed or moved to another destination meanwhile keeps nothing of this run.
    let still_configured = guard
        .config
        .backup(&backup.id)
        .is_some_and(|b| b.destination_id == dest.id);
    if outcome.written.is_some() && still_configured {
        let row = MetaStateRow {
            backup_id: backup.id.clone(),
            destination_id: dest.id.clone(),
            written_sha256: fingerprint,
            written_at: run.finished_at.unwrap_or(run.started_at),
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
        guard
            .meta
            .written
            .insert((row.backup_id, row.destination_id), row.written_sha256);
    } else if outcome.written.is_none()
        && still_configured
        && matches!(run.status, RunStatus::Error | RunStatus::Cancelled)
    {
        let unreachable = outcome.error.as_ref().is_some_and(is_unreachable);
        if unreachable {
            let checked_at_unix = run.finished_at.unwrap_or(run.started_at).unix_timestamp();
            guard.dest_availability.insert(
                dest.id.clone(),
                DestinationAvailabilityDto {
                    destination_id: dest.id.as_str().to_string(),
                    reachable: false,
                    detail: run.summary_message.clone(),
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
    if let Err(err) = guard.upsert_run_cached(run, secrets) {
        eprintln!(
            "kestic-daemon: failed to record metadata run {} in history: {err}",
            run.id
        );
    }
}

/// After a backup run on `dest` that ended well: failed metadata runs there may retry, and a
/// recorded document that is no longer on the destination (removed outside Kestic) is written
/// again.
pub(super) fn recheck_after_backup(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &BackupId,
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
) {
    let recorded = {
        let mut guard = shared.lock_unpoisoned();
        guard.meta.contact(&dest.id);
        guard.meta.enabled
            && guard
                .meta
                .written
                .contains_key(&(backup_id.clone(), dest.id.clone()))
    };
    if !recorded {
        return;
    }
    let listing = list_meta_snapshots_for_backup(
        backup_id,
        &SnapshotListAccess {
            destination: dest,
            resolved: runtime.resolved,
            kestic_binary: runtime.kestic_binary,
            secret_store: runtime.secret_store,
            clock: runtime.clock,
            extra_env: &[],
            runtime_dir: runtime.runtime_dir,
            ssh_config: runtime.ssh_config,
        },
    );
    if !listing.is_ok_and(|snapshots| snapshots.is_empty()) {
        return;
    }
    let mut guard = shared.lock_unpoisoned();
    match guard.history.delete_meta_state(backup_id, &dest.id) {
        Ok(()) => {
            guard
                .meta
                .written
                .remove(&(backup_id.clone(), dest.id.clone()));
        }
        Err(err) => eprintln!(
            "kestic-daemon: failed to reset the metadata snapshot state of {backup_id}: {err}"
        ),
    }
}

/// Marks the metadata snapshots of every backup on `dest_id` as due: the repository may now be
/// opened with another daily key, which the documents name.
pub(super) fn reset_destination(shared: &Arc<Mutex<DaemonCore>>, dest_id: &DestinationId) {
    let mut guard = shared.lock_unpoisoned();
    if let Err(err) = guard.history.delete_meta_states_of_destination(dest_id) {
        eprintln!("kestic-daemon: failed to reset the metadata snapshot state of {dest_id}: {err}");
    }
    guard.meta.written.retain(|(_, dest), _| dest != dest_id);
}

/// Whether `kind` is a metadata run.
pub(super) fn is_meta_kind(kind: &RunKind) -> bool {
    matches!(kind, RunKind::Meta { .. })
}
