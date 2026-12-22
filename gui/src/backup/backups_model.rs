// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX-Qt `BackupsModel` implementation (`QAbstractListModel` for configured backups).

use crate::backup::dto_builders::{backup_exclude_file_path_str, json_or};
use crate::backup::summary_texts::{
    format_bytes, format_conditions_summary, format_duration_ms, format_exclude_summary,
    format_next_scheduled_line, format_pause_line, format_retention_summary,
    format_schedule_summary, format_source_kind_label,
};
use crate::i18n::{format_percent, i18n, i18np};
use crate::models::qobject;
use crate::overview::overall_text::localized_availability_reason;
use crate::shared::rows::{id_at, row_map, row_of};
use crate::state_cache::shared_state;
use crate::status_texts::{
    backup_status_tooltip, format_backup_status_with_destination, localized_last_error,
    pending_reason_line,
};
use crate::time_texts::{daemon_now, format_exact_unix};
use crate::ui_texts::GuiText;
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use kestic_core::model::{RetentionPreset, Run, RunStatus, SourceKind};
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{
    ActiveRunProgressDto, BackupSummaryDto, DestinationSummaryDto, RunProgressPhase,
};
use kestic_i18n::codes::{BlockedReason, PendingReasonCode};
use time::OffsetDateTime;

model_row!(BackupRow {
    backup_id: String => "backupId",
    name: String => "name",
    source_path: String => "sourcePath",
    source_kind: String => "sourceKind",
    destination_id: String => "destinationId",
    destination_name: String => "destinationName",
    status_text: String => "statusText",
    status_icon: String => "statusIcon",
    status_color_kind: String => "statusColorKind",
    last_run_summary: String => "lastRunSummary",
    last_run_id: String => "lastRunId",
    availability_reason: String => "availabilityReason",
    available: bool => "available",
    destination_available: bool => "destinationAvailable",
    has_error: bool => "hasError",
    is_overdue: bool => "isOverdue",
    is_running: bool => "isRunning",
    active_run_id: String => "activeRunId",
    active_percent: f64 => "activePercent",
    active_progress_text: String => "activeProgressText",
    // restic is still finding files: bar without end point, no percentage.
    active_scanning: bool => "activeScanning",
    error_summary: String => "errorSummary",
    error_kind: String => "errorKind",
    error_action: String => "errorAction",
    schedule_summary: String => "scheduleSummary",
    retention_summary: String => "retentionSummary",
    conditions_summary: String => "conditionsSummary",
    excludes_json: String => "excludesJson",
    exclude_summary: String => "excludeSummary",
    exclude_file_path: String => "excludeFilePath",
    exclude_lint_json: String => "excludeLintJson",
    retention_json: String => "retentionJson",
    retention_preset_name: String => "retentionPreset",
    source_kind_label: String => "sourceKindLabel",
    pending_forget: bool => "pendingForget",
    nested_warnings_json: String => "nestedWarningsJson",
    schedule_json: String => "scheduleJson",
    conditions_json: String => "conditionsJson",
    next_scheduled_at_text: String => "nextScheduledAtText",
    next_scheduled_at_tooltip: String => "nextScheduledAtTooltip",
    status_tooltip: String => "statusTooltip",
    is_paused: bool => "isPaused",
    paused_line: String => "pausedLine",
    meta_pending: bool => "metaPending",
    pending_primary_code: String => "pendingPrimaryCode",
    pending_primary_reason: String => "pendingPrimaryReason",
    pending_reasons_text: String => "pendingReasonsText",
    overdue_threshold: i32 => "overdueThreshold",
    unplugged_reminder_days: i32 => "unpluggedReminderDays",
    destination_is_removable: bool => "destinationIsRemovable",
    destination_busy: bool => "destinationBusy",
    last_run_ok: bool => "lastRunOk",
});

#[derive(Default)]
pub struct BackupsModelRust {
    rows: Vec<BackupRow>,
}

/// Line below the progress bar: the amount looked through while restic still finds files,
/// afterwards percentage, amount and, when restic knows it, the time left.
fn format_active_progress_text(active_progress: Option<&ActiveRunProgressDto>) -> String {
    let Some(p) = active_progress else {
        return String::new();
    };
    let done_str = format_bytes(p.bytes_done);
    if p.phase == RunProgressPhase::Scanning {
        let files = usize::try_from(p.files_done).unwrap_or(usize::MAX);
        return i18np(
            "%2 · %1 file so far",
            "%2 · %1 files so far",
            files,
            &[&done_str],
        );
    }
    let pct = format_percent(kestic_i18n::messages::rounded_percent(p.percent_done));
    let total_str = format_bytes(p.total_bytes);
    if p.total_bytes == 0 {
        return pct;
    }
    if p.seconds_remaining > 0 {
        let left = format_duration_ms(p.seconds_remaining.saturating_mul(1000));
        return i18n("%1 · %2 of %3 · about %4 left").subs(&[&pct, &done_str, &total_str, &left]);
    }
    i18n("%1 · %2 of %3").subs(&[&pct, &done_str, &total_str])
}

fn format_last_run_summary(last_run: Option<&Run>) -> String {
    let Some(run) = last_run else {
        return GuiText::NoRunsYet.text();
    };
    let dur = run
        .duration_ms()
        .map_or_else(|| String::from("–"), format_duration_ms);
    let added = run
        .stats()
        .map_or_else(|| String::from("0 B"), |s| format_bytes(s.data_added));
    i18n("%1 · %2 new").subs(&[&dur, &added])
}

fn backup_availability_reason(
    b: &BackupSummaryDto,
    destination: Option<&DestinationSummaryDto>,
) -> (String, bool) {
    let calm_unplugged = destination.is_some_and(|d| {
        let maint_failed = d
            .last_maintenance_run
            .as_ref()
            .is_some_and(|r| r.status() == RunStatus::Error);
        let conn_problem =
            d.has_problem && !d.password_rejected && !d.has_stale_lock && !maint_failed;
        d.destination.is_removable_or_legacy_media() && !d.availability.reachable && !conn_problem
    });
    let reason = if calm_unplugged
        && b.availability.blocked_reason == Some(BlockedReason::DestinationUnreachable)
    {
        GuiText::DriveNotPluggedIn.text()
    } else {
        localized_availability_reason(&b.availability)
    };
    (reason, calm_unplugged)
}

fn pending_reasons_for_row(
    b: &BackupSummaryDto,
    calm_unplugged: bool,
    now: OffsetDateTime,
) -> String {
    let drop_unreachable =
        calm_unplugged && b.pending_primary_code == Some(PendingReasonCode::DestinationUnreachable);
    b.pending_reason_codes
        .iter()
        .filter(|code| !(drop_unreachable && **code == PendingReasonCode::DestinationUnreachable))
        .map(|code| pending_reason_line(*code, b.pending_retry_at_unix, now))
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_backup_row(
    b: &BackupSummaryDto,
    active_progress: Option<&ActiveRunProgressDto>,
    destination: Option<&DestinationSummaryDto>,
    now: OffsetDateTime,
    manual_only_hint_days: u32,
    daemon_reachable: bool,
) -> BackupRow {
    let destination_kind = destination.map(|d| &d.destination.kind);
    let live_progress = if daemon_reachable {
        active_progress
    } else {
        None
    };
    let effective_summary;
    let status_summary = if daemon_reachable {
        b
    } else {
        let mut s = b.clone();
        s.active_run = None;
        if s.last_run
            .as_ref()
            .is_some_and(|r| r.status() == RunStatus::Running)
        {
            s.last_run = None;
        }
        effective_summary = s;
        &effective_summary
    };
    let (status_text, status_icon, status_color_kind) = format_backup_status_with_destination(
        status_summary,
        live_progress,
        destination,
        now,
        manual_only_hint_days,
    );
    let status_tooltip =
        if status_icon == "state-sync" && live_progress.is_some_and(|p| p.errors > 0) {
            // Narrow list rows elide the trailing error count on the right; keep the full line in
            // the tooltip so it remains reachable.
            status_text.clone()
        } else {
            backup_status_tooltip(status_summary, &status_icon)
        };
    let is_running = daemon_reachable && b.active_run.is_some();
    let active_run_id = if is_running {
        b.active_run
            .as_ref()
            .map_or_default(|r| r.id().as_str().to_string())
    } else {
        String::new()
    };
    let active_percent = live_progress.map_or(0.0, |p| p.percent_done.clamp(0.0, 100.0));
    let active_progress_text = format_active_progress_text(live_progress);
    let active_scanning = live_progress.is_some_and(|p| p.phase == RunProgressPhase::Scanning);
    let last_run_summary = format_last_run_summary(status_summary.last_run.as_ref());

    let source_kind = match b.backup.source.kind {
        SourceKind::Drive => "drive",
        SourceKind::Folder => "folder",
    }
    .to_string();
    let retention_preset_name = match b.backup.retention.preset() {
        RetentionPreset::Standard => "standard",
        RetentionPreset::Economical => "economical",
        RetentionPreset::Long => "long",
        RetentionPreset::Custom => "custom",
    }
    .to_string();
    let paused_line = if b.is_paused {
        format_pause_line(b.paused_since_unix, b.paused_until_unix, now)
    } else {
        String::new()
    };

    let destination_is_removable =
        destination.is_some_and(|d| d.destination.is_removable_or_legacy_media());
    let destination_busy = daemon_reachable && destination.is_some_and(|d| d.busy);
    let last_run_ok = status_summary
        .last_run
        .as_ref()
        .is_some_and(|r| r.status() == RunStatus::Ok);
    let (availability_reason, calm_unplugged) = backup_availability_reason(b, destination);
    let pending_reasons_text = pending_reasons_for_row(b, calm_unplugged, now);

    BackupRow {
        backup_id: b.backup.id.as_str().to_string(),
        name: b.backup.name.clone(),
        source_path: b.backup.source.path.to_string_lossy().into_owned(),
        source_kind,
        destination_id: b.backup.destination_id.as_str().to_string(),
        destination_name: b.destination_name.clone(),
        status_text,
        status_icon,
        status_color_kind,
        last_run_summary,
        last_run_id: status_summary
            .last_run
            .as_ref()
            .filter(|r| r.status() != RunStatus::Pending || r.duration_ms().is_some())
            .map_or_default(|r| r.id().as_str().to_string()),
        availability_reason,
        available: b.availability.available,
        destination_available: b.availability.destination_available,
        has_error: b.has_error,
        is_overdue: b.is_overdue,
        is_running,
        active_run_id,
        active_percent,
        active_progress_text,
        active_scanning,
        error_summary: if b.error_kind.is_some() {
            localized_last_error(b)
        } else {
            String::new()
        },
        error_kind: b.error_kind.map_or_default(|k| k.as_str().to_string()),
        error_action: b.error_action.map_or_default(|a| a.as_str().to_string()),
        schedule_summary: format_schedule_summary(&b.backup.schedule),
        retention_summary: format_retention_summary(&b.backup.retention),
        conditions_summary: format_conditions_summary(&b.backup.run_conditions, destination_kind),
        excludes_json: json_or(&b.backup.excludes, "{}"),
        exclude_summary: format_exclude_summary(&b.backup.excludes),
        exclude_file_path: backup_exclude_file_path_str(&b.backup.id),
        exclude_lint_json: json_or(&b.exclude_lint_warnings, "[]"),
        retention_json: json_or(&b.backup.retention, "{}"),
        retention_preset_name,
        source_kind_label: format_source_kind_label(&b.backup.source),
        pending_forget: b.pending_forget,
        nested_warnings_json: json_or(&b.nested_warnings, "[]"),
        schedule_json: json_or(&b.backup.schedule, "{}"),
        conditions_json: json_or(&b.backup.run_conditions, "{}"),
        next_scheduled_at_text: format_next_scheduled_line(
            b.next_scheduled_at_unix,
            &b.backup.schedule,
            now,
        ),
        next_scheduled_at_tooltip: format_exact_unix(b.next_scheduled_at_unix),
        status_tooltip,
        is_paused: b.is_paused,
        paused_line,
        meta_pending: b.meta_pending,
        pending_primary_code: b
            .pending_primary_code
            .map_or_default(|code| code.as_str().to_string()),
        pending_primary_reason: b
            .pending_primary_code
            .map_or_default(|code| pending_reason_line(code, b.pending_retry_at_unix, now)),
        pending_reasons_text,
        overdue_threshold: b
            .backup
            .overdue_threshold
            .map_or(0, |v| i32::try_from(v).unwrap_or(99)),
        unplugged_reminder_days: b
            .backup
            .unplugged_reminder_days
            .map_or(0, |v| i32::try_from(v).unwrap_or(365)),
        destination_is_removable,
        destination_busy,
        last_run_ok,
    }
}

impl BackupsModelRust {
    fn compute_rows(&self) -> Vec<BackupRow> {
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = &guard.state else {
            return Vec::new();
        };
        let now = daemon_now(state);
        state
            .backups
            .iter()
            .map(|b| {
                let active_progress = b
                    .active_run
                    .as_ref()
                    .and_then(|r| guard.active_progress.get(r.id().as_str()));
                let destination = state
                    .destinations
                    .iter()
                    .find(|d| d.destination.id == b.backup.destination_id);
                build_backup_row(
                    b,
                    active_progress,
                    destination,
                    now,
                    state.config.manual_only_hint_days,
                    guard.daemon_reachable,
                )
            })
            .collect()
    }
}

list_model!(
    BackupsModel,
    BackupRow,
    same: |a, b| a.backup_id == b.backup_id,
    begin_reset: begin_reset_backups,
    end_reset: end_reset_backups,
    index: index_backups,
    changed: data_changed_backups,
);

impl qobject::BackupsModel {
    /// Row of the backup `backup_id`, or -1 if unknown.
    pub(crate) fn row_of(&self, backup_id: &QString) -> i32 {
        let backup_id = backup_id.to_string();
        row_of(&self.rows, |row| row.backup_id == backup_id)
    }

    /// Id of the backup in `row`, empty if there is no such row.
    pub(crate) fn id_at(&self, row: i32) -> QString {
        id_at(&self.rows, row, |row| &row.backup_id)
    }

    /// All roles of the backup `backup_id` as a QML object, or an invalid value if unknown.
    pub(crate) fn row_map(&self, backup_id: &QString) -> QVariant {
        let backup_id = backup_id.to_string();
        row_map(self.rows.iter().find(|row| row.backup_id == backup_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::clock::FakeClock;
    use kestic_core::model::{Backup, Destination, DestinationKind, PendingReason, Source};
    use time::macros::datetime;

    #[test]
    fn issue_376_1_backup_row_exposes_meta_pending() {
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: "/srv/nas".into(),
            },
        )
        .expect("dest");
        let backup = Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("b");
        let make_dto = |meta_pending: bool| -> BackupSummaryDto {
            serde_json::from_value(serde_json::json!({
                "backup": backup,
                "revision": "r1",
                "destination_name": "NAS",
                "last_run": null,
                "active_run": null,
                "availability": {
                    "backup_id": backup.id.as_str(),
                    "source_available": true,
                    "destination_available": true,
                    "available": true,
                    "blocked_reason": null,
                    "source_status": null
                },
                "is_overdue": false,
                "next_scheduled_at_unix": null,
                "last_success_at_unix": null,
                "has_error": false,
                "error_kind": null,
                "error_detail": null,
                "error_exit_code": null,
                "error_action": null,
                "pending_forget": false,
                "nested_warnings": [],
                "exclude_lint_warnings": [],
                "is_paused": false,
                "paused_since_unix": null,
                "paused_until_unix": null,
                "pending_primary_code": null,
                "pending_reason_codes": [],
                "pending_retry_at_unix": null,
                "snapshot_missing": false,
                "unreadable_files": [],
                "meta_pending": meta_pending
            }))
            .expect("dto")
        };

        let now = datetime!(2026-12-01 12:00:00 UTC);
        let row_pending = build_backup_row(&make_dto(true), None, None, now, 7, true);
        assert!(row_pending.meta_pending, "(a) meta_pending=true propagates");

        let row_synced = build_backup_row(&make_dto(false), None, None, now, 7, true);
        assert!(
            !row_synced.meta_pending,
            "(a) meta_pending=false propagates"
        );
    }

    #[test]
    fn issue_556_backup_row_exposes_last_run_id() {
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: "/srv/nas".into(),
            },
        )
        .expect("dest");
        let backup = Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("b");
        let clock = FakeClock::new(datetime!(2026-12-01 11:00:00 UTC));
        let run = Run::new_backup(&clock, &backup).expect("run");
        let expected_run_id = run.id().as_str().to_string();
        let pending_run =
            Run::new_pending_backup(&clock, &backup, PendingReason::DestinationUnreachable)
                .expect("pending run");
        let active_run = Run::new_backup(&clock, &backup).expect("active run");
        let expected_active_id = active_run.id().as_str().to_string();

        let make_dto = |last_run: Option<&Run>, active: Option<&Run>| -> BackupSummaryDto {
            serde_json::from_value(serde_json::json!({
                "backup": backup,
                "revision": "r1",
                "destination_name": "NAS",
                "last_run": last_run,
                "active_run": active,
                "availability": {
                    "backup_id": backup.id.as_str(),
                    "source_available": true,
                    "destination_available": true,
                    "available": true,
                    "blocked_reason": null,
                    "source_status": null
                },
                "is_overdue": false,
                "next_scheduled_at_unix": null,
                "last_success_at_unix": null,
                "has_error": false,
                "error_kind": null,
                "error_detail": null,
                "error_exit_code": null,
                "error_action": null,
                "pending_forget": false,
                "nested_warnings": [],
                "exclude_lint_warnings": [],
                "is_paused": false,
                "paused_since_unix": null,
                "paused_until_unix": null,
                "pending_primary_code": null,
                "pending_reason_codes": [],
                "pending_retry_at_unix": null,
                "snapshot_missing": false,
                "unreadable_files": [],
                "meta_pending": false
            }))
            .expect("dto")
        };

        let now = datetime!(2026-12-01 12:00:00 UTC);
        let row_none = build_backup_row(&make_dto(None, None), None, None, now, 7, true);
        assert_eq!(row_none.last_run_id, "", "AC-1(a) empty when no last run");
        assert_eq!(
            row_none.active_run_id, "",
            "AC-1(a) empty when no active run"
        );

        let row_pending = build_backup_row(
            &make_dto(Some(&pending_run), None),
            None,
            None,
            now,
            7,
            true,
        );
        assert_eq!(
            row_pending.last_run_id, "",
            "AC-3 synthetic Pending run is not exposed as last_run_id"
        );

        let mut deferred_run = Run::new_backup(&clock, &backup).expect("deferred run");
        let expected_deferred_id = deferred_run.id().as_str().to_string();
        deferred_run
            .defer_to_pending(
                &FakeClock::new(datetime!(2026-12-01 11:01:00 UTC)),
                PendingReason::Backoff,
                Some(11),
            )
            .expect("defer_to_pending");
        let row_deferred = build_backup_row(
            &make_dto(Some(&deferred_run), None),
            None,
            None,
            now,
            7,
            true,
        );
        assert_eq!(
            row_deferred.last_run_id, expected_deferred_id,
            "AC-1(a) deferred Pending run with recorded execution exposes last_run_id"
        );

        let row_some = build_backup_row(&make_dto(Some(&run), None), None, None, now, 7, true);
        assert_eq!(
            row_some.last_run_id, expected_run_id,
            "AC-1(a) exposes last_run id when present"
        );

        let row_active_only =
            build_backup_row(&make_dto(None, Some(&active_run)), None, None, now, 7, true);
        assert_eq!(
            row_active_only.active_run_id, expected_active_id,
            "AC-2 exposes active_run_id when running without prior run"
        );

        let row_both = build_backup_row(
            &make_dto(Some(&run), Some(&active_run)),
            None,
            None,
            now,
            7,
            true,
        );
        assert_eq!(
            row_both.last_run_id, expected_run_id,
            "AC-2 preserves last_run_id alongside active_run_id"
        );
        assert_eq!(
            row_both.active_run_id, expected_active_id,
            "AC-2 exposes active_run_id alongside last_run_id"
        );
    }

    /// Issue #732 (#701): when `!daemon_reachable`, frozen live running state (`is_running`,
    /// `active_run_id`, progress, `state-sync` icon) is cleared while static cached backup state
    /// (`name`, `last_run_id`, prior completed status) stays intact.
    #[test]
    fn issue_732_unreachable_clears_frozen_running_state_while_retaining_cached_data() {
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: "/srv/nas".into(),
            },
        )
        .expect("dest");
        let backup = Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("b");
        let clock = FakeClock::new(datetime!(2026-12-01 11:00:00 UTC));
        let mut completed_run = Run::new_backup(&clock, &backup).expect("completed run");
        let expected_last_run_id = completed_run.id().as_str().to_string();
        completed_run.finish_ok(&clock, Some(0)).expect("finish ok");
        let active_run = Run::new_backup(&clock, &backup).expect("active run");
        let progress = ActiveRunProgressDto {
            run_id: active_run.id().as_str().to_string(),
            kind: Default::default(),
            backup_id: Some(backup.id.as_str().to_string()),
            backup_name: backup.name.clone(),
            phase: RunProgressPhase::ScanFinished,
            percent_done: 42.0,
            bytes_done: 420,
            total_bytes: 1000,
            files_done: 4,
            speed_bps: 100,
            seconds_remaining: 5,
            errors: 0,
        };

        let make_dto = |last_run: Option<&Run>, active: Option<&Run>| -> BackupSummaryDto {
            serde_json::from_value(serde_json::json!({
                "backup": backup,
                "revision": "r1",
                "destination_name": "NAS",
                "last_run": last_run,
                "active_run": active,
                "availability": {
                    "backup_id": backup.id.as_str(),
                    "source_available": true,
                    "destination_available": true,
                    "available": true,
                    "blocked_reason": null,
                    "source_status": null
                },
                "is_overdue": false,
                "next_scheduled_at_unix": null,
                "last_success_at_unix": null,
                "has_error": false,
                "error_kind": null,
                "error_detail": null,
                "error_exit_code": null,
                "error_action": null,
                "pending_forget": false,
                "nested_warnings": [],
                "exclude_lint_warnings": [],
                "is_paused": false,
                "paused_since_unix": null,
                "paused_until_unix": null,
                "pending_primary_code": null,
                "pending_reason_codes": [],
                "pending_retry_at_unix": null,
                "snapshot_missing": false,
                "unreadable_files": [],
                "meta_pending": false
            }))
            .expect("dto")
        };

        let now = datetime!(2026-12-01 12:00:00 UTC);
        let dto = make_dto(Some(&completed_run), Some(&active_run));

        // (a) Reachable: live running state is shown.
        let live = build_backup_row(&dto, Some(&progress), None, now, 7, true);
        assert!(live.is_running, "(a) reachable row must be running");
        assert_eq!(live.status_icon, "state-sync", "(a) live spinner icon");
        assert!(!live.active_run_id.is_empty(), "(a) active_run_id set");
        assert!(live.active_percent > 0.0, "(a) active_percent set");
        let live_errors = build_backup_row(
            &dto,
            Some(&ActiveRunProgressDto {
                errors: 3,
                ..progress.clone()
            }),
            None,
            now,
            7,
            true,
        );
        assert_eq!(
            live_errors.status_tooltip, live_errors.status_text,
            "AC-M9-155-3 (c) running backup with live errors exposes full status in tooltip"
        );
        assert!(
            !live.active_progress_text.is_empty(),
            "(a) active_progress_text set"
        );
        let scanning_progress = ActiveRunProgressDto {
            phase: RunProgressPhase::Scanning,
            ..progress.clone()
        };
        let live_scanning = build_backup_row(&dto, Some(&scanning_progress), None, now, 7, true);
        assert!(
            live_scanning.active_scanning,
            "(a) reachable scanning row sets active_scanning"
        );
        let stale_scanning = build_backup_row(&dto, Some(&scanning_progress), None, now, 7, false);
        assert!(
            !stale_scanning.active_scanning,
            "(b) unreachable scanning row clears active_scanning"
        );

        // (b) Unreachable: frozen running indicators are cleared while static cached state stays.
        let stale = build_backup_row(&dto, Some(&progress), None, now, 7, false);
        assert!(
            !stale.is_running,
            "(b) unreachable row must clear is_running"
        );
        assert_eq!(stale.active_run_id, "", "(b) active_run_id must be cleared");
        assert_eq!(stale.active_percent, 0.0, "(b) active_percent must be 0");
        assert_eq!(
            stale.active_progress_text, "",
            "(b) active_progress_text must be cleared"
        );
        assert!(!stale.active_scanning, "(b) active_scanning must be false");
        assert_ne!(
            stale.status_icon, "state-sync",
            "(b) frozen state-sync spinner must be cleared"
        );
        assert_eq!(
            stale.status_icon, "state-ok",
            "(b) static cached status icon from prior completed run is retained"
        );
        assert_eq!(stale.name, "Documents", "(b) cached name retained");
        assert_eq!(
            stale.last_run_id, expected_last_run_id,
            "(b) cached last_run_id retained"
        );

        // (c) Unreachable when last_run itself was Running: never show state-sync or stale run id.
        let running_only = make_dto(Some(&active_run), Some(&active_run));
        let stale_no_prior = build_backup_row(&running_only, Some(&progress), None, now, 7, false);
        assert!(!stale_no_prior.is_running, "(c) is_running false");
        assert_ne!(
            stale_no_prior.status_icon, "state-sync",
            "(c) state-sync must not remain when last_run was Running"
        );
        assert_eq!(
            stale_no_prior.last_run_id, "",
            "(c) stale running last_run_id must be cleared"
        );
        assert_eq!(
            stale_no_prior.last_run_summary, "No runs yet",
            "(c) stale running last_run_summary must fall back to No runs yet"
        );
    }

    #[test]
    fn issue_708_pending_reasons_keeps_unreachable_when_source_unavailable_is_primary() {
        let now = datetime!(2026-12-01 12:00:00 UTC);
        let dest = Destination::new(
            "USB",
            DestinationKind::Local {
                path: "/run/media/u/USB/repo".into(),
            },
        )
        .expect("dest");
        let backup =
            Backup::new("Photos", Source::folder("/home/u/photos"), dest.id).expect("backup");
        let mut dto: BackupSummaryDto = serde_json::from_value(serde_json::json!({
            "backup": backup,
            "revision": "1",
            "destination_name": "USB",
            "last_run": null,
            "active_run": null,
            "availability": {
                "backup_id": backup.id.as_str(),
                "source_available": false,
                "destination_available": false,
                "available": false,
                "blocked_reason": "source_unavailable",
                "source_status": null
            },
            "has_error": false,
            "is_overdue": false,
            "unreadable_files": [],
            "pending_forget": false,
            "nested_warnings": [],
            "exclude_lint_warnings": [],
            "is_paused": false,
            "missed_slots_count": 0,
            "last_snapshot_missing": false,
            "has_unmet_run_condition": false,
            "unmet_run_conditions": [],
            "meta_pending": false
        }))
        .expect("dto");
        dto.pending_primary_code = Some(PendingReasonCode::SourceUnavailable);
        dto.pending_reason_codes = vec![
            PendingReasonCode::SourceUnavailable,
            PendingReasonCode::DestinationUnreachable,
        ];
        let text = pending_reasons_for_row(&dto, true, now);
        assert!(
            text.contains("destination unreachable") || text.contains("Ziel nicht erreichbar"),
            "secondary DestinationUnreachable must remain when SourceUnavailable is primary: {text}"
        );
    }
}
