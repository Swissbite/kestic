// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Texts of the run detail page and the history rows that differ by run kind.

use crate::backup::summary_texts::{format_bytes, format_duration_ms};
use crate::i18n::{i18n, i18np, tr};
use crate::status_texts::{format_run_kind_name, format_run_status};
use crate::time_texts::format_datetime_display;
use crate::ui_texts::GuiText;
use kestic_core::model::{
    BackupId, CommandRecord, MaintenanceOutcome, MaintenanceStats, RestoreStats, Run, RunKind,
    RunStats, RunStatus,
};
use kestic_core::mount::{current_home_dir, shorten_home_with};
use kestic_i18n::messages::completed_message;

/// Page title: «Run on …» for backups, «Maintenance on …» for maintenance runs,
/// «Description on …» for metadata runs, «Restore on …» for restores.
pub(crate) fn run_detail_title(run: &Run) -> String {
    let started = format_datetime_display(run.started_at());
    match run.kind() {
        RunKind::Maintenance => i18n("Maintenance on %1").subs(&[&started]),
        RunKind::Meta { .. } => i18n("Description on %1").subs(&[&started]),
        RunKind::Restore { .. } => i18n("Restore on %1").subs(&[&started]),
        RunKind::Backup { .. } => i18n("Run on %1").subs(&[&started]),
    }
}

/// Status text, icon and colour kind; a successful maintenance run names the steps it
/// completed («Aufgeräumt und geprüft»).
pub(crate) fn run_status(run: &Run) -> (String, &'static str, &'static str) {
    let kind = run.kind();
    let (text, icon, color) = format_run_status(&kind, run.status());
    let (RunKind::Maintenance, RunStatus::Ok) = (&kind, run.status()) else {
        return (text, icon, color);
    };
    let outcome = run.maintenance().map(MaintenanceStats::outcome);
    let text = match outcome {
        Some(MaintenanceOutcome::CleanedUpAndVerified) => {
            i18n("Cleaned up and verified").to_string()
        }
        Some(MaintenanceOutcome::CleanedUp) => i18n("Cleaned up").to_string(),
        Some(MaintenanceOutcome::Verified) => i18n("Verified").to_string(),
        Some(MaintenanceOutcome::RetentionOnly) | None => tr(&completed_message()),
    };
    (text, icon, color)
}

/// Line below the status: backup and added data for backups, the destination for maintenance,
/// backup and destination (or destination alone) for metadata runs, and restore name with
/// restored data (or destination when no bytes were restored) for restores.
pub(crate) fn run_detail_subtitle(run: &Run, backup_name: Option<&str>, dest_name: &str) -> String {
    match run.kind() {
        RunKind::Maintenance => dest_name.to_string(),
        RunKind::Meta { backup_id } => {
            if backup_id.is_some() {
                let bname =
                    backup_name.map_or_else(|| GuiText::DeletedBackup.text(), ToOwned::to_owned);
                GuiText::TwoParts.with_args(&[&bname, dest_name])
            } else {
                dest_name.to_string()
            }
        }
        RunKind::Restore { .. } => {
            let kind_name = format_run_kind_name(run, backup_name, dest_name);
            match run.restore().filter(|s| s.bytes_restored > 0) {
                Some(stats) => {
                    let restored = format_bytes(stats.bytes_restored);
                    i18n("%1 · %2 restored").subs(&[&kind_name, &restored])
                }
                None if backup_name.is_some() => {
                    GuiText::TwoParts.with_args(&[&kind_name, dest_name])
                }
                None => kind_name,
            }
        }
        RunKind::Backup { .. } => {
            let added = format_bytes(run.stats().map_or(0, |s| s.data_added));
            i18n("%1 · %2 added")
                .subs(&[&format_run_kind_name(run, backup_name, dest_name), &added])
        }
    }
}

/// Content of the «Result» tab; `backup_name` names a backup by its ID (`None` once it is
/// deleted). A maintenance or restore run that is still active has no result yet.
pub(crate) fn run_result_summary(
    run: &Run,
    backup_name: &dyn Fn(&BackupId) -> Option<String>,
    dest_name: &str,
) -> String {
    if let RunKind::Maintenance = run.kind() {
        if matches!(run.status(), RunStatus::Running | RunStatus::Pending) {
            return String::new();
        }
        return run.maintenance().map_or_else(
            || i18n("No result recorded for this maintenance run.").to_string(),
            |stats| maintenance_result(stats, run.status(), backup_name),
        );
    }
    if let RunKind::Restore { backup_id } = run.kind() {
        if matches!(run.status(), RunStatus::Running | RunStatus::Pending) {
            return run.restore().map_or_else(String::new, |stats| {
                active_restore_result(stats, backup_id.as_ref(), backup_name, dest_name)
            });
        }
        return run.restore().map_or_else(
            || i18n("No restore statistics recorded for this run.").to_string(),
            |stats| {
                restore_result(
                    stats,
                    run.status(),
                    backup_id.as_ref(),
                    backup_name,
                    dest_name,
                )
            },
        );
    }
    if let RunKind::Meta { backup_id } = run.kind() {
        let dest_line = GuiText::DestinationColon.with_args(&[dest_name]);
        return match backup_id {
            Some(bid) => {
                let bname = backup_name(&bid).unwrap_or_else(|| GuiText::DeletedBackup.text());
                let backup_line = GuiText::BackupColon.with_args(&[&bname]);
                format!("{backup_line}\n{dest_line}")
            }
            None => dest_line,
        };
    }
    match run.stats() {
        Some(s) => backup_result(run, s),
        None => i18n("No file statistics available for this run.").to_string(),
    }
}

/// Meta line of a command card: start time, exit code and duration.
pub(crate) fn command_meta(record: &CommandRecord) -> String {
    i18n("%1 · Exit code %2 · %3").subs(&[
        &format_datetime_display(record.started_at),
        &record.exit_code.to_string(),
        &format_duration_ms(record.duration_ms),
    ])
}

/// First eight characters of a snapshot ID, the short ID restic shows.
fn short_snapshot_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// The snapshots a `forget <id…>` of the run removed (full IDs); the plan with `--dry-run` and
/// any other command removes none.
fn removed_snapshot_ids(run: &Run) -> Vec<&str> {
    run.commands()
        .iter()
        .filter(|c| c.exit_code == 0 && !c.args.iter().any(|a| a == "--dry-run"))
        .filter_map(|c| {
            let at = c.args.iter().position(|a| a == "forget")?;
            Some(c.args[at + 1..].iter())
        })
        .flatten()
        .map(String::as_str)
        .filter(|a| a.len() == 64 && a.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect()
}

/// Result lines of a backup run: the statistics, the created snapshot and the removed ones.
fn backup_result(run: &Run, s: &RunStats) -> String {
    let mut lines = vec![
        i18n("%1 new · %2 changed · %3 unchanged · %4 processed").subs(&[
            &s.files_new.to_string(),
            &s.files_changed.to_string(),
            &s.files_unmodified.to_string(),
            &format_bytes(s.total_bytes_processed),
        ]),
    ];
    if let Some(id) = &s.snapshot_id {
        lines.push(i18n("Snapshot created: %1").subs(&[&short_snapshot_id(id.as_str())]));
    }
    let removed = removed_snapshot_ids(run);
    if !removed.is_empty() {
        let ids = removed
            .iter()
            .map(|id| short_snapshot_id(id))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(i18np(
            "%1 snapshot removed: %2",
            "%1 snapshots removed: %2",
            removed.len(),
            &[&ids],
        ));
    }
    lines.join("\n")
}

/// Removed snapshots per backup, the space `prune` freed, then the result of the check, one line
/// each. «No snapshots removed» only for a successful run: after a failed `forget` it would not
/// be true.
fn maintenance_result(
    stats: &MaintenanceStats,
    status: RunStatus,
    backup_name: &dyn Fn(&BackupId) -> Option<String>,
) -> String {
    let mut lines: Vec<String> = stats
        .forgets
        .iter()
        .map(|f| {
            let name = backup_name(&f.backup_id).unwrap_or_else(|| GuiText::DeletedBackup.text());
            f.removed_snapshots.map_or_else(
                || i18n("%1: snapshots removed").subs(&[&name]),
                |n| {
                    i18np(
                        "%2: %1 snapshot removed",
                        "%2: %1 snapshots removed",
                        n,
                        &[&name],
                    )
                },
            )
        })
        .collect();
    if lines.is_empty() && status == RunStatus::Ok {
        lines.push(i18n("No snapshots removed.").to_string());
    }
    if let Some(bytes) = stats.freed_bytes {
        lines.push(i18n("Clean up: %1 freed").subs(&[&format_bytes(bytes)]));
    }
    if let Some(check) = &stats.check {
        lines.push(if check.num_errors == 0 {
            i18n("Verify: no errors found").to_string()
        } else {
            i18np(
                "Verify: %1 error found",
                "Verify: %1 errors found",
                check.num_errors,
                &[],
            )
        });
    }
    lines.join("\n")
}

/// Folder, optional backup and destination lines for a restore run.
fn restore_context_lines(
    stats: &RestoreStats,
    backup_id: Option<&BackupId>,
    backup_name: &dyn Fn(&BackupId) -> Option<String>,
    dest_name: &str,
) -> Vec<String> {
    let mut lines = Vec::new();
    if !stats.target_dir.trim().is_empty() {
        let folder = shorten_home_with(&stats.target_dir, current_home_dir().as_deref());
        lines.push(GuiText::FolderColon.with_args(&[&folder]));
    }
    if let Some(bid) = backup_id {
        let bname = backup_name(bid).unwrap_or_else(|| GuiText::DeletedBackup.text());
        lines.push(GuiText::BackupColon.with_args(&[&bname]));
    }
    lines.push(GuiText::DestinationColon.with_args(&[dest_name]));
    lines
}

/// Target folder, optional backup and destination for an active (`Running` or `Pending`)
/// restore run, without premature file counts. Empty when no target folder is known.
fn active_restore_result(
    stats: &RestoreStats,
    backup_id: Option<&BackupId>,
    backup_name: &dyn Fn(&BackupId) -> Option<String>,
    dest_name: &str,
) -> String {
    if stats.target_dir.trim().is_empty() {
        return String::new();
    }
    restore_context_lines(stats, backup_id, backup_name, dest_name).join("\n")
}

/// Result lines of a restore run: restored file counts and size, target folder, backup (if
/// associated) and destination.
///
/// Preview-derived `files_kept` counts and zero-byte totals are only reported as outcomes when
/// the restore finished (`Ok` or `Warning`); failed/cancelled/interrupted restores keep only
/// actually written file counts and non-zero restored bytes.
fn restore_result(
    stats: &RestoreStats,
    status: RunStatus,
    backup_id: Option<&BackupId>,
    backup_name: &dyn Fn(&BackupId) -> Option<String>,
    dest_name: &str,
) -> String {
    let finished_cleanly = matches!(status, RunStatus::Ok | RunStatus::Warning);
    let mut parts = Vec::new();
    if stats.files_new > 0 {
        parts.push(i18np("%1 new file", "%1 new files", stats.files_new, &[]));
    }
    if stats.files_overwritten > 0 {
        parts.push(i18np(
            "%1 file overwritten",
            "%1 files overwritten",
            stats.files_overwritten,
            &[],
        ));
    }
    if finished_cleanly && stats.files_kept > 0 {
        parts.push(i18np(
            "%1 file not overwritten",
            "%1 files not overwritten",
            stats.files_kept,
            &[],
        ));
    }
    let total_restored = stats.files_new.saturating_add(stats.files_overwritten);
    if total_restored == 0 && !(finished_cleanly && stats.files_kept > 0) {
        parts.push(i18n("0 files restored").to_string());
    }
    if stats.bytes_restored > 0 || (total_restored > 0 && finished_cleanly) {
        parts.push(i18n("%1 restored").subs(&[&format_bytes(stats.bytes_restored)]));
    }
    let mut lines = vec![parts.join(" · ")];
    lines.extend(restore_context_lines(
        stats,
        backup_id,
        backup_name,
        dest_name,
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests;
