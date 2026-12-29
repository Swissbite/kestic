// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Overall status and pending-reason aggregation shared between the daemon and tests.

use crate::model::{Backup, Run, RunStatus, Schedule};
use crate::run::history::BackupRuntimeState;
use crate::schedule::scheduler::{
    BackupScheduleEvaluation, DestinationMaintenanceNeed, SystemEnvironment, UnmetPrecondition,
    collect_pending_preconditions, evaluate_run_conditions,
};
use kestic_i18n::codes::{OverallStatusKind, PendingReasonCode};

/// Inputs for resolving the pending reason codes and unmet run conditions of a backup.
pub struct BackupPendingInput<'a> {
    pub backup: &'a Backup,
    pub runtime_state: &'a BackupRuntimeState,
    pub eval: &'a BackupScheduleEvaluation,
    pub source_available: bool,
    pub destination_available: bool,
    pub has_active_run: bool,
    pub last_run: Option<&'a Run>,
    pub has_error: bool,
    pub dest_busy: bool,
    pub is_queued: bool,
    pub system_env: &'a SystemEnvironment,
}

/// Pending reasons and unmet run conditions of one backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReasonsSummary {
    pub codes: Vec<PendingReasonCode>,
    pub retry_at_unix: Option<i64>,
    pub unmet_run_conditions: Vec<PendingReasonCode>,
}

/// Minimal per-backup summary fields needed to aggregate [`OverallStatusCounts`].
pub struct BackupStatusSummary<'a> {
    pub has_error: bool,
    pub is_overdue: bool,
    pub is_paused: bool,
    pub last_snapshot_missing: bool,
    pub pending_primary_code: Option<PendingReasonCode>,
    pub active_run: Option<&'a Run>,
    pub last_run: Option<&'a Run>,
    pub schedule: &'a Schedule,
}

/// Counts across all configured backups and destinations used to pick the overall status kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverallStatusCounts {
    pub failed_count: usize,
    pub overdue_count: usize,
    pub destination_problems: usize,
    pub warning_count: usize,
    pub running_count: usize,
    pub waiting_count: usize,
    pub global_paused: bool,
    pub any_paused: bool,
    pub all_paused: bool,
    pub has_interrupted: bool,
    pub has_cancelled: bool,
    pub has_never_run: bool,
    pub all_manual: bool,
}

/// Computes the pending reason codes, backoff retry timestamp, and currently unmet run
/// conditions of a backup.
pub fn resolve_backup_pending_summary(input: &BackupPendingInput<'_>) -> PendingReasonsSummary {
    let interrupted_recovery = !input.has_active_run
        && !input.eval.is_paused
        && !input.has_error
        && input.eval.due_slot.is_none()
        && input
            .last_run
            .is_some_and(|r| r.status() == RunStatus::Interrupted);

    let effective_unmet = if input.has_active_run || input.eval.is_paused || input.has_error {
        Vec::new()
    } else if !input.eval.unmet_preconditions.is_empty() {
        input.eval.unmet_preconditions.clone()
    } else if input.is_queued {
        vec![UnmetPrecondition::Queued]
    } else if interrupted_recovery {
        collect_pending_preconditions(
            input.source_available,
            input.destination_available,
            &input.backup.run_conditions,
            input.system_env,
            input.dest_busy,
            input.eval.in_backoff,
        )
    } else {
        Vec::new()
    };

    let codes = effective_unmet
        .iter()
        .map(PendingReasonCode::from)
        .collect();
    let retry_at_unix = effective_unmet
        .contains(&UnmetPrecondition::Backoff)
        .then(|| {
            input
                .runtime_state
                .backoff_until
                .map(time::OffsetDateTime::unix_timestamp)
        })
        .flatten();

    let unmet_run_conditions =
        evaluate_run_conditions(&input.backup.run_conditions, input.system_env)
            .iter()
            .map(PendingReasonCode::from)
            .collect();

    PendingReasonsSummary {
        codes,
        retry_at_unix,
        unmet_run_conditions,
    }
}

/// Why due maintenance work waits, using the backup pending-reason codes:
/// `destination_unreachable`, `on_battery`, `metered`, `queue`, `backoff`.
pub fn maintenance_pending_code(
    need: &DestinationMaintenanceNeed,
    reachable: bool,
    dest_busy: bool,
    system_env: &SystemEnvironment,
) -> Option<PendingReasonCode> {
    // An open `forget` alone is not due maintenance work.
    let any_work = need.prune_due || need.check_due;
    if !any_work || need.due_now {
        None
    } else if !reachable {
        Some(PendingReasonCode::DestinationUnreachable)
    } else if system_env.on_battery {
        Some(PendingReasonCode::OnBattery)
    } else if system_env.network_metered {
        Some(PendingReasonCode::Metered)
    } else if dest_busy {
        Some(PendingReasonCode::Queue)
    } else if need.in_backoff {
        Some(PendingReasonCode::Backoff)
    } else {
        None
    }
}

/// Aggregates counts over all backup summaries and headline destination problems.
pub fn collect_overall_counts<'a>(
    backups: &[BackupStatusSummary<'a>],
    running_count: usize,
    destination_problems: usize,
    global_paused: bool,
) -> OverallStatusCounts {
    OverallStatusCounts {
        failed_count: backups.iter().filter(|b| b.has_error).count(),
        overdue_count: backups.iter().filter(|b| b.is_overdue).count(),
        destination_problems,
        warning_count: backups
            .iter()
            .filter(|b| {
                b.last_snapshot_missing
                    || b.last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Warning)
            })
            .count(),
        running_count,
        waiting_count: backups
            .iter()
            .filter(|b| {
                b.pending_primary_code.is_some()
                    || (b.active_run.is_none()
                        && !b.is_paused
                        && !b.has_error
                        && b.last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Pending))
            })
            .count(),
        global_paused,
        any_paused: global_paused || backups.iter().any(|b| b.is_paused),
        all_paused: !backups.is_empty() && backups.iter().all(|b| b.is_paused),
        has_interrupted: backups.iter().any(|b| {
            b.last_run
                .as_ref()
                .is_some_and(|r| r.status() == RunStatus::Interrupted)
        }),
        has_cancelled: backups.iter().any(|b| {
            b.last_run
                .as_ref()
                .is_some_and(|r| r.status() == RunStatus::Cancelled)
        }),
        has_never_run: backups
            .iter()
            .any(|b| b.active_run.is_none() && b.last_run.is_none()),
        all_manual: !backups.is_empty()
            && backups
                .iter()
                .all(|b| matches!(b.schedule, Schedule::ManualOnly)),
    }
}

/// Selects the highest-priority [`OverallStatusKind`] according to the status precedence ladder.
/// Headline destination problems sit between `Overdue` and `Warning`/`Running` and map to
/// [`OverallStatusKind::Warning`].
pub fn select_worst_overall_kind(
    has_blocking: bool,
    no_backups: bool,
    counts: &OverallStatusCounts,
) -> OverallStatusKind {
    if has_blocking {
        OverallStatusKind::Blocked
    } else if counts.failed_count > 0 {
        OverallStatusKind::Error
    } else if counts.overdue_count > 0 {
        OverallStatusKind::Overdue
    } else if counts.destination_problems > 0 || counts.warning_count > 0 {
        OverallStatusKind::Warning
    } else if counts.running_count > 0 {
        OverallStatusKind::Running
    } else if counts.waiting_count > 0 {
        OverallStatusKind::Pending
    } else if counts.global_paused || counts.all_paused {
        OverallStatusKind::Paused
    } else if counts.has_interrupted {
        OverallStatusKind::Interrupted
    } else if counts.has_cancelled {
        OverallStatusKind::Cancelled
    } else if counts.has_never_run || no_backups {
        OverallStatusKind::NeverRun
    } else if counts.all_manual {
        OverallStatusKind::ManualOnly
    } else {
        OverallStatusKind::Ok
    }
}

#[cfg(test)]
mod tests;
