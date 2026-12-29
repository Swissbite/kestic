// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scheduler evaluation tick, global/per-backup pause/resume, and settings updates.

use super::backup::runner::{start_scheduled_backup_async, upsert_pending_run_entry};
use super::destination::availability::{
    drain_queued_backups_async, trigger_background_source_probe,
};
use super::error::KesticServiceErr;
use super::error::parse_backup_id;
use super::maintenance::run_scheduled_maintenance_async;
use super::meta::{MetaDispatch, dispatch_meta_writes, plan_meta_writes};
use super::state::DaemonCore;
use crate::dbus_server::emit_status_changed;
use crate::i18n::{i18n, i18np, tr};
use crate::notifications::{KesticEvent, NotificationSink, overdue_actions};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, NotificationSettings, RunKind, RunStatus,
    Schedule,
};
use kestic_core::mount::SourceCheckResult;
use kestic_core::removable::{
    effective_unplugged_reminder_days, should_send_unplugged_reminder, unplugged_reminder_due,
};
use kestic_core::restic::Transport;
use kestic_core::run::errors::{
    destination_transport, maintenance_run_blocks_schedule, run_blocks_schedule,
};
use kestic_core::run::history::{DestinationMaintenanceState, PauseState};
use kestic_core::schedule::scheduler::{
    self, BackupScheduleEvalInput, BackupScheduleEvaluation, DestinationMaintenanceEvalInput,
    DestinationMaintenanceNeed, DestinationTickAction, PauseDuration, TimezoneSpec,
    collect_pending_preconditions, compute_pause_until, evaluate_backup_schedule,
    evaluate_destination_maintenance, evaluate_run_conditions, is_pause_active,
    maintenance_slots_between, plan_destination_actions, validate_pause_duration,
};
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::local_date;
use kestic_i18n::messages::{last_success_message, relative_time_message};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread;
use time::OffsetDateTime;

impl DaemonCore {
    pub(crate) fn pause_global(&mut self, duration_json: &str) -> Result<(), KesticServiceErr> {
        let duration: PauseDuration = serde_json::from_str(duration_json).map_err(|e| {
            KesticServiceErr::InvalidInput(format!("invalid pause duration JSON: {e}"))
        })?;
        validate_pause_duration(duration)
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        let now = self.clock.now_utc();
        let schedules: Vec<&Schedule> = self.config.backups.iter().map(|b| &b.schedule).collect();
        let paused_until = compute_pause_until(now, duration, &schedules, &self.timezone);
        let pause = PauseState {
            paused_since: now,
            paused_until,
        };
        self.set_global_pause_cached(Some(&pause))
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        let backup_ids: Vec<BackupId> = self.config.backups.iter().map(|b| b.id.clone()).collect();
        for bid in &backup_ids {
            let _ = self.delete_pending_runs_cached(bid);
        }
        self.ephemeral.queued_backups.clear();
        self.ephemeral.armed_on_connect.clear();
        Ok(())
    }

    pub(crate) fn resume_global(&mut self) -> Result<(), KesticServiceErr> {
        let now = self.clock.now_utc();
        self.set_global_pause_cached(None)
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        // reset overdue anchor on resume so paused slots do not count as overdue.
        let backup_ids: Vec<BackupId> = self.config.backups.iter().map(|b| b.id.clone()).collect();
        for id in &backup_ids {
            let mut rs = self.load_backup_runtime_state(id);
            if !is_pause_active(rs.pause.as_ref(), now) {
                rs.overdue_anchor_at = Some(now);
                rs.last_overdue_notified_at = None;
                let _ = self.store_backup_runtime_state(id, &rs);
            }
        }
        Ok(())
    }

    pub(crate) fn pause_backup(
        &mut self,
        backup_id: &str,
        duration_json: &str,
    ) -> Result<(), KesticServiceErr> {
        let b_id = parse_backup_id(backup_id)?;
        let backup = self
            .config
            .backup(&b_id)
            .ok_or_else(|| KesticServiceErr::NotFound(backup_id.to_string()))?;
        let duration: PauseDuration = serde_json::from_str(duration_json).map_err(|e| {
            KesticServiceErr::InvalidInput(format!("invalid pause duration JSON: {e}"))
        })?;
        validate_pause_duration(duration)
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        let now = self.clock.now_utc();
        let paused_until = compute_pause_until(now, duration, &[&backup.schedule], &self.timezone);
        let mut rs = self.load_backup_runtime_state(&b_id);
        rs.pause = Some(PauseState {
            paused_since: now,
            paused_until,
        });
        self.store_backup_runtime_state(&b_id, &rs)
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        let _ = self.delete_pending_runs_cached(&b_id);
        self.ephemeral.remove_queued_backup(&b_id);
        self.ephemeral.armed_on_connect.remove(&b_id);
        Ok(())
    }

    pub(crate) fn resume_backup(&mut self, backup_id: &str) -> Result<(), KesticServiceErr> {
        let b_id = parse_backup_id(backup_id)?;
        if self.config.backup(&b_id).is_none() {
            return Err(KesticServiceErr::NotFound(backup_id.to_string()));
        }
        let now = self.clock.now_utc();
        let mut rs = self.load_backup_runtime_state(&b_id);
        rs.pause = None;
        // reset overdue anchor to resume timestamp.
        rs.overdue_anchor_at = Some(now);
        rs.last_overdue_notified_at = None;
        self.store_backup_runtime_state(&b_id, &rs)
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        Ok(())
    }

    pub(crate) fn update_settings(
        &mut self,
        default_overdue_threshold: u32,
        notifications_json: &str,
        manual_only_hint_days: u32,
    ) -> Result<(), KesticServiceErr> {
        if default_overdue_threshold == 0 {
            return Err(KesticServiceErr::InvalidInput(
                "default_overdue_threshold must be >= 1".to_string(),
            ));
        }
        if manual_only_hint_days == 0 {
            return Err(KesticServiceErr::InvalidInput(
                "manual_only_hint_days must be >= 1".to_string(),
            ));
        }
        let notifications: NotificationSettings = serde_json::from_str(notifications_json)
            .map_err(|e| {
                KesticServiceErr::InvalidInput(format!("invalid notifications JSON: {e}"))
            })?;
        let mut next = self.config.clone();
        next.default_overdue_threshold = default_overdue_threshold;
        next.manual_only_hint_days = manual_only_hint_days;
        next.notifications = notifications;
        next.validate()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        self.persist_config(next)?;
        Ok(())
    }
}

/// An «overdue» notification to send: the backup's name, its missed slots and when it last
/// succeeded, as of `now`.
struct OverdueNotice {
    backup_id: String,
    name: String,
    missed: usize,
    last_success_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
}

impl OverdueNotice {
    /// Text of the notification: the missed slots, then the last success on its own line.
    fn body(&self) -> String {
        let missed = i18np(
            "%1 scheduled backup missed",
            "%1 scheduled backups missed",
            self.missed,
            &[],
        );
        let ago = self
            .last_success_at
            .map(|t| tr(&relative_time_message((self.now - t).whole_seconds())));
        format!("{missed}\n{}", tr(&last_success_message(ago.as_deref())))
    }
}

/// Calm reminder notification for a removable destination that has been disconnected too long.
struct UnpluggedReminderNotice {
    backup_id: String,
    dest_name: String,
    days: u32,
}

/// Planned outcome of one scheduler evaluation (computed under the `DaemonCore` lock).
struct TickPlan {
    actions: Vec<DestinationTickAction>,
    overdue_notices: Vec<OverdueNotice>,
    unplugged_notices: Vec<UnpluggedReminderNotice>,
    conn_opt: Option<zbus::Connection>,
    state_dto_opt: Option<crate::dbus_api::DaemonStateDto>,
    notif_settings: NotificationSettings,
    notification_sink: Arc<dyn NotificationSink>,
    /// A queued backup's destination is idle (e.g. its earlier start lost a claim race).
    drain_queue: bool,
    meta_writes: Vec<MetaDispatch>,
}

/// Evaluates scheduled backups & destination maintenance for one tick.
///
/// Runs on the daemon main loop, so it only evaluates and claims under the `DaemonCore` lock;
/// everything that can block (restic/Secret Service probe, source stat, destination preflight,
/// desktop notifications) runs on worker threads, keeping `PrepareForSleep` handling prompt.
pub(super) fn tick_scheduler_async(shared: &Arc<Mutex<DaemonCore>>) {
    trigger_background_source_probe(Arc::clone(shared));

    let plan = {
        let mut guard = shared.lock_unpoisoned();
        if guard.sleep_in_progress || guard.stopping() {
            return;
        }
        plan_scheduler_tick(&mut guard)
    };

    if !plan.overdue_notices.is_empty() || !plan.unplugged_notices.is_empty() {
        let notif_settings = plan.notif_settings.clone();
        let notif_sink = Arc::clone(&plan.notification_sink);
        let notices = plan.overdue_notices;
        let unplugged = plan.unplugged_notices;
        thread::spawn(move || {
            for notice in notices {
                let summary = i18n("%1: Backup overdue").subs(&[&notice.name]);
                let body = notice.body();
                let _ = notif_sink.send_configured(
                    &notif_settings,
                    KesticEvent::BackupOverdue,
                    &summary,
                    &body,
                    &overdue_actions(&notice.backup_id),
                );
            }
            for notice in unplugged {
                let summary = i18n("%1: Drive not connected").subs(&[&notice.dest_name]);
                let body = i18np(
                    "Connect this drive to back up. Last connected %1 day ago.",
                    "Connect this drive to back up. Last connected %1 days ago.",
                    notice.days,
                    &[],
                );
                let _ = notif_sink.send_configured(
                    &notif_settings,
                    KesticEvent::UnpluggedReminder,
                    &summary,
                    &body,
                    &[crate::notifications::NotificationAction::ShowBackup(
                        notice.backup_id,
                    )],
                );
            }
        });
    }

    if let (Some(conn), Some(state_dto)) = (&plan.conn_opt, &plan.state_dto_opt) {
        emit_status_changed(conn, state_dto);
    }

    dispatch_tick_actions(shared, plan.actions);
    dispatch_meta_writes(shared, plan.meta_writes);

    if plan.drain_queue {
        let shared_drain = Arc::clone(shared);
        thread::spawn(move || drain_queued_backups_async(&shared_drain));
    }
}

fn plan_scheduler_tick(guard: &mut DaemonCore) -> TickPlan {
    let now = guard.clock.now_utc();
    let global_pause = expire_global_pause_if_due(guard, now);

    let backups_snapshot = guard.config.backups.clone();
    let destinations_snapshot = guard.config.destinations.clone();
    let mut busy_dests: HashSet<DestinationId> = guard
        .claims
        .active_runs
        .values()
        .filter(|e| !e.admits_backup())
        .map(|e| e.run.destination_id().clone())
        .collect();
    busy_dests.extend(guard.claims.claiming_destinations.iter().cloned());
    busy_dests.extend(guard.claims.exclusive_claiming_destinations.iter().cloned());
    busy_dests.extend(guard.claims.scheduled_dispatch.keys().cloned());
    // Backups run beside a restore or a metadata run; maintenance waits for both.
    let mut maintenance_busy = busy_dests.clone();
    maintenance_busy.extend(
        guard
            .claims
            .active_runs
            .values()
            .filter(|e| e.admits_backup())
            .map(|e| e.run.destination_id().clone()),
    );
    maintenance_busy.extend(
        guard
            .config
            .destinations
            .iter()
            .filter(|d| guard.has_active_meta(&d.id) || guard.claims.has_active_mount(&d.id))
            .map(|d| d.id.clone()),
    );

    let mut backup_dest_map = HashMap::new();
    let mut evaluations = Vec::with_capacity(backups_snapshot.len());
    let mut overdue_notices: Vec<OverdueNotice> = Vec::new();
    let mut unplugged_notices: Vec<UnpluggedReminderNotice> = Vec::new();

    for backup in &backups_snapshot {
        if guard
            .config
            .destination(&backup.destination_id)
            .is_some_and(|d| d.read_only)
        {
            continue;
        }
        // The start of this backup is already being dispatched on a worker thread.
        if guard
            .claims
            .scheduled_dispatch
            .values()
            .any(|b| b.as_ref() == Some(&backup.id))
        {
            continue;
        }
        backup_dest_map.insert(backup.id.clone(), backup.destination_id.clone());
        let eval = evaluate_single_backup_tick(
            guard,
            backup,
            global_pause.as_ref(),
            &busy_dests,
            now,
            &mut overdue_notices,
        );
        evaluations.push(eval);
    }

    let maint_needs: Vec<DestinationMaintenanceNeed> = destinations_snapshot
        .iter()
        .map(|dest| {
            evaluate_scheduled_maintenance_tick(
                guard,
                dest,
                &backups_snapshot,
                global_pause.as_ref(),
                &maintenance_busy,
                now,
            )
        })
        .collect();

    collect_unplugged_reminders(
        guard,
        &destinations_snapshot,
        &backups_snapshot,
        global_pause.as_ref(),
        now,
        &mut unplugged_notices,
    );

    // Locked password store / unusable restic: wait for the re-probe cooldown.
    let actions = if guard.scheduled_probe_blocked(now) {
        Vec::new()
    } else {
        plan_destination_actions(&evaluations, &maint_needs, &busy_dests, &backup_dest_map)
    };
    for action in &actions {
        let (dest_id, backup_id) = match action {
            DestinationTickAction::StartBackup {
                backup_id,
                destination_id,
            } => (destination_id.clone(), Some(backup_id.clone())),
            DestinationTickAction::StartMaintenance { destination_id, .. } => {
                (destination_id.clone(), None)
            }
        };
        busy_dests.insert(dest_id.clone());
        guard.claims.scheduled_dispatch.insert(dest_id, backup_id);
    }
    // Scheduled starts claimed their destinations above; the metadata runs take what is left.
    let meta_writes = plan_meta_writes(guard, global_pause.as_ref(), now);
    let drain_queue = guard.ephemeral.queued_backups.iter().any(|bid| {
        guard
            .config
            .backup(bid)
            .is_some_and(|b| !busy_dests.contains(&b.destination_id))
    });

    // A new day changes «tomorrow 12:00» to «today 12:00».
    let today = local_date(now, &guard.timezone);
    let new_day = guard.texts_day.is_some_and(|day| Some(day) != today);
    guard.texts_day = today;

    let state_dto_opt = if !overdue_notices.is_empty() || !actions.is_empty() || new_day {
        Some(guard.push_tray_state())
    } else {
        None
    };

    TickPlan {
        actions,
        overdue_notices,
        unplugged_notices,
        conn_opt: guard.conn.clone(),
        state_dto_opt,
        notif_settings: guard.config.notifications.clone(),
        notification_sink: Arc::clone(&guard.notification_sink),
        drain_queue,
        meta_writes,
    }
}

fn expire_global_pause_if_due(guard: &mut DaemonCore, now: OffsetDateTime) -> Option<PauseState> {
    let mut global_pause = guard.global_pause_cached();
    if let Some(ref gp) = global_pause
        && let Some(until) = gp.paused_until
        && now >= until
    {
        let _ = guard.set_global_pause_cached(None);
        global_pause = None;
        let backup_ids: Vec<BackupId> = guard.config.backups.iter().map(|b| b.id.clone()).collect();
        for id in &backup_ids {
            let mut rs = guard.load_backup_runtime_state(id);
            if !is_pause_active(rs.pause.as_ref(), now) {
                let anchor = rs.overdue_anchor_at.map_or(until, |a| a.max(until));
                rs.overdue_anchor_at = Some(anchor);
                rs.last_overdue_notified_at = None;
                let _ = guard.store_backup_runtime_state(id, &rs);
            }
        }
    }
    global_pause
}

fn evaluate_single_backup_tick(
    guard: &mut DaemonCore,
    backup: &Backup,
    global_pause: Option<&PauseState>,
    busy_dests: &HashSet<DestinationId>,
    now: OffsetDateTime,
    overdue_notices: &mut Vec<OverdueNotice>,
) -> BackupScheduleEvaluation {
    let mut rs = guard.load_backup_runtime_state(&backup.id);

    // Expire finished per-backup pause.
    if let Some(ref p) = rs.pause
        && let Some(until) = p.paused_until
        && now >= until
    {
        rs.pause = None;
        let anchor = rs.overdue_anchor_at.map_or(until, |a| a.max(until));
        rs.overdue_anchor_at = Some(anchor);
        rs.last_overdue_notified_at = None;
        let _ = guard.store_backup_runtime_state(&backup.id, &rs);
    }

    let last_success_at = guard.last_successful_backup_at_cached(&backup.id);
    let missing_last_snapshot = guard.caches.missing_snapshots.missing(
        &guard.caches.runs,
        &backup.id,
        &backup.destination_id,
    );

    // Reset stale backoff state from an earlier slot once a newer regular slot arrives.
    let due_now_slot = scheduler::catchup_due_slot(
        &backup.schedule,
        last_success_at,
        missing_last_snapshot,
        rs.baseline_at,
        now,
        &guard.timezone,
    );
    if let (Some(latest_slot), Some(failed_at)) = (due_now_slot, rs.last_failure_at)
        && latest_slot > failed_at
        && (rs.backoff_attempt > 0 || rs.backoff_until.is_some())
    {
        scheduler::clear_backup_backoff(&mut rs);
        let _ = guard.store_backup_runtime_state(&backup.id, &rs);
    }

    let backoff_elapsed = rs.backoff_until.is_some_and(|until| now >= until);

    // Only permanent errors (wrong password, missing repository, configuration) block the
    // schedule; transient failures (network, DNS, lock) are retried.
    let has_error = guard
        .caches
        .runs
        .iter()
        .find(|r| {
            r.is_backup_run_of(&backup.id)
                && !matches!(r.status(), RunStatus::Pending | RunStatus::Running)
        })
        .is_some_and(|r| {
            run_blocks_schedule(
                r,
                destination_transport(&guard.config, &backup.destination_id),
            )
        });
    let source_ok = guard
        .probes
        .source_availability
        .get(&backup.id)
        .is_none_or(SourceCheckResult::is_ok);
    let cached_dest_ok = guard
        .probes
        .dest_availability
        .get(&backup.destination_id)
        .is_none_or(|d| d.reachable);
    let dest_busy = busy_dests.contains(&backup.destination_id);
    let destination_is_removable = guard
        .config
        .destination(&backup.destination_id)
        .is_some_and(Destination::is_removable_or_legacy_media);
    let is_paused = is_pause_active(rs.pause.as_ref(), now) || is_pause_active(global_pause, now);
    if is_paused || has_error {
        guard.ephemeral.armed_on_connect.remove(&backup.id);
    }
    let on_connect_armed_at = guard.ephemeral.armed_on_connect.get(&backup.id).copied();
    let can_probe_unreachable_dest = !cached_dest_ok
        && !destination_is_removable
        && !dest_busy
        && !has_error
        && source_ok
        && due_now_slot.is_some()
        && !is_paused
        && evaluate_run_conditions(&backup.run_conditions, &guard.system_env).is_empty()
        && (backoff_elapsed || (rs.backoff_attempt == 0 && rs.backoff_until.is_none()));
    let dest_ok = cached_dest_ok || can_probe_unreachable_dest;

    let mut eval = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup,
            runtime_state: &rs,
            last_success_at,
            overdue_anchor_at: None,
            global_pause,
            global_overdue_threshold: guard.config.default_overdue_threshold,
            source_available: source_ok,
            destination_reachable: dest_ok,
            destination_busy: dest_busy,
            has_permanent_error: has_error,
            missing_last_snapshot,
            destination_is_removable,
            on_connect_armed_at,
        },
        &guard.system_env,
        now,
        &guard.timezone,
    );

    // Allow sleep-interrupted backups (even ManualOnly) to resume after wake, except while a
    // removable destination is unplugged (which stays calm instead of Pending).
    if eval.due_slot.is_none()
        && !eval.is_paused
        && !has_error
        && guard.sleep_interrupted_backups.contains(&backup.id)
        && (!destination_is_removable || dest_ok)
    {
        let unmet = collect_pending_preconditions(
            source_ok,
            dest_ok,
            &backup.run_conditions,
            &guard.system_env,
            dest_busy,
            eval.in_backoff,
        );
        eval.due_slot = Some(now);
        eval.should_start_now = unmet.is_empty();
        eval.unmet_preconditions = unmet;
    }

    if eval.is_overdue && rs.last_overdue_notified_at.is_none() {
        rs.last_overdue_notified_at = Some(now);
        let _ = guard.store_backup_runtime_state(&backup.id, &rs);
        overdue_notices.push(OverdueNotice {
            backup_id: backup.id.as_str().to_string(),
            name: backup.name.clone(),
            missed: eval.missed_slots_for_overdue,
            last_success_at,
            now,
        });
    }

    if !eval.should_start_now
        && !eval.is_paused
        && !has_error
        && !dest_busy
        && !eval.unmet_preconditions.is_empty()
    {
        let primary = &eval.unmet_preconditions[0];
        let msg = guard.localized_pending_reason(primary, rs.backoff_until, now);
        upsert_pending_run_entry(guard, backup, primary.to_pending_reason(), msg);
    } else if (eval.is_paused || has_error) && !guard.ephemeral.queued_backups.contains(&backup.id)
    {
        // Without a due slot the scheduler never wrote a pending entry; pending entries of
        // not-due backups (e.g. a «Back up all» skip) stay in the history until the
        // next run of that backup replaces them.
        let _ = guard.delete_pending_runs_cached(&backup.id);
    }

    eval
}

/// Read-only check whether any backup on `dest_id` is currently due and runnable
/// (`should_start_now == true`), without mutating SQLite or in-memory state.
pub(in crate::service) fn has_due_backup_for_destination(
    guard: &DaemonCore,
    dest_id: &DestinationId,
    global_pause: Option<&PauseState>,
    now: OffsetDateTime,
) -> bool {
    let destination_is_removable = guard
        .config
        .destination(dest_id)
        .is_some_and(Destination::is_removable_or_legacy_media);
    let cached_dest_ok = guard
        .probes
        .dest_availability
        .get(dest_id)
        .is_none_or(|d| d.reachable);
    let dest_busy = false;
    guard
        .config
        .backups
        .iter()
        .filter(|b| &b.destination_id == dest_id)
        .any(|backup| {
            let mut rs = guard.backup_runtime_state(&backup.id);
            if let Some(ref p) = rs.pause
                && let Some(until) = p.paused_until
                && now >= until
            {
                rs.pause = None;
            }
            let last_success_at = guard.last_successful_backup_at_cached(&backup.id);
            let missing_last_snapshot = guard.caches.missing_snapshots.missing(
                &guard.caches.runs,
                &backup.id,
                &backup.destination_id,
            );
            let due_now_slot = scheduler::catchup_due_slot(
                &backup.schedule,
                last_success_at,
                missing_last_snapshot,
                rs.baseline_at,
                now,
                &guard.timezone,
            );
            if let (Some(latest_slot), Some(failed_at)) = (due_now_slot, rs.last_failure_at)
                && latest_slot > failed_at
                && (rs.backoff_attempt > 0 || rs.backoff_until.is_some())
            {
                scheduler::clear_backup_backoff(&mut rs);
            }
            let backoff_elapsed = rs.backoff_until.is_some_and(|until| now >= until);
            let has_error = guard
                .caches
                .last_finished_backup_run(&backup.id)
                .is_some_and(|r| {
                    run_blocks_schedule(
                        r,
                        destination_transport(&guard.config, &backup.destination_id),
                    )
                });
            let source_ok = guard
                .probes
                .source_availability
                .get(&backup.id)
                .is_none_or(SourceCheckResult::is_ok);
            let is_paused =
                is_pause_active(rs.pause.as_ref(), now) || is_pause_active(global_pause, now);
            let on_connect_armed_at = (!is_paused && !has_error)
                .then(|| guard.ephemeral.armed_on_connect.get(&backup.id).copied())
                .flatten();
            let can_probe_unreachable_dest = !cached_dest_ok
                && !destination_is_removable
                && !dest_busy
                && !has_error
                && source_ok
                && due_now_slot.is_some()
                && !is_paused
                && evaluate_run_conditions(&backup.run_conditions, &guard.system_env).is_empty()
                && (backoff_elapsed || (rs.backoff_attempt == 0 && rs.backoff_until.is_none()));
            let dest_ok = cached_dest_ok || can_probe_unreachable_dest;

            let mut eval = evaluate_backup_schedule(
                &BackupScheduleEvalInput {
                    backup,
                    runtime_state: &rs,
                    last_success_at,
                    overdue_anchor_at: None,
                    global_pause,
                    global_overdue_threshold: guard.config.default_overdue_threshold,
                    source_available: source_ok,
                    destination_reachable: dest_ok,
                    destination_busy: dest_busy,
                    has_permanent_error: has_error,
                    missing_last_snapshot,
                    destination_is_removable,
                    on_connect_armed_at,
                },
                &guard.system_env,
                now,
                &guard.timezone,
            );
            if eval.due_slot.is_none()
                && !eval.is_paused
                && !has_error
                && guard.sleep_interrupted_backups.contains(&backup.id)
                && (!destination_is_removable || dest_ok)
            {
                let unmet = collect_pending_preconditions(
                    source_ok,
                    dest_ok,
                    &backup.run_conditions,
                    &guard.system_env,
                    dest_busy,
                    eval.in_backoff,
                );
                eval.should_start_now = unmet.is_empty();
            }
            eval.should_start_now
        })
}

/// Read-only check whether maintenance is currently due and runnable on `dest` (used by the
/// removable-drive completion notice guard so it waits for due maintenance without mutating
/// SQLite backoff state).
pub(in crate::service) fn is_destination_maintenance_due(
    guard: &DaemonCore,
    dest: &Destination,
    now: OffsetDateTime,
) -> bool {
    let global_pause = guard.global_pause_cached();
    let busy = HashSet::new();
    evaluate_destination_maintenance_readonly(
        guard,
        dest,
        &guard.config.backups,
        global_pause.as_ref(),
        &busy,
        now,
    )
    .due_now
}

fn evaluate_destination_maintenance_readonly(
    guard: &DaemonCore,
    dest: &Destination,
    backups_snapshot: &[Backup],
    global_pause: Option<&PauseState>,
    busy_dests: &HashSet<DestinationId>,
    now: OffsetDateTime,
) -> DestinationMaintenanceNeed {
    if dest.read_only {
        return DestinationMaintenanceNeed {
            destination_id: dest.id.clone(),
            has_pending_forget: false,
            prune_due: false,
            check_due: false,
            next_prune_at: None,
            next_check_at: None,
            in_backoff: false,
            due_now: false,
        };
    }
    let mut ds = guard.destination_maintenance_state(&dest.id);
    if should_clear_maintenance_backoff(dest, &ds, now, &guard.timezone) {
        scheduler::clear_maintenance_backoff(&mut ds);
    }
    evaluate_destination_maintenance_with_state(
        guard,
        dest,
        &ds,
        backups_snapshot,
        global_pause,
        busy_dests,
        now,
    )
}

fn should_clear_maintenance_backoff(
    dest: &Destination,
    ds: &DestinationMaintenanceState,
    now: OffsetDateTime,
    timezone: &TimezoneSpec,
) -> bool {
    let Some(failed_at) = ds.last_maintenance_failure_at else {
        return false;
    };
    if ds.maintenance_backoff_attempt == 0 && ds.maintenance_backoff_until.is_none() {
        return false;
    }
    let (prune_anchor, check_anchor) = scheduler::maintenance_anchors(ds, now);
    let latest_slot =
        maintenance_slots_between(&dest.maintenance.prune, prune_anchor, now, timezone)
            .into_iter()
            .chain(maintenance_slots_between(
                &dest.maintenance.check,
                check_anchor,
                now,
                timezone,
            ))
            .max();
    latest_slot.is_some_and(|s| s > failed_at)
}

fn evaluate_destination_maintenance_with_state(
    guard: &DaemonCore,
    dest: &Destination,
    ds: &DestinationMaintenanceState,
    backups_snapshot: &[Backup],
    global_pause: Option<&PauseState>,
    busy_dests: &HashSet<DestinationId>,
    now: OffsetDateTime,
) -> DestinationMaintenanceNeed {
    let has_pending_forget = backups_snapshot
        .iter()
        .any(|b| b.destination_id == dest.id && guard.is_pending_forget_cached(&b.id));
    let dest_busy = busy_dests.contains(&dest.id);
    let dest_ok = guard
        .probes
        .dest_availability
        .get(&dest.id)
        .is_none_or(|d| d.reachable);
    let stopped_at_host_key = guard
        .caches
        .runs
        .iter()
        .find(|r| r.destination_id() == &dest.id && matches!(r.kind(), RunKind::Maintenance))
        .is_some_and(|r| maintenance_run_blocks_schedule(r, Transport::of(&dest.kind)));
    evaluate_destination_maintenance(
        &DestinationMaintenanceEvalInput {
            destination: dest,
            state: ds,
            has_pending_forget,
            global_pause,
            destination_busy: dest_busy,
            destination_reachable: dest_ok,
            has_permanent_error: stopped_at_host_key,
        },
        &guard.system_env,
        now,
        &guard.timezone,
    )
}

fn evaluate_scheduled_maintenance_tick(
    guard: &mut DaemonCore,
    dest: &Destination,
    backups_snapshot: &[Backup],
    global_pause: Option<&PauseState>,
    busy_dests: &HashSet<DestinationId>,
    now: OffsetDateTime,
) -> DestinationMaintenanceNeed {
    if dest.read_only {
        return DestinationMaintenanceNeed {
            destination_id: dest.id.clone(),
            has_pending_forget: false,
            prune_due: false,
            check_due: false,
            next_prune_at: None,
            next_check_at: None,
            in_backoff: false,
            due_now: false,
        };
    }
    let mut ds = guard.load_destination_maintenance_state(&dest.id);
    if should_clear_maintenance_backoff(dest, &ds, now, &guard.timezone) {
        scheduler::clear_maintenance_backoff(&mut ds);
        let _ = guard.store_destination_maintenance_state(&dest.id, &ds);
    }
    evaluate_destination_maintenance_with_state(
        guard,
        dest,
        &ds,
        backups_snapshot,
        global_pause,
        busy_dests,
        now,
    )
}

fn collect_unplugged_reminders(
    guard: &mut DaemonCore,
    destinations: &[Destination],
    backups: &[Backup],
    global_pause: Option<&PauseState>,
    now: OffsetDateTime,
    out: &mut Vec<UnpluggedReminderNotice>,
) {
    if is_pause_active(global_pause, now) {
        return;
    }
    for dest in destinations {
        if !dest.is_removable_or_legacy_media()
            || guard.probes.dest_uuid_mismatch.contains(&dest.id)
        {
            continue;
        }
        let reachable = guard
            .probes
            .dest_availability
            .get(&dest.id)
            .is_none_or(|d| d.reachable);
        if reachable {
            continue;
        }
        let mut ds = guard.load_destination_maintenance_state(&dest.id);
        if !should_send_unplugged_reminder(ds.last_unplugged_reminded_at, now) {
            continue;
        }
        let best_backup = backups
            .iter()
            .filter(|b| b.destination_id == dest.id)
            .filter_map(|b| {
                let rs = guard.backup_runtime_state(&b.id);
                let paused = is_pause_active(rs.pause.as_ref(), now);
                let threshold = effective_unplugged_reminder_days(b.unplugged_reminder_days);
                let days = unplugged_reminder_due(
                    &b.schedule,
                    paused,
                    true,
                    false,
                    ds.last_connected_at,
                    threshold,
                    now,
                )?;
                Some((days, b.id.clone()))
            })
            .max_by_key(|(days, _)| *days);
        if let Some((days, backup_id)) = best_backup {
            ds.last_unplugged_reminded_at = Some(now);
            let _ = guard.store_destination_maintenance_state(&dest.id, &ds);
            out.push(UnpluggedReminderNotice {
                backup_id: backup_id.as_str().to_string(),
                dest_name: dest.name.clone(),
                days,
            });
        }
    }
}

/// Removes a destination from [`DaemonCore::scheduled_dispatch`] when its worker finishes.
struct ScheduledDispatchGuard {
    shared: Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
}

impl Drop for ScheduledDispatchGuard {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.lock_unpoisoned();
            guard.claims.scheduled_dispatch.remove(&self.dest_id);
        }
        super::removable::maybe_emit_removable_safe_notice(&self.shared, &self.dest_id);
    }
}

/// Starts each planned action on its own worker thread (probe, source stat, and preflight may
/// block for up to the connect timeout; one hung destination must not delay the others).
fn dispatch_tick_actions(shared: &Arc<Mutex<DaemonCore>>, actions: Vec<DestinationTickAction>) {
    for action in actions {
        let dest_id = match &action {
            DestinationTickAction::StartBackup { destination_id, .. }
            | DestinationTickAction::StartMaintenance { destination_id, .. } => {
                destination_id.clone()
            }
        };
        let dispatch_guard = ScheduledDispatchGuard {
            shared: Arc::clone(shared),
            dest_id,
        };
        let shared_bg = Arc::clone(shared);
        thread::spawn(move || {
            let _dispatch_guard = dispatch_guard;
            match action {
                DestinationTickAction::StartBackup { backup_id, .. } => {
                    let _ = start_scheduled_backup_async(&shared_bg, backup_id.as_str());
                }
                DestinationTickAction::StartMaintenance {
                    destination_id,
                    run_prune,
                    run_check,
                } => {
                    let _ = run_scheduled_maintenance_async(
                        &shared_bg,
                        destination_id.as_str(),
                        run_prune,
                        run_check,
                    );
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
