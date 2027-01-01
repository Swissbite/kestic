// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! State DTO, backup/destination summary, overall status, and tray state builders for `DaemonCore`.

use super::{DaemonCore, Interruption, SimulatedOverallStatus};
use crate::dbus_api::{
    ActiveRunProgressDto, BackupAvailabilityDto, BackupSummaryDto, BlockingStateDto,
    DaemonStateDto, DestinationSummaryDto, OverallStatusDto, OverallStatusKind, ResticStatusDto,
    blocking_message,
};
use crate::dbus_server::{emit_run_updated, emit_status_changed, emit_status_changed_async};
use crate::i18n::{DaemonTimeFormat, i18n, tr};
use crate::service::destination::availability::DestinationClaimGuard;
use crate::tray::{
    KesticTrayState, TrayBackupItem, TrayHandle, TrayMountItem, compute_tray_presentation,
};
use kestic_core::destination::repo_identity::RepositoryId;
use kestic_core::excludes::lint_exclude_rules;
use kestic_core::keys::recovery_kit::combined_kit_hint;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, NestedSourceConflict, Run, RunId, RunKind,
    RunStatus, find_nested_source_warnings,
};
use kestic_core::restic::{CancelHandle, Transport};
use kestic_core::revision::revision_of;
use kestic_core::run::errors::{
    self, extract_last_run_error_info, maintenance_run_blocks_schedule,
};
use kestic_core::run::history::{BackupRuntimeState, PauseState};
use kestic_core::schedule::scheduler::{
    BackupScheduleEvalInput, BackupScheduleEvaluation, DestinationMaintenanceEvalInput,
    DestinationMaintenanceNeed, evaluate_backup_schedule, evaluate_destination_maintenance,
    is_pause_active,
};
use kestic_core::status::{
    BackupPendingInput, BackupStatusSummary, PendingReasonsSummary, collect_overall_counts,
    maintenance_pending_code, resolve_backup_pending_summary, select_worst_overall_kind,
};
use kestic_core::time_text::next_backup_text;
use kestic_i18n::codes::{PendingReasonCode, RunKindCode, RunProgressPhase};
use kestic_i18n::messages::{
    maintenance_running_message, overall_headline, schedules_paused_message,
};
use std::collections::HashMap;
use std::sync::Arc;
use time::OffsetDateTime;
use zbus::Connection;

/// A run that has just been recorded and now takes over its destination.
#[derive(Clone, Copy)]
pub(in crate::service) struct NewActiveRun<'a> {
    pub(in crate::service) run: &'a Run,
    /// `None` for maintenance runs, which belong to a destination only.
    pub(in crate::service) backup_id: Option<&'a BackupId>,
    /// Name of the backup, or of the destination for a maintenance run.
    pub(in crate::service) display_name: &'a str,
    pub(in crate::service) dest_id: &'a DestinationId,
}

/// What the run's worker needs after [`DaemonCore::activate_run`].
pub(in crate::service) struct ActivatedRun {
    pub(in crate::service) cancel: CancelHandle,
    pub(in crate::service) conn_opt: Option<Connection>,
}

#[derive(Clone, Copy)]
struct TrayInput<'a> {
    backups: &'a [BackupSummaryDto],
    destinations: &'a [DestinationSummaryDto],
    secret_store_locked: bool,
    overall: &'a OverallStatusDto,
    blocking: Option<&'a BlockingStateDto>,
    restic_status: &'a ResticStatusDto,
    global_pause: Option<&'a PauseState>,
    paused_backup_window: Option<(OffsetDateTime, Option<OffsetDateTime>)>,
    now: OffsetDateTime,
}

#[derive(Clone, Copy)]
struct BackupPendingSummaryInput<'a> {
    backup: &'a Backup,
    rs: &'a BackupRuntimeState,
    eval: &'a BackupScheduleEvaluation,
    availability: &'a BackupAvailabilityDto,
    active_run: Option<&'a Run>,
    last_run: Option<&'a Run>,
    has_error: bool,
    dest_busy: bool,
}

/// The state snapshot taken under the daemon lock, published (tray and `StatusChanged`) after
/// the lock is released.
pub(crate) struct StatePublication {
    conn: Option<Connection>,
    state_dto: DaemonStateDto,
    tray: Option<Arc<TrayHandle>>,
    tray_state: KesticTrayState,
}

impl StatePublication {
    /// Pushes the snapshot to the tray and emits `StatusChanged`.
    pub(in crate::service) fn publish(self) {
        if let Some(tray) = self.tray {
            tray.set_full_state(self.tray_state);
        }
        if let Some(conn) = &self.conn {
            emit_status_changed(conn, &self.state_dto);
        }
    }

    #[cfg(test)]
    pub(crate) fn state_dto(&self) -> &DaemonStateDto {
        &self.state_dto
    }

    /// [`Self::publish`] for a D-Bus method: the method returns once `StatusChanged` is sent.
    pub(crate) async fn publish_async(self) {
        if let Some(tray) = self.tray {
            tray.set_full_state(self.tray_state);
        }
        if let Some(conn) = &self.conn {
            emit_status_changed_async(conn, &self.state_dto).await;
        }
    }
}

impl DaemonCore {
    /// The state snapshot to publish once the lock is released.
    pub(crate) fn state_publication(&self) -> StatePublication {
        let (state_dto, tray_state) = self.build_state_and_tray();
        StatePublication {
            conn: self.conn.clone(),
            state_dto,
            tray: self.tray.clone(),
            tray_state,
        }
    }

    /// Rebuilds the state snapshot, pushes it to the tray and returns it for the
    /// `StatusChanged` signal.
    pub(in crate::service) fn push_tray_state(&self) -> DaemonStateDto {
        let (state_dto, tray_state) = self.build_state_and_tray();
        if let Some(tray) = &self.tray {
            tray.set_full_state(tray_state);
        }
        state_dto
    }

    /// Rebuilds the state snapshot, pushes it to the tray and emits `StatusChanged`.
    pub(in crate::service) fn push_state(&self) {
        let state_dto = self.push_tray_state();
        if let Some(conn) = &self.conn {
            emit_status_changed(conn, &state_dto);
        }
    }

    /// Ends the claim on `dest_id` once the run took over (or gave up on) the destination.
    pub(in crate::service) fn release_claim(
        &mut self,
        dest_id: &DestinationId,
        claim_guard: &mut DestinationClaimGuard,
    ) {
        self.claims.claiming_destinations.remove(dest_id);
        self.claims.exclusive_claiming_destinations.remove(dest_id);
        claim_guard.disarm();
    }

    /// Registers `new` as an active run, ends the claim on its destination (restores claim
    /// none), updates the tray and announces the run with `RunUpdated` and `StatusChanged`.
    pub(in crate::service) fn activate_run(
        &mut self,
        new: NewActiveRun<'_>,
        claim_guard: Option<&mut DestinationClaimGuard>,
    ) -> ActivatedRun {
        let progress = ActiveRunProgressDto {
            run_id: new.run.id().as_str().to_string(),
            kind: run_kind_code(&new.run.kind()),
            backup_id: new.backup_id.map(|id| id.as_str().to_string()),
            backup_name: new.display_name.to_string(),
            // Maintenance has no percentage; its texts check `backup_id: None` first.
            phase: RunProgressPhase::Scanning,
            percent_done: 0.0,
            bytes_done: 0,
            total_bytes: 0,
            files_done: 0,
            speed_bps: 0,
            seconds_remaining: 0,
            errors: 0,
        };
        let cancel =
            self.claims
                .insert_active_run(new.run, new.backup_id, new.display_name, progress);
        if let Some(claim_guard) = claim_guard {
            self.release_claim(new.dest_id, claim_guard);
        }

        let conn_opt = self.conn.clone();
        let state_dto = self.push_tray_state();
        if let Some(conn) = &conn_opt {
            emit_run_updated(conn, new.run);
            emit_status_changed(conn, &state_dto);
        }
        ActivatedRun { cancel, conn_opt }
    }

    /// Why the daemon stopped the active run `run_id`, if it did (sleep or `SIGTERM`).
    /// A run that ends after `SIGTERM` counts as stopped by it, also one that started in the
    /// moment before the daemon marked the running ones.
    pub(in crate::service) fn run_interruption(&self, run_id: &RunId) -> Option<Interruption> {
        self.claims
            .active_runs
            .get(run_id)
            .and_then(|e| e.interruption)
            .or_else(|| self.signal_received().then_some(Interruption::Stop))
    }

    /// Computes full state snapshot (`DaemonStateDto`) and synchronized `KesticTrayState`.
    pub(crate) fn build_state_and_tray(&self) -> (DaemonStateDto, KesticTrayState) {
        let now = self.clock.now_utc();
        let (mut restic_status, secret_store_status, blocking) = self.probes.cached_probe.clone();
        restic_status.install_id = self.running_restic_install();
        let nested_map = find_nested_source_warnings(&self.config.backups);
        let global_pause_raw = self.global_pause_cached();
        let global_paused = is_pause_active(global_pause_raw.as_ref(), now);

        let mut backup_summaries = Vec::with_capacity(self.config.backups.len());
        let mut dest_password_rejected: HashMap<DestinationId, bool> = HashMap::new();
        let mut paused_backup_window: Option<(OffsetDateTime, Option<OffsetDateTime>)> = None;

        for backup in &self.config.backups {
            let summary = self.build_backup_summary(
                backup,
                &nested_map,
                global_pause_raw.as_ref(),
                now,
                &mut dest_password_rejected,
                &mut paused_backup_window,
            );
            backup_summaries.push(summary);
        }

        let dest_summaries: Vec<DestinationSummaryDto> = self
            .config
            .destinations
            .iter()
            .map(|dest| {
                self.build_destination_summary(
                    dest,
                    &dest_password_rejected,
                    global_pause_raw.as_ref(),
                    now,
                )
            })
            .collect();

        let global_pause_active = if global_paused {
            global_pause_raw.as_ref()
        } else {
            None
        };
        let overall = self.compute_overall_status(
            &backup_summaries,
            &dest_summaries,
            blocking.as_ref(),
            global_pause_active,
            paused_backup_window,
            now,
        );

        let tray_state = self.build_tray_state(TrayInput {
            backups: &backup_summaries,
            destinations: &dest_summaries,
            secret_store_locked: secret_store_status.locked,
            overall: &overall,
            blocking: blocking.as_ref(),
            restic_status: &restic_status,
            global_pause: global_pause_active,
            paused_backup_window,
            now,
        });

        let recent_runs = self
            .caches
            .runs
            .iter()
            .take(200)
            .cloned()
            .map(|mut run| {
                let is_empty_restore_warning = matches!(run.kind(), RunKind::Restore { .. })
                    && run.status() == RunStatus::Warning
                    && run
                        .restore()
                        .is_some_and(|r| r.files_new + r.files_overwritten == 0);
                if run.error_kind().is_none()
                    && matches!(run.status(), RunStatus::Error | RunStatus::Warning)
                    && !is_empty_restore_warning
                {
                    let transport =
                        errors::destination_transport(&self.config, run.destination_id());
                    let pending_forget = run
                        .backup_id()
                        .is_some_and(|bid| self.is_pending_forget_cached(bid));
                    let unreadable = self.caches.run_unreadable.get(run.id());
                    let info = extract_last_run_error_info(
                        Some(&run),
                        transport,
                        pending_forget,
                        unreadable,
                    );
                    if let Some(kind) = info.error_kind {
                        run.backfill_error_kind(kind);
                    }
                }
                run
            })
            .collect();
        let state = DaemonStateDto {
            daemon_version: crate::daemon_version().to_string(),
            daemon_build_commit: crate::build_commit().to_string(),
            has_config_file: self.has_config_file,
            config_load_error: self.config_load_error.clone(),
            config: self.config.clone(),
            restic_status,
            secret_store_status,
            blocking,
            overall,
            backups: backup_summaries,
            destinations: dest_summaries,
            recent_runs,
            active_mounts: self.sorted_active_mount_dtos(),
        };

        (state, tray_state)
    }

    fn sorted_active_mount_dtos(&self) -> Vec<crate::dbus_api::ActiveMountDto> {
        let mut mounts: Vec<_> = self
            .active_mounts
            .values()
            .map(super::super::restore::mount::ActiveMountEntry::to_dto)
            .chain(self.unmounting_mounts.values().cloned())
            .collect();
        mounts.sort_by(|a, b| {
            a.mounted_at_unix
                .cmp(&b.mounted_at_unix)
                .then_with(|| a.destination_id.cmp(&b.destination_id))
        });
        mounts
    }

    fn build_backup_summary(
        &self,
        backup: &Backup,
        nested_map: &HashMap<BackupId, Vec<NestedSourceConflict>>,
        global_pause_raw: Option<&PauseState>,
        now: OffsetDateTime,
        dest_password_rejected: &mut HashMap<DestinationId, bool>,
        paused_backup_window: &mut Option<(OffsetDateTime, Option<OffsetDateTime>)>,
    ) -> BackupSummaryDto {
        let dest_name = self.config.destination(&backup.destination_id).map_or_else(
            || backup.destination_id.as_str().to_string(),
            |d| d.name.clone(),
        );

        let active_run = self
            .claims
            .active_runs
            .values()
            .find(|entry| entry.backup_id.as_ref() == Some(&backup.id))
            .map(|entry| entry.run.clone());

        let last_run = self
            .caches
            .last_finished_backup_run(&backup.id)
            .cloned()
            .or_else(|| {
                self.caches
                    .runs
                    .iter()
                    .find(|r| r.is_backup_run_of(&backup.id))
                    .cloned()
            });

        let pending_forget = self.is_pending_forget_cached(&backup.id);
        let err_info = extract_last_run_error_info(
            last_run.as_ref(),
            errors::destination_transport(&self.config, &backup.destination_id),
            pending_forget,
            last_run
                .as_ref()
                .and_then(|r| self.caches.run_unreadable.get(r.id())),
        );
        if err_info.wrong_password {
            dest_password_rejected.insert(backup.destination_id.clone(), true);
        }

        let availability = self.availability_for_backup(backup);
        let dest_busy = self.is_destination_busy(&backup.destination_id);
        let rs = self.backup_runtime_state(&backup.id);
        let last_success_at = self.last_successful_backup_at_cached(&backup.id);
        let missing_last_snapshot = self.caches.missing_snapshots.missing(
            &self.caches.runs,
            &backup.id,
            &backup.destination_id,
        );

        let dest_is_removable = self
            .config
            .destination(&backup.destination_id)
            .is_some_and(Destination::is_removable_or_legacy_media);
        let eval = evaluate_backup_schedule(
            &BackupScheduleEvalInput {
                backup,
                runtime_state: &rs,
                last_success_at,
                overdue_anchor_at: None,
                global_pause: global_pause_raw,
                global_overdue_threshold: self.config.default_overdue_threshold,
                source_available: availability.source_available,
                destination_reachable: availability.destination_available,
                destination_busy: dest_busy,
                has_permanent_error: err_info.blocks_schedule,
                missing_last_snapshot,
                destination_is_removable: dest_is_removable,
                on_connect_armed_at: self.ephemeral.armed_on_connect.get(&backup.id).copied(),
            },
            &self.system_env,
            now,
            &self.timezone,
        );

        if eval.is_paused
            && let Some(ps) = eval.paused_since
            && paused_backup_window.is_none()
        {
            *paused_backup_window = Some((ps, eval.paused_until));
        }

        let pending = self.resolve_backup_pending_summary(BackupPendingSummaryInput {
            backup,
            rs: &rs,
            eval: &eval,
            availability: &availability,
            active_run: active_run.as_ref(),
            last_run: last_run.as_ref(),
            has_error: err_info.blocks_schedule,
            dest_busy,
        });

        BackupSummaryDto {
            backup: backup.clone(),
            revision: revision_of(backup),
            destination_name: dest_name,
            last_run,
            active_run,
            availability,
            has_error: err_info.has_error,
            is_overdue: eval.is_overdue,
            error_action: err_info.error_action,
            error_kind: err_info.error_kind,
            error_detail: err_info.error_detail,
            error_exit_code: err_info.error_exit_code,
            unreadable_files: err_info.unreadable_files,
            pending_forget,
            nested_warnings: nested_map.get(&backup.id).cloned().unwrap_or_default(),
            exclude_lint_warnings: lint_exclude_rules(&backup.excludes),
            is_paused: eval.is_paused,
            paused_since_unix: eval.paused_since.map(time::OffsetDateTime::unix_timestamp),
            paused_until_unix: eval.paused_until.map(time::OffsetDateTime::unix_timestamp),
            next_scheduled_at_unix: eval
                .next_scheduled_at
                .map(time::OffsetDateTime::unix_timestamp),
            pending_primary_code: pending.codes.first().copied(),
            pending_reason_codes: pending.codes,
            pending_retry_at_unix: pending.retry_at_unix,
            missed_slots_count: eval.missed_slots_for_overdue,
            // While the last success's snapshot is missing, the newest one that is still there.
            last_success_at_unix: missing_last_snapshot
                .map_or(last_success_at, |m| m.newest_existing_at)
                .map(OffsetDateTime::unix_timestamp),
            last_snapshot_missing: missing_last_snapshot.is_some(),
            has_unmet_run_condition: !pending.unmet_run_conditions.is_empty(),
            battery_percent: pending
                .unmet_run_conditions
                .contains(&PendingReasonCode::OnBattery)
                .then_some(self.system_env.battery_percent)
                .flatten(),
            unmet_run_conditions: pending.unmet_run_conditions,
            meta_pending: self.meta_pending(backup),
        }
    }

    fn resolve_backup_pending_summary(
        &self,
        input: BackupPendingSummaryInput<'_>,
    ) -> PendingReasonsSummary {
        let BackupPendingSummaryInput {
            backup,
            rs,
            eval,
            availability,
            active_run,
            last_run,
            has_error,
            dest_busy,
        } = input;
        let dest_is_removable = self
            .config
            .destination(&backup.destination_id)
            .is_some_and(Destination::is_removable_or_legacy_media);
        let calm_unplugged = dest_is_removable
            && !availability.destination_available
            && !self
                .probes
                .dest_uuid_mismatch
                .contains(&backup.destination_id);
        resolve_backup_pending_summary(&BackupPendingInput {
            backup,
            runtime_state: rs,
            eval,
            source_available: availability.source_available,
            destination_available: availability.destination_available,
            has_active_run: active_run.is_some(),
            last_run: if calm_unplugged { None } else { last_run },
            has_error,
            dest_busy,
            is_queued: self.ephemeral.queued_backups.contains(&backup.id),
            system_env: &self.system_env,
        })
    }

    fn build_destination_summary(
        &self,
        dest: &Destination,
        dest_password_rejected: &HashMap<DestinationId, bool>,
        global_pause_raw: Option<&PauseState>,
        now: OffsetDateTime,
    ) -> DestinationSummaryDto {
        let backup_count = self
            .config
            .backups
            .iter()
            .filter(|b| b.destination_id == dest.id)
            .count();
        let avail = self.availability_for_destination(dest);
        let password_rejected = dest_password_rejected
            .get(&dest.id)
            .copied()
            .unwrap_or(false);
        let stale_lock_count = self
            .caches
            .dest_stale_locks
            .get(&dest.id)
            .copied()
            .unwrap_or(0);
        let has_stale_lock = stale_lock_count > 0;
        let ds = self.destination_maintenance_state(&dest.id);
        let pending_forget_count = self
            .config
            .backups
            .iter()
            .filter(|b| b.destination_id == dest.id && self.is_pending_forget_cached(&b.id))
            .count();
        // Maintenance waits for every other run on the destination, restores and mounts included.
        let dest_busy = self.claims.has_active_mount(&dest.id)
            || self
                .claims
                .active_runs
                .values()
                .any(|e| e.run.destination_id() == &dest.id);
        let last_maintenance_run = self
            .caches
            .runs
            .iter()
            .find(|r| r.destination_id() == &dest.id && matches!(r.kind(), RunKind::Maintenance))
            .cloned();
        let has_permanent_error = last_maintenance_run
            .as_ref()
            .is_some_and(|r| maintenance_run_blocks_schedule(r, Transport::of(&dest.kind)));
        let m_eval = evaluate_destination_maintenance(
            &DestinationMaintenanceEvalInput {
                destination: dest,
                state: &ds,
                has_pending_forget: pending_forget_count > 0,
                global_pause: global_pause_raw,
                destination_busy: dest_busy,
                destination_reachable: avail.reachable,
                has_permanent_error,
            },
            &self.system_env,
            now,
            &self.timezone,
        );
        let maintenance_running = self.claims.active_runs.values().any(|e| {
            e.run.destination_id() == &dest.id && matches!(e.run.kind(), RunKind::Maintenance)
        });
        let maint_failed = last_maintenance_run
            .as_ref()
            .is_some_and(|r| r.status() == RunStatus::Error);
        let uuid_mismatch = self.probes.dest_uuid_mismatch.contains(&dest.id);
        let is_calm_unplugged =
            dest.is_removable_or_legacy_media() && !avail.reachable && !uuid_mismatch;
        let has_problem = (!avail.reachable && !is_calm_unplugged)
            || password_rejected
            || has_stale_lock
            || maint_failed;
        let maintenance_pending_reason = (!maintenance_running
            && !is_pause_active(global_pause_raw, now))
        .then(|| self.maintenance_pending_code(&m_eval, avail.reachable, dest_busy))
        .flatten();
        let maintenance_retry_at_unix = (maintenance_pending_reason
            == Some(PendingReasonCode::Backoff))
        .then(|| {
            ds.maintenance_backoff_until
                .map(time::OffsetDateTime::unix_timestamp)
        })
        .flatten();

        let stored_repository = self.history.repository_id(&dest.id).ok().flatten();
        let repository_format_version = stored_repository
            .as_ref()
            .and_then(RepositoryId::format_version)
            .filter(|_| avail.reachable);
        DestinationSummaryDto {
            destination: dest.clone(),
            revision: revision_of(dest),
            backup_count,
            availability: avail,
            password_rejected,
            has_stale_lock,
            has_problem,
            next_prune_at_unix: m_eval
                .next_prune_at
                .map(time::OffsetDateTime::unix_timestamp),
            next_check_at_unix: m_eval
                .next_check_at
                .map(time::OffsetDateTime::unix_timestamp),
            last_prune_at_unix: ds.last_prune_at.map(time::OffsetDateTime::unix_timestamp),
            last_check_at_unix: ds.last_check_at.map(time::OffsetDateTime::unix_timestamp),
            last_maintenance_run,
            maintenance_running,
            pending_forget_count,
            stale_lock_count,
            maintenance_pending_reason,
            maintenance_retry_at_unix,
            repository_id: stored_repository.map(|id| id.to_string()),
            repository_format_version,
            busy: self.claims.has_any_activity(&dest.id),
            last_connected_at_unix: ds.last_connected_at.map(OffsetDateTime::unix_timestamp),
            recovery_kit_last_tested_at_unix: ds
                .tested_at_for_kit(dest.recovery_kit_key())
                .map(OffsetDateTime::unix_timestamp),
            uuid_mismatch,
        }
    }

    /// Why due maintenance work waits, with the backup pending-reason codes:
    /// `destination_unreachable`, `on_battery`, `metered`, `queue`, `backoff`.
    fn maintenance_pending_code(
        &self,
        m_eval: &DestinationMaintenanceNeed,
        reachable: bool,
        dest_busy: bool,
    ) -> Option<PendingReasonCode> {
        maintenance_pending_code(m_eval, reachable, dest_busy, &self.system_env)
    }

    fn build_tray_state(&self, input: TrayInput<'_>) -> KesticTrayState {
        let TrayInput {
            backups,
            destinations,
            secret_store_locked,
            overall,
            blocking,
            restic_status,
            global_pause,
            paused_backup_window,
            now,
        } = input;
        let tray_backups = backups
            .iter()
            .map(|b| {
                let is_running_dest = self.claims.active_runs.values().any(|r| {
                    r.run.destination_id() == &b.backup.destination_id && !r.admits_backup()
                });
                let label = match b.availability.blocked_reason {
                    Some(reason) if !b.availability.available => {
                        let reason = tr(&reason.message(b.availability.source_status));
                        format!("{} ({reason})", b.backup.name)
                    }
                    _ => b.backup.name.clone(),
                };
                TrayBackupItem {
                    backup_id: b.backup.id.as_str().to_string(),
                    label,
                    enabled: b.availability.available && !is_running_dest,
                }
            })
            .collect();

        let tray_paused_line = match (self.simulated_status, global_pause) {
            (Some(_), _) if overall.paused => Some(tr(&schedules_paused_message())),
            (_, Some(p)) => Some(self.format_pause_label(p.paused_since, p.paused_until, now)),
            _ => paused_backup_window.map(|(ps, pu)| self.format_pause_label(ps, pu, now)),
        };
        let tray_next_backup_line = overall.next_scheduled_at_unix.and_then(|ts| {
            OffsetDateTime::from_unix_timestamp(ts)
                .ok()
                .map(|dt| next_backup_text(dt, now, &self.timezone, &DaemonTimeFormat))
        });
        let headline = self
            .simulated_status
            .and_then(simulated_headline)
            .unwrap_or_else(|| {
                let active = overall.active_run_info();
                tr(&overall_headline(
                    &overall.counts(backups.len(), destinations),
                    active.as_ref(),
                    blocking_message(blocking, restic_status),
                ))
            });

        let active_mounts: Vec<TrayMountItem> = self
            .sorted_active_mount_dtos()
            .into_iter()
            .map(|m| TrayMountItem {
                destination_id: m.destination_id,
                destination_name: m.destination_name,
                open_path: m.open_path,
            })
            .collect();

        KesticTrayState {
            status: overall.tray_status,
            icon_name: "kestic-symbolic".to_string(),
            icon_theme_path: self.icon_theme_path.clone(),
            overlay_icon_name: overall.overlay_icon.clone(),
            tooltip_title: "Kestic".to_string(),
            tooltip_description: headline.clone(),
            status_line: headline,
            running_run: overall.active_run_progress.clone(),
            paused_line: tray_paused_line,
            next_backup_line: tray_next_backup_line,
            global_paused: global_pause.is_some(),
            backups: tray_backups,
            active_mounts,
            blocking_active: blocking.is_some(),
            recovery_kit: combined_kit_hint(
                destinations.iter().map(|d| d.kit_hint(secret_store_locked)),
            ),
        }
    }

    fn compute_overall_status(
        &self,
        backups: &[BackupSummaryDto],
        destinations: &[DestinationSummaryDto],
        blocking: Option<&BlockingStateDto>,
        global_pause: Option<&PauseState>,
        paused_backup_window: Option<(OffsetDateTime, Option<OffsetDateTime>)>,
        now: OffsetDateTime,
    ) -> OverallStatusDto {
        // A backup or maintenance comes first: «Cancel Running Backup» in the tray acts on it.
        let active_run_progress = self
            .claims
            .active_runs
            .values()
            .filter(|e| !e.is_meta())
            .min_by_key(|e| e.is_restore())
            .map(|e| e.progress.clone());

        if let Some(sim) = self.simulated_status {
            return self.compute_simulated_overall_status(sim, active_run_progress);
        }

        let shown_runs = self
            .claims
            .active_runs
            .values()
            .filter(|e| !e.is_meta())
            .count();
        let summaries: Vec<BackupStatusSummary<'_>> = backups
            .iter()
            .map(|b| BackupStatusSummary {
                has_error: b.has_error,
                is_overdue: b.is_overdue,
                is_paused: b.is_paused,
                last_snapshot_missing: b.last_snapshot_missing,
                pending_primary_code: b.pending_primary_code,
                active_run: b.active_run.as_ref(),
                last_run: b.last_run.as_ref(),
                schedule: &b.backup.schedule,
            })
            .collect();
        let destination_problems = destinations
            .iter()
            .filter(|d| d.has_headline_problem())
            .count();
        let counts = collect_overall_counts(
            &summaries,
            shown_runs,
            destination_problems,
            global_pause.is_some(),
        );
        let worst_kind = select_worst_overall_kind(blocking.is_some(), backups.is_empty(), &counts);
        let (tray_status, overlay) =
            compute_tray_presentation(worst_kind, counts.running_count > 0, counts.any_paused);

        let paused_since_unix = global_pause
            .map(|p| p.paused_since.unix_timestamp())
            .or_else(|| paused_backup_window.map(|(ps, _)| ps.unix_timestamp()));
        let paused_until_unix = global_pause
            .and_then(|p| p.paused_until.map(time::OffsetDateTime::unix_timestamp))
            .or_else(|| {
                paused_backup_window
                    .and_then(|(_, pu)| pu.map(time::OffsetDateTime::unix_timestamp))
            });

        let earliest_next = backups
            .iter()
            .filter(|b| !b.is_paused)
            .filter_map(|b| {
                b.next_scheduled_at_unix
                    .map(|ts| (ts, b.backup.name.clone()))
            })
            .min_by_key(|(ts, _)| *ts);
        let (next_scheduled_at_unix, next_scheduled_backup_name) = match earliest_next {
            Some((ts, name)) => (Some(ts), Some(name)),
            None => (None, None),
        };

        OverallStatusDto {
            kind: worst_kind,
            tray_status,
            overlay_icon: overlay.to_string(),
            failed_count: counts.failed_count,
            warning_count: counts.warning_count,
            overdue_count: counts.overdue_count,
            running_count: counts.running_count,
            waiting_count: counts.waiting_count,
            paused: counts.global_paused,
            now_unix: now.unix_timestamp(),
            paused_since_unix,
            paused_until_unix,
            next_scheduled_backup_name,
            next_scheduled_at_unix,
            active_run_progress,
            backups_have_attention: counts.failed_count > 0 || counts.overdue_count > 0,
            destinations_have_attention: destinations.iter().any(|d| d.has_problem),
        }
    }

    fn compute_simulated_overall_status(
        &self,
        sim: SimulatedOverallStatus,
        active_run_progress: Option<ActiveRunProgressDto>,
    ) -> OverallStatusDto {
        let (kind, is_running, is_paused) = match sim {
            SimulatedOverallStatus::Overdue => (OverallStatusKind::Overdue, false, false),
            SimulatedOverallStatus::Paused => (OverallStatusKind::Paused, false, true),
            SimulatedOverallStatus::Waiting => (OverallStatusKind::Pending, false, false),
            SimulatedOverallStatus::PausedAndWaiting => (OverallStatusKind::Pending, false, true),
            SimulatedOverallStatus::MaintenanceRunning | SimulatedOverallStatus::RestoreRunning => {
                (OverallStatusKind::Running, true, false)
            }
        };
        let (tray_status, overlay) = compute_tray_presentation(kind, is_running, is_paused);
        OverallStatusDto {
            kind,
            tray_status,
            overlay_icon: overlay.to_string(),
            failed_count: 0,
            warning_count: 0,
            overdue_count: usize::from(matches!(sim, SimulatedOverallStatus::Overdue)),
            running_count: usize::from(is_running),
            waiting_count: usize::from(matches!(
                sim,
                SimulatedOverallStatus::Waiting | SimulatedOverallStatus::PausedAndWaiting
            )),
            paused: is_paused,
            now_unix: self.clock.now_unix_secs(),
            paused_since_unix: None,
            paused_until_unix: None,
            next_scheduled_backup_name: None,
            next_scheduled_at_unix: None,
            active_run_progress,
            backups_have_attention: matches!(sim, SimulatedOverallStatus::Overdue),
            destinations_have_attention: false,
        }
    }
}

/// Tray headline of the simulated running states, which have no counts behind them (the
/// other simulated states use the regular headline).
fn simulated_headline(sim: SimulatedOverallStatus) -> Option<String> {
    match sim {
        SimulatedOverallStatus::MaintenanceRunning => Some(tr(&maintenance_running_message())),
        SimulatedOverallStatus::RestoreRunning => Some(i18n("Restore running").into()),
        _ => None,
    }
}

/// The code of a run kind for progress DTOs.
fn run_kind_code(kind: &RunKind) -> RunKindCode {
    match kind {
        RunKind::Backup { .. } => RunKindCode::Backup,
        RunKind::Maintenance => RunKindCode::Maintenance,
        RunKind::Restore { .. } => RunKindCode::Restore,
        RunKind::Meta { .. } => RunKindCode::Meta,
    }
}
