// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Status lines and messages of backups, destinations and runs.

use crate::backup::summary_texts::{
    format_last_success, format_pause_line, format_relative_time, format_slot_timestamp,
};
use crate::i18n::{format_percent, i18n, i18np, tr, tr_text};
use crate::overview::overall_text::localized_availability_reason;
use crate::time_texts::{format_exact_time, format_exact_unix};
use crate::ui_texts::GuiText;
use kestic_core::manual_hint::manual_only_unsaved_days;
use kestic_core::model::{Run, RunKind, RunStatus, Schedule};
use kestic_daemon::dbus_api::{
    ActiveRunProgressDto, BackupAvailabilityDto, BackupSummaryDto, DestinationSummaryDto,
    OverallStatusKind, StartAllResultDto,
};
use kestic_i18n::codes::{
    BlockedReason, ErrorKind, InterruptionReason, PendingReasonCode, RunProgressPhase,
};
use kestic_i18n::messages::{
    completed_message, error_count_message, not_backed_up_message, restored_message,
    unmet_conditions_message,
};
use time::OffsetDateTime;

/// Waiting reason in the GUI locale from the daemon's reason code; the backoff reason uses
/// `retry_at_unix` (`pending_retry_at_unix`).
pub(crate) fn pending_reason_line(
    code: PendingReasonCode,
    retry_at_unix: Option<i64>,
    now: OffsetDateTime,
) -> String {
    tr(&code.waiting_message(&format_slot_timestamp(retry_at_unix, now)))
}

/// Cause of the last run's error/warning of `summary` in the GUI locale (`error_kind`).
pub(crate) fn localized_last_error(summary: &BackupSummaryDto) -> String {
    let is_warning = summary
        .last_run
        .as_ref()
        .is_some_and(|r| r.status() == RunStatus::Warning);
    match summary.error_kind {
        Some(kind) => tr(&kind.message(summary.error_exit_code, is_warning)),
        None if is_warning => String::new(),
        None => i18n("Backup failed").to_string(),
    }
}

/// Unmet run conditions of `summary` as «Condition not met: …» in the GUI locale.
pub(crate) fn localized_unmet_conditions(summary: &BackupSummaryDto) -> Option<String> {
    if summary.unmet_run_conditions.is_empty() {
        return None;
    }
    let allowed = &summary.backup.run_conditions.allowed_networks;
    let parts: Vec<String> = summary
        .unmet_run_conditions
        .iter()
        .map(|code| tr(&code.condition_message(summary.battery_percent, allowed)))
        .collect();
    Some(tr(&unmet_conditions_message(&parts.join(", "))))
}

/// Status line of a backup whose source or destination is unavailable.
///
/// A manual-only backup is never due, so it never waits (glossary «wartet»): it shows the
/// availability only, e.g. «Manual only · Destination unreachable».
fn unavailable_status(
    schedule: &Schedule,
    availability: &BackupAvailabilityDto,
) -> (String, String, String) {
    if matches!(schedule, Schedule::ManualOnly) {
        let text = GuiText::TwoParts.with_args(&[
            &GuiText::ManualOnly.text(),
            &localized_availability_reason(availability),
        ]);
        return (text, "state-information".to_string(), "text".to_string());
    }
    if matches!(schedule, Schedule::OnConnect { .. }) {
        let text = GuiText::TwoParts.with_args(&[
            &GuiText::WhenDriveConnected.text(),
            &localized_availability_reason(availability),
        ]);
        return (text, "state-information".to_string(), "text".to_string());
    }
    let reason_line = tr(&BlockedReason::waiting_message(
        availability.blocked_reason,
        availability.source_status,
    ));
    (reason_line, "chronometer".to_string(), "text".to_string())
}

/// Status line of a backup whose last run was interrupted, translated in the GUI locale from the
/// persisted [`InterruptionReason`] code (`None` falls back to neutral «Interrupted»).
pub(crate) fn interrupted_status_text(reason: Option<InterruptionReason>) -> String {
    reason.map_or_else(|| GuiText::Interrupted.text(), |r| tr(&r.message()))
}

/// Localized error text for a failed snapshot listing (`error_kind` + optional raw `error_detail`).
pub(crate) fn listing_error_text(
    error_kind: Option<ErrorKind>,
    error_detail: Option<&str>,
) -> Option<String> {
    match error_kind? {
        ErrorKind::Unknown => Some(error_detail.unwrap_or_default().to_string()),
        kind => Some(tr(&kind.message(None, false))),
    }
}

/// Whether a disconnected removable destination's `has_problem` flag is caused by a connection
/// / UUID-mismatch problem rather than an unrelated maintenance/lock/password state.
fn is_removable_connection_problem(dest: &DestinationSummaryDto) -> bool {
    if !dest.has_problem {
        return false;
    }
    let maint_failed = dest
        .last_maintenance_run
        .as_ref()
        .is_some_and(|r| r.status() == RunStatus::Error);
    !dest.password_rejected && !dest.has_stale_lock && !maint_failed
}

/// Calm unplugged status for a backup targeting a disconnected removable drive (without
/// a connection/UUID-mismatch problem), returning the N-day reminder only once
/// `unplugged_reminder_days` is reached.
fn calm_unplugged_backup_status(
    summary: &BackupSummaryDto,
    dest: &DestinationSummaryDto,
    now: OffsetDateTime,
) -> Option<(String, String, String)> {
    if !dest.destination.is_removable_or_legacy_media()
        || dest.availability.reachable
        || is_removable_connection_problem(dest)
    {
        return None;
    }
    let threshold = kestic_core::removable::effective_unplugged_reminder_days(
        summary.backup.unplugged_reminder_days,
    );
    let last_connected = dest
        .last_connected_at_unix
        .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok());
    if let Some(days) = kestic_core::removable::unplugged_reminder_due(
        &summary.backup.schedule,
        summary.is_paused,
        true,
        dest.availability.reachable,
        last_connected,
        threshold,
        now,
    ) {
        let text = i18np(
            "Drive not plugged in for %1 day",
            "Drive not plugged in for %1 days",
            days,
            &[],
        );
        return Some((
            text,
            "drive-removable-media".to_string(),
            "text".to_string(),
        ));
    }
    let text = if matches!(summary.backup.schedule, Schedule::ManualOnly) {
        GuiText::TwoParts.with_args(&[
            &GuiText::ManualOnly.text(),
            &GuiText::DriveNotPluggedIn.text(),
        ])
    } else {
        GuiText::DriveNotPluggedIn.text()
    };
    Some((
        text,
        "drive-removable-media".to_string(),
        "text".to_string(),
    ))
}

fn format_last_run_status(
    summary: &BackupSummaryDto,
    run: &Run,
    now: OffsetDateTime,
) -> (String, String, String) {
    match run.status() {
        RunStatus::Error => {
            let cause = localized_last_error(summary);
            let text = i18n("Failed: %1").subs(&[&cause]);
            (text, "state-error".to_string(), "negative".to_string())
        }
        RunStatus::Warning => {
            let count = summary.unreadable_files.len();
            let text = if count > 0 {
                unreadable_files_text(count)
            } else if summary.error_kind == Some(ErrorKind::AppendOnly) {
                tr(&ErrorKind::AppendOnly.message(None, false))
            } else if summary.pending_forget {
                tr(&ErrorKind::RetentionPending.message(None, false))
            } else {
                tr(&ErrorKind::Unknown.message(None, true))
            };
            (text, "state-warning".to_string(), "neutral".to_string())
        }
        RunStatus::Ok => {
            let rel =
                format_relative_time(run.finished_at().unwrap_or_else(|| run.started_at()), now);
            let text = i18n("Backed up · %1").subs(&[&rel]);
            (text, "state-ok".to_string(), "positive".to_string())
        }
        RunStatus::Cancelled => (
            i18n("Cancelled").to_string(),
            "process-stop".to_string(),
            "text".to_string(),
        ),
        RunStatus::Interrupted => (
            interrupted_status_text(run.interruption_reason()),
            "state-offline".to_string(),
            "text".to_string(),
        ),
        RunStatus::Pending => (
            i18n("Waiting").to_string(),
            "chronometer".to_string(),
            "text".to_string(),
        ),
        RunStatus::Running => (
            i18n("Backing up · %1").subs(&[&format_percent(0)]),
            "state-sync".to_string(),
            "highlight".to_string(),
        ),
    }
}

/// Status line, icon and colour of a backup card; `manual_only_hint_days` is the setting
/// «Manual only: hint after».
#[cfg(test)]
pub(crate) fn format_backup_status(
    summary: &BackupSummaryDto,
    active_progress: Option<&ActiveRunProgressDto>,
    now: OffsetDateTime,
    manual_only_hint_days: u32,
) -> (String, String, String) {
    format_backup_status_with_destination(
        summary,
        active_progress,
        None,
        now,
        manual_only_hint_days,
    )
}

fn active_backup_status(
    active_progress: Option<&ActiveRunProgressDto>,
) -> (String, String, String) {
    let base = match active_progress {
        Some(p) if p.phase == RunProgressPhase::ScanFinished => {
            let pct = kestic_i18n::messages::rounded_percent(p.percent_done);
            i18n("Backing up · %1").subs(&[&format_percent(pct)])
        }
        _ => i18n("Backing up · looking through files").to_string(),
    };
    let text = match active_progress.map_or(0, |p| p.errors) {
        0 => base,
        errors => GuiText::TwoParts.with_args(&[&base, &tr(&error_count_message(errors))]),
    };
    (text, "state-sync".to_string(), "highlight".to_string())
}

/// Status line, icon and colour of a backup card, taking optional destination metadata into
/// account for calm unplugged status and N-day unplugged reminders.
pub(crate) fn format_backup_status_with_destination(
    summary: &BackupSummaryDto,
    active_progress: Option<&ActiveRunProgressDto>,
    destination: Option<&DestinationSummaryDto>,
    now: OffsetDateTime,
    manual_only_hint_days: u32,
) -> (String, String, String) {
    if summary.active_run.is_some() {
        return active_backup_status(active_progress);
    }

    if summary.has_error
        && let Some(run) = &summary.last_run
        && run.status() == RunStatus::Error
    {
        let cause = localized_last_error(summary);
        let text = i18n("Failed: %1").subs(&[&cause]);
        return (text, "state-error".to_string(), "negative".to_string());
    }

    // A missing snapshot makes the backup due anyway; its own line replaces «Overdue».
    if summary.is_overdue && !summary.last_snapshot_missing {
        let overdue = if summary.missed_slots_count > 0 {
            i18n("Overdue (%1 missed)").subs(&[&summary.missed_slots_count.to_string()])
        } else {
            i18n("Overdue").to_string()
        };
        let last_success = format_last_success(summary.last_success_at_unix, now);
        let text = GuiText::TwoParts.with_args(&[&overdue, &last_success]);
        return (text, "alarm-symbolic".to_string(), "negative".to_string());
    }

    if summary.is_paused {
        return (
            format_pause_line(summary.paused_since_unix, summary.paused_until_unix, now),
            "state-pause".to_string(),
            "text".to_string(),
        );
    }

    if let Some(code) = summary.pending_primary_code {
        if code == PendingReasonCode::DestinationUnreachable
            && let Some(dest) = destination
        {
            if let Some(calm) = calm_unplugged_backup_status(summary, dest, now) {
                return calm;
            }
            if dest.destination.is_removable_or_legacy_media()
                && is_removable_connection_problem(dest)
            {
                return (
                    localized_availability_reason(&summary.availability),
                    "state-error".to_string(),
                    "negative".to_string(),
                );
            }
        }
        return (
            pending_reason_line(code, summary.pending_retry_at_unix, now),
            "chronometer".to_string(),
            "text".to_string(),
        );
    }

    if !summary.availability.available {
        if summary.availability.blocked_reason
            == Some(kestic_i18n::codes::BlockedReason::DestinationUnreachable)
            && let Some(dest) = destination
        {
            if let Some(calm) = calm_unplugged_backup_status(summary, dest, now) {
                return calm;
            }
            if dest.destination.is_removable_or_legacy_media()
                && is_removable_connection_problem(dest)
            {
                return (
                    localized_availability_reason(&summary.availability),
                    "state-error".to_string(),
                    "negative".to_string(),
                );
            }
        }
        return unavailable_status(&summary.backup.schedule, &summary.availability);
    }

    // The history says «backed up», but the snapshot is gone from the destination; the time is
    // that of the newest snapshot still there, and there is none when no snapshot is left.
    if summary.last_snapshot_missing {
        let missing = i18n(
            "Latest snapshot missing from the destination. The destination was changed outside Kestic. Kestic backs up again on the next run.",
        )
        .to_string();
        let newest = summary
            .last_success_at_unix
            .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok());
        let text = newest.map_or_else(
            || missing.clone(),
            |t| {
                let newest = i18n("Newest snapshot in the destination: %1")
                    .subs(&[&format_relative_time(t, now)]);
                GuiText::TwoParts.with_args(&[&missing, &newest])
            },
        );
        return (text, "state-warning".to_string(), "neutral".to_string());
    }

    let last_success = summary
        .last_success_at_unix
        .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok());
    if let Some(days) = manual_only_unsaved_days(
        &summary.backup.schedule,
        last_success,
        now,
        manual_only_hint_days,
    ) {
        let text = i18np(
            "Not backed up for %1 day",
            "Not backed up for %1 days",
            days,
            &[],
        );
        return (text, "state-information".to_string(), "text".to_string());
    }

    if let Some(run) = &summary.last_run {
        return format_last_run_status(summary, run, now);
    }

    (
        tr(&not_backed_up_message()),
        "state-information".to_string(),
        "text".to_string(),
    )
}

/// The exact time behind the relative part of a backup's status line, for its tooltip:
/// the end of the last run for «Backed up · 2 hours ago», the last success when overdue or when
/// the last snapshot is missing, else empty. `status_icon` is the icon [`format_backup_status`] returned with the line.
pub(crate) fn backup_status_tooltip(summary: &BackupSummaryDto, status_icon: &str) -> String {
    if summary.last_snapshot_missing {
        return format_exact_unix(summary.last_success_at_unix);
    }
    match status_icon {
        "state-ok" => summary.last_run.as_ref().map_or_else(String::new, |run| {
            format_exact_time(run.finished_at().unwrap_or_else(|| run.started_at()))
        }),
        "alarm-symbolic" => format_exact_unix(summary.last_success_at_unix),
        _ => String::new(),
    }
}

pub(crate) fn format_destination_status(
    summary: &DestinationSummaryDto,
    now: OffsetDateTime,
) -> (String, String, &'static str) {
    if summary.password_rejected {
        return (
            tr(&ErrorKind::WrongPassword.message(None, false)),
            "state-error".to_string(),
            "negative",
        );
    }
    if summary.has_stale_lock {
        return (
            i18n("Lock from an interrupted run").to_string(),
            "object-locked".to_string(),
            "neutral",
        );
    }
    if !summary.availability.reachable {
        if summary.destination.is_removable_or_legacy_media()
            && !is_removable_connection_problem(summary)
        {
            let unplugged = GuiText::DriveNotPluggedIn.text();
            let text = if summary.destination.read_only {
                i18n("Read-only · %1").subs(&[&unplugged])
            } else {
                unplugged
            };
            return (text, "drive-removable-media".to_string(), "text");
        }
        let unreachable = tr(&ErrorKind::DestinationUnreachable.message(None, false));
        let text = if summary.destination.read_only {
            i18n("Read-only · %1").subs(&[&unreachable])
        } else {
            unreachable
        };
        return (text, "network-disconnect".to_string(), "negative");
    }
    let checked =
        OffsetDateTime::from_unix_timestamp(summary.availability.checked_at_unix).unwrap_or(now);
    let rel = format_relative_time(checked, now);
    let text = if summary.destination.read_only {
        i18n("Read-only · last checked %1").subs(&[&rel])
    } else {
        i18n("Reachable · last checked %1").subs(&[&rel])
    };
    (text, "network-connect".to_string(), "positive")
}

pub(crate) fn format_overall_visual(kind: OverallStatusKind) -> (&'static str, &'static str) {
    match kind {
        OverallStatusKind::Blocked | OverallStatusKind::Error => ("state-error", "negative"),
        OverallStatusKind::Overdue => ("alarm-symbolic", "negative"),
        OverallStatusKind::Warning => ("state-warning", "neutral"),
        OverallStatusKind::Running => ("state-sync", "highlight"),
        OverallStatusKind::Paused => ("state-pause", "text"),
        OverallStatusKind::Pending => ("chronometer", "text"),
        OverallStatusKind::Interrupted => ("state-offline", "text"),
        OverallStatusKind::Cancelled => ("process-stop", "text"),
        OverallStatusKind::NeverRun | OverallStatusKind::ManualOnly => {
            ("state-information", "text")
        }
        OverallStatusKind::Ok => ("state-ok", "positive"),
    }
}

/// Warning of a run that could not read `count` files: what is in the snapshot, and what is not.
pub(crate) fn unreadable_files_text(count: usize) -> String {
    i18np(
        "Backed up – except %1 file that Kestic could not read.",
        "Backed up – except %1 files that Kestic could not read.",
        count,
        &[],
    )
}

pub(crate) fn format_run_status(
    kind: &RunKind,
    status: RunStatus,
) -> (String, &'static str, &'static str) {
    match status {
        // A maintenance run (`forget`/`prune`/`check`) backs nothing up.
        RunStatus::Ok if matches!(kind, RunKind::Maintenance) => {
            (tr(&completed_message()), "state-ok", "positive")
        }
        RunStatus::Ok if matches!(kind, RunKind::Meta { .. }) => {
            (i18n("Saved").to_string(), "state-ok", "positive")
        }
        RunStatus::Ok if matches!(kind, RunKind::Restore { .. }) => {
            (tr(&restored_message()), "state-ok", "positive")
        }
        RunStatus::Ok => (i18n("Backed up").to_string(), "state-ok", "positive"),
        RunStatus::Warning => (GuiText::Warning.text(), "state-warning", "neutral"),
        RunStatus::Error => (i18n("Failed").to_string(), "state-error", "negative"),
        RunStatus::Running => (i18n("Running").to_string(), "state-sync", "highlight"),
        RunStatus::Pending => (i18n("Waiting").to_string(), "chronometer", "text"),
        RunStatus::Cancelled => (i18n("Cancelled").to_string(), "process-stop", "text"),
        RunStatus::Interrupted => (GuiText::Interrupted.text(), "state-offline", "text"),
    }
}

/// Title of a run in the history; a backup that no longer exists is named as deleted, never
/// by its internal ID.
pub(crate) fn format_run_kind_name(
    run: &Run,
    backup_name: Option<&str>,
    dest_name: &str,
) -> String {
    match run.kind() {
        RunKind::Backup { .. } => {
            backup_name.map_or_else(|| GuiText::DeletedBackup.text(), ToOwned::to_owned)
        }
        RunKind::Maintenance => i18n("Maintenance %1").subs(&[dest_name]),
        RunKind::Restore { .. } => i18n("Restore %1").subs(&[backup_name.unwrap_or(dest_name)]),
        RunKind::Meta { backup_id } => {
            if backup_id.is_some() {
                if run.status() == RunStatus::Ok {
                    i18n("Backup description saved").to_string()
                } else {
                    i18n("Backup description").to_string()
                }
            } else {
                i18n("Metadata %1").subs(&[dest_name])
            }
        }
    }
}

pub(crate) fn localized_manual_block_message(backup_name: &str, reason: BlockedReason) -> String {
    tr(&reason.manual_block_message(backup_name))
}

pub(crate) fn localized_condition_override_message(
    backup_name: &str,
    unmet_text: Option<&str>,
) -> String {
    if let Some(detail) = unmet_text.filter(|s| !s.trim().is_empty()) {
        i18n("Run conditions for ‘%1’ are currently not met (%2). Start backup anyway?")
            .subs(&[backup_name, detail])
    } else {
        i18n("Run conditions for ‘%1’ are currently not met. Start backup anyway?")
            .subs(&[backup_name])
    }
}

/// Localized reason for a skipped backup of «Back Up All Now».
fn localized_skip_reason(skipped: &kestic_daemon::dbus_api::SkippedBackupDto) -> String {
    tr_text(
        &skipped
            .reason
            .text(skipped.error_kind, skipped.error_detail.as_deref()),
    )
}

pub(crate) fn localized_start_all_summary(res: &StartAllResultDto) -> Option<String> {
    let queued = res.queued_backup_ids.len();
    let skipped = res.skipped.len();
    if queued == 0 && skipped == 0 {
        return None;
    }
    let details: Vec<String> = res
        .skipped
        .iter()
        .map(|s| {
            format!(
                "{} ({}; {})",
                s.backup_name,
                localized_skip_reason(s),
                tr(&s.reason.fix_message(s.error_kind))
            )
        })
        .collect();
    let details = details.join(", ");
    if skipped == 0 {
        return Some(i18np(
            "%1 backup waits for the current run on its destination",
            "%1 backups wait for the current run on their destination",
            queued,
            &[],
        ));
    }
    let skipped_text = i18np(
        "%1 backup skipped: %2",
        "%1 backups skipped: %2",
        skipped,
        &[&details],
    );
    if queued == 0 {
        return Some(skipped_text);
    }
    Some(i18np(
        "%1 backup queued, %2",
        "%1 backups queued, %2",
        queued,
        &[&skipped_text],
    ))
}

#[cfg(test)]
mod tests;
