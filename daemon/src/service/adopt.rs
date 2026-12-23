// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Taking backups of another computer over from a destination: the list of adoptable backups,
//! and the metadata run that takes the chosen ones over. The run holds the destination
//! exclusively, since `restic tag` takes restic's exclusive lock.

use super::backup::runner::{failed_run_exit_code, load_dest_secrets, secret_strs};
use super::destination::availability::{
    DestinationClaimGuard, drain_queued_backups_async, unlockable_stale_lock_count,
};
use super::error::{
    KesticServiceErr, backup_run_error_kind, localized_backup_run_error, map_provider_err,
};
use super::meta::record_written;
use super::removable::{
    maybe_emit_removable_safe_notice, probe_and_apply_removable_if_tracked,
    trigger_pending_removable_reprobe,
};
use super::restore::runner::start_pending_restores;
use super::state::summary::NewActiveRun;
use super::state::{DaemonCore, ResticDeps, probe_before_run};
use crate::dbus_api::{
    AdoptableBackupDto, AdoptableBackupsDto, RepositoryHostDto, RepositorySummaryDto,
};
use crate::dbus_server::{emit_run_updated, emit_status_changed};
use crate::removable_drives::RemovableDirGuard;
use kestic_core::adopt::{
    AdoptAccess, AdoptRun, AdoptableBackup, execute_adoption, find_known_backup_id,
    list_adoptable_backups, list_repository_snapshots, mapped_source, summarize_repository,
};
use kestic_core::backup::{BackupRunError, is_forget_lock_failure};
use kestic_core::destination::DestinationError;
use kestic_core::maintenance::{current_local_hostname, detect_stale_locks};
use kestic_core::meta_snapshot::MetaWriteAccess;
use kestic_core::model::{Backup, BackupId, Destination, DestinationId, Run, RunStatus};
use kestic_core::mount::current_home_dir;
use kestic_core::provider::{ResolvedRestic, resolve_and_check_in};
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::{CancelHandle, ResticRuntime, redact_secrets};
use kestic_core::run::log::kestic_error_line;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::thread;
use zbus::Connection;

use super::state::Interruption;

/// The backups of `destination_id` this computer may take over.
pub(crate) fn list_adoptable_backups_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<AdoptableBackupsDto, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let (mut dest, configured, deps) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        (dest, guard.config.backups.clone(), guard.restic_deps())
    };
    let mut dto = AdoptableBackupsDto {
        destination_id: dest.id.as_str().to_string(),
        error_kind: None,
        error_detail: None,
        backups: Vec::new(),
    };
    let _dir_guard =
        match probe_and_apply_removable_if_tracked(shared, &mut dest, deps.clock.now_unix_secs()) {
            Ok(g) => g,
            Err(KesticServiceErr::DestinationUnreachable(detail)) => {
                dto.error_kind = Some(ErrorKind::DestinationUnreachable);
                dto.error_detail = Some(detail);
                return Ok(dto);
            }
            Err(err) => return Err(err),
        };
    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let secrets_owned = load_dest_secrets(&dest, deps.secret_store.as_ref());
    let secrets = secret_strs(&secrets_owned);
    match list_adoptable_backups(&dest, &deps.runtime(&resolved), &configured) {
        Ok(entries) => {
            let home = current_home_dir();
            dto.backups = entries
                .iter()
                .map(|entry| adoptable_dto(entry, home.as_deref(), &secrets))
                .collect();
        }
        Err(err) => {
            dto.error_kind = Some(backup_run_error_kind(&err));
            dto.error_detail = Some(redact_secrets(&err.to_string(), &secrets));
        }
    }
    Ok(dto)
}

/// What the repository of `destination_id` holds; a listing failure is reported in the result.
pub(crate) fn repository_summary_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<RepositorySummaryDto, KesticServiceErr> {
    let mut run_lease = ResticBinaryGate::global().read();
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let (mut dest, repository_id, deps) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        let repository_id = guard
            .history
            .repository_id(&d_id)
            .ok()
            .flatten()
            .map(|id| id.as_str().to_string());
        (dest, repository_id, guard.restic_deps())
    };
    let mut dto = RepositorySummaryDto {
        destination_id: dest.id.as_str().to_string(),
        error_kind: None,
        error_detail: None,
        repository_id,
        snapshot_count: 0,
        hosts: Vec::new(),
        untagged_count: 0,
    };
    let _dir_guard =
        match probe_and_apply_removable_if_tracked(shared, &mut dest, deps.clock.now_unix_secs()) {
            Ok(g) => g,
            Err(KesticServiceErr::DestinationUnreachable(detail)) => {
                dto.error_kind = Some(ErrorKind::DestinationUnreachable);
                dto.error_detail = Some(detail);
                return Ok(dto);
            }
            Err(err) => return Err(err),
        };
    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    match list_repository_snapshots(&dest, &deps.runtime(&resolved)) {
        Ok(snapshots) => {
            let summary = summarize_repository(&snapshots);
            let this = current_local_hostname();
            dto.snapshot_count = summary.snapshot_count;
            dto.untagged_count = summary.untagged_count;
            dto.hosts = summary
                .hosts
                .into_iter()
                .map(|h| RepositoryHostDto {
                    this_computer: !h.hostname.is_empty() && h.hostname == this,
                    hostname: h.hostname,
                    backup_count: h.backup_count,
                })
                .collect();
        }
        Err(err) => {
            let secrets_owned = load_dest_secrets(&dest, deps.secret_store.as_ref());
            dto.error_kind = Some(backup_run_error_kind(&err));
            dto.error_detail = Some(redact_secrets(
                &err.to_string(),
                &secret_strs(&secrets_owned),
            ));
        }
    }
    Ok(dto)
}

/// The DTO of `entry`; restic output in the reason of an unreadable document is redacted, and
/// the reason goes to the daemon's log (the journal), where the GUI does not show it.
fn adoptable_dto(
    entry: &AdoptableBackup,
    home: Option<&std::path::Path>,
    secrets: &[&str],
) -> AdoptableBackupDto {
    let candidate = &entry.candidate;
    let document = entry.document.as_ref().ok();
    let unreadable = entry
        .document
        .as_ref()
        .err()
        .map(|reason| redact_secrets(reason, secrets));
    if let Some(reason) = &unreadable {
        eprintln!(
            "kestic-daemon: the description of backup {} cannot be read: {reason}",
            candidate.id.as_str()
        );
    }
    let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
    AdoptableBackupDto {
        backup_id: candidate.id.as_str().to_string(),
        name: document.map(|d| d.name.clone()),
        source: document.map(|d| path(&d.source.path)),
        mapped_source: document
            .map(|d| path(&mapped_source(d, candidate.latest_username.as_deref(), home).path)),
        snapshot_count: candidate.snapshot_count as u64,
        latest_time: candidate.latest_time.clone(),
        latest_hostname: candidate.latest_hostname.clone(),
        unreadable,
    }
}

/// The IDs of `backup_ids_json`: a JSON array of distinct backup IDs, at least one.
fn requested_ids(backup_ids_json: &str) -> Result<Vec<BackupId>, KesticServiceErr> {
    let invalid = |reason: String| KesticServiceErr::InvalidInput(reason);
    let raw: Vec<String> = serde_json::from_str(backup_ids_json)
        .map_err(|e| invalid(format!("invalid backup ID list: {e}")))?;
    if raw.is_empty() {
        return Err(invalid("no backup to take over".to_string()));
    }
    let mut seen = BTreeSet::new();
    raw.iter()
        .map(|id| {
            let id = BackupId::parse(id).map_err(|e| invalid(e.to_string()))?;
            if !seen.insert(id.clone()) {
                return Err(invalid(format!("backup {id} is named twice")));
            }
            Ok(id)
        })
        .collect()
}

/// Refuses IDs that are configured here or that a backup here was taken over from.
fn refuse_known(guard: &DaemonCore, ids: &[BackupId]) -> Result<(), KesticServiceErr> {
    if let Some(id) = find_known_backup_id(&guard.config.backups, ids) {
        return Err(KesticServiceErr::InvalidInput(format!(
            "backup {id} is already on this computer"
        )));
    }
    Ok(())
}

struct AdoptStart {
    dest: Destination,
    deps: ResticDeps,
    claim: DestinationClaimGuard,
}

fn claim_for_adoption(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    ids: &[BackupId],
) -> Result<AdoptStart, KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    let dest = guard
        .config
        .destination(d_id)
        .cloned()
        .ok_or_else(|| KesticServiceErr::NotFound(d_id.as_str().to_string()))?;
    if dest.read_only {
        return Err(KesticServiceErr::ReadOnlyDestination(
            dest.id.as_str().to_string(),
        ));
    }
    refuse_known(&guard, ids)?;
    guard.refuse_while_restoring(d_id)?;
    guard.claims.refuse_while_mounted(d_id)?;
    guard.refuse_while_key_flow(d_id)?;
    guard.refuse_while_meta(&dest)?;
    let claim = guard.claim_exclusive_destination(shared, &dest, false)?;
    Ok(AdoptStart {
        dest,
        deps: guard.restic_deps(),
        claim,
    })
}

/// Starts the run that takes the backups `backup_ids_json` (a JSON array of IDs) over from
/// `destination_id`; returns its run ID.
pub(crate) fn adopt_backups_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
    backup_ids_json: &str,
) -> Result<String, KesticServiceErr> {
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let ids = requested_ids(backup_ids_json)?;
    // Held until the run has ended, so the app-managed restic is not replaced between its
    // restic processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let mut start = claim_for_adoption(shared, &d_id, &ids)?;
    let (probe, resolved) = match probe_before_run(
        shared,
        &start.deps.provider,
        start.deps.secret_store.as_ref(),
        &d_id,
        &mut start.claim,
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
        &mut start.dest,
        start.deps.clock.now_unix_secs(),
    ) {
        Ok(g) => g,
        Err(err) => {
            {
                let mut guard = shared.lock_unpoisoned();
                guard.release_claim(&d_id, &mut start.claim);
                guard.push_state();
            }
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            maybe_emit_removable_safe_notice(shared, &d_id);
            return Err(err);
        }
    };

    let launch_res = {
        let mut guard = shared.lock_unpoisoned();
        guard.record_probe(probe);
        match Run::new_meta(guard.clock.as_ref(), d_id.clone(), None) {
            Err(e) => {
                guard.release_claim(&d_id, &mut start.claim);
                guard.push_state();
                Err(KesticServiceErr::Internal(e.to_string()))
            }
            Ok(run) => match guard.upsert_run_cached(&run, &[]) {
                Err(e) => {
                    guard.release_claim(&d_id, &mut start.claim);
                    guard.push_state();
                    Err(KesticServiceErr::Internal(e.to_string()))
                }
                Ok(()) => {
                    let activated = guard.activate_run(
                        NewActiveRun {
                            run: &run,
                            backup_id: None,
                            display_name: &start.dest.name,
                            dest_id: &d_id,
                        },
                        Some(&mut start.claim),
                    );
                    // `restic tag` takes the exclusive lock: nothing else starts on the destination.
                    if let Some(entry) = guard.claims.active_runs.get_mut(run.id()) {
                        entry.exclusive = true;
                    }
                    Ok((run, activated))
                }
            },
        }
    };
    let (run, activated) = match launch_res {
        Ok(ok) => ok,
        Err(err) => {
            drop(dir_guard);
            start_pending_restores(shared, &d_id);
            drain_queued_backups_async(shared);
            maybe_emit_removable_safe_notice(shared, &d_id);
            return Err(err);
        }
    };
    let run_id = run.id().as_str().to_string();
    let worker = AdoptWorker {
        shared: Arc::clone(shared),
        run,
        dest: start.dest,
        deps: start.deps,
        resolved,
        ids,
        cancel: activated.cancel,
        conn_opt: activated.conn_opt,
        dir_guard: Some(dir_guard),
    };
    thread::spawn(move || {
        let _run_lease = run_lease;
        worker.run();
    });
    Ok(run_id)
}

struct AdoptWorker {
    shared: Arc<Mutex<DaemonCore>>,
    run: Run,
    dest: Destination,
    deps: ResticDeps,
    resolved: ResolvedRestic,
    ids: Vec<BackupId>,
    cancel: CancelHandle,
    conn_opt: Option<Connection>,
    dir_guard: Option<RemovableDirGuard>,
}

impl AdoptWorker {
    fn run(mut self) {
        let shared = Arc::clone(&self.shared);
        let runtime = self.deps.runtime(&self.resolved);
        let secrets_owned = load_dest_secrets(&self.dest, self.deps.secret_store.as_ref());
        let secrets = secret_strs(&secrets_owned);
        let configured = shared.lock_unpoisoned().config.backups.clone();
        let home = current_home_dir();
        // The run holds the destination exclusively, so the document's own `forget` may run.
        let may_forget = || true;
        let dest = self.dest.clone();
        let mut on_adopted = |backup: &Backup| save_adopted(&shared, backup, &dest);
        let mut access = AdoptAccess {
            meta: MetaWriteAccess {
                runtime: &runtime,
                cancel: Some(&self.cancel),
                extra_env: &[],
                recovery_kit_key_id: self.dest.recovery_kit_key(),
                may_forget: &may_forget,
            },
            configured: &configured,
            home: home.as_deref(),
            on_adopted: &mut on_adopted,
        };
        let outcome = execute_adoption(&self.ids, &self.dest, &mut access);
        self.dir_guard = None;
        let interruption = shared.lock_unpoisoned().run_interruption(self.run.id());
        let status = adopt_run_status(
            &outcome,
            self.ids.len(),
            interruption,
            self.cancel.is_cancelled(),
        );
        let interrupted_or_cancelled = interruption.is_some() || self.cancel.is_cancelled();
        let detected_stale_locks = detect_adopt_stale_locks(
            &self.dest,
            &runtime,
            &outcome,
            status,
            interrupted_or_cancelled,
        );
        self.record(&outcome, status, interruption, &secrets);
        self.finish(detected_stale_locks, &secrets);
    }

    /// Records the restic calls, the log and the outcome on the run.
    fn record(
        &mut self,
        outcome: &AdoptRun,
        status: RunStatus,
        interruption: Option<Interruption>,
        secrets: &[&str],
    ) {
        let mut logs = Vec::new();
        for res in &outcome.results {
            self.run.push_command(res.command_record.clone());
            logs.extend(res.timed_log_lines());
        }
        let mut exit_code = outcome.results.last().map(|res| res.exit_code);
        let mut error_kind = None;
        if let Some(err) = &outcome.error {
            let message = redact_secrets(&localized_backup_run_error(err), secrets);
            logs.push(kestic_error_line(self.deps.clock.now_utc(), &message));
            self.run.set_summary_message(Some(message));
            if status == RunStatus::Error {
                error_kind = Some(backup_run_error_kind(err));
            }
            if matches!(exit_code, None | Some(0)) {
                exit_code = failed_run_exit_code(err);
            }
        }
        let interruption_reason =
            if let Some(reason) = interruption.filter(|_| status == RunStatus::Interrupted) {
                self.run.set_summary_message(Some(reason.summary()));
                Some(reason.reason())
            } else {
                None
            };
        let run_id = self.run.id().clone();
        let log_path = super::run::supervision::write_run_log_best_effort(
            &self.shared,
            &run_id,
            &logs,
            secrets,
            "adoption",
        );
        self.run.set_log_path(log_path);
        let final_exit = if status == RunStatus::Ok {
            Some(0)
        } else {
            exit_code
        };
        super::run::supervision::finish_run_with_status(
            &mut self.run,
            self.deps.clock.as_ref(),
            status,
            final_exit,
            error_kind,
            interruption_reason,
            "adoption",
        );
    }

    fn finish(self, detected_stale_locks: Option<usize>, secrets: &[&str]) {
        {
            let mut guard = self.shared.lock_unpoisoned();
            guard.claims.active_runs.remove(self.run.id());
            if let Some(stale_count) = detected_stale_locks {
                guard
                    .caches
                    .dest_stale_locks
                    .insert(self.dest.id.clone(), stale_count);
            }
            if self.run.status() != RunStatus::Ok {
                guard
                    .ephemeral
                    .pending_removable_safe_notice
                    .remove(&self.dest.id);
            }
            if let Err(err) = guard.upsert_run_cached(&self.run, secrets) {
                eprintln!(
                    "kestic-daemon: failed to record adoption run {} in history: {err}",
                    self.run.id()
                );
            }
        }
        if let Some(conn) = &self.conn_opt {
            let state = self.shared.lock_unpoisoned().push_tray_state();
            emit_run_updated(conn, &self.run);
            emit_status_changed(conn, &state);
        }
        start_pending_restores(&self.shared, &self.dest.id);
        drain_queued_backups_async(&self.shared);
        maybe_emit_removable_safe_notice(&self.shared, &self.dest.id);
        trigger_pending_removable_reprobe(&self.shared, &self.dest.id);
    }
}

/// Saves a backup whose snapshots now carry its ID; its metadata snapshot is already written.
fn save_adopted(
    shared: &Arc<Mutex<DaemonCore>>,
    backup: &Backup,
    dest: &Destination,
) -> Result<(), String> {
    let mut guard = shared.lock_unpoisoned();
    // The snapshots carry this ID: saving it under another one would orphan them.
    if guard.config.backup(&backup.id).is_some() {
        return Err(format!("backup ID {} is taken meanwhile", backup.id));
    }
    guard
        .insert_backup(backup.clone())
        .map_err(|e| e.to_string())?;
    let now = guard.clock.now_utc();
    record_written(&mut guard, backup, dest, now);
    Ok(())
}

/// Ok when every requested backup was taken over; otherwise why the run stopped.
fn adopt_run_status(
    outcome: &AdoptRun,
    requested: usize,
    interruption: Option<Interruption>,
    cancelled: bool,
) -> RunStatus {
    if outcome.error.is_none() && !outcome.cancelled && outcome.adopted.len() == requested {
        RunStatus::Ok
    } else if interruption.is_some() {
        RunStatus::Interrupted
    } else if cancelled || outcome.cancelled {
        RunStatus::Cancelled
    } else {
        RunStatus::Error
    }
}

fn is_adopt_lock_failure(err: &BackupRunError) -> bool {
    matches!(
        err,
        BackupRunError::Destination(DestinationError::CommandFailed { exit_code: 11, .. })
    ) || backup_run_error_kind(err) == ErrorKind::Locked
}

/// Inspects the destination for unlockable local stale locks after an adoption lock failure, or
/// clears the stale-lock count to `0` after a clean adoption success. Skips spawning restic when
/// the run was cancelled or interrupted (e.g. daemon shutdown).
fn detect_adopt_stale_locks(
    dest: &Destination,
    runtime: &ResticRuntime<'_>,
    outcome: &AdoptRun,
    status: RunStatus,
    interrupted_or_cancelled: bool,
) -> Option<usize> {
    let lock_failed = outcome.error.as_ref().is_some_and(is_adopt_lock_failure)
        || outcome.results.iter().any(is_forget_lock_failure);
    if status == RunStatus::Ok && !lock_failed {
        return Some(0);
    }
    if !interrupted_or_cancelled
        && matches!(status, RunStatus::Ok | RunStatus::Error)
        && lock_failed
    {
        return detect_stale_locks(dest, runtime, &[])
            .ok()
            .map(|cls| unlockable_stale_lock_count(&cls));
    }
    None
}
