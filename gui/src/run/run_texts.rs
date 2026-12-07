// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Texts of the run detail page and the history rows that differ by run kind.

use crate::backup::summary_texts::{format_bytes, format_duration_ms};
use crate::i18n::{i18n, i18np, tr};
use crate::status_texts::{format_run_kind_name, format_run_status};
use crate::time_texts::format_datetime_display;
use crate::ui_texts::GuiText;
use kestic_core::model::{
    BackupId, CommandRecord, MaintenanceOutcome, MaintenanceStats, Run, RunKind, RunStats,
    RunStatus,
};
use kestic_i18n::messages::completed_message;

/// Page title: «Lauf vom …» for backups, «Wartung vom …» for maintenance runs,
/// «Beschreibung vom …» for metadata runs.
pub(crate) fn run_detail_title(run: &Run) -> String {
    let started = format_datetime_display(run.started_at);
    match run.kind {
        RunKind::Maintenance => i18n("Maintenance on %1").subs(&[&started]),
        RunKind::Meta { .. } => i18n("Description on %1").subs(&[&started]),
        _ => i18n("Run on %1").subs(&[&started]),
    }
}

/// Status text, icon and colour kind; a successful maintenance run names the steps it
/// completed («Aufgeräumt und geprüft»).
pub(crate) fn run_status(run: &Run) -> (String, &'static str, &'static str) {
    let (text, icon, color) = format_run_status(&run.kind, run.status);
    let (RunKind::Maintenance, RunStatus::Ok) = (&run.kind, run.status) else {
        return (text, icon, color);
    };
    let outcome = run.maintenance.as_ref().map(MaintenanceStats::outcome);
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
/// backup and destination (or destination alone) for metadata runs.
pub(crate) fn run_detail_subtitle(run: &Run, backup_name: Option<&str>, dest_name: &str) -> String {
    match &run.kind {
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
        _ => {
            let added = format_bytes(run.stats.as_ref().map_or(0, |s| s.data_added));
            i18n("%1 · %2 added")
                .subs(&[&format_run_kind_name(run, backup_name, dest_name), &added])
        }
    }
}

/// Content of the «Result» tab; `backup_name` names a backup by its ID (`None` once it is
/// deleted). A maintenance run that is still active has no result yet.
pub(crate) fn run_result_summary(
    run: &Run,
    backup_name: &dyn Fn(&BackupId) -> Option<String>,
    dest_name: &str,
) -> String {
    if let RunKind::Maintenance = run.kind {
        if matches!(run.status, RunStatus::Running | RunStatus::Pending) {
            return String::new();
        }
        return run.maintenance.as_ref().map_or_else(
            || i18n("No result recorded for this maintenance run.").to_string(),
            |stats| maintenance_result(stats, run.status, backup_name),
        );
    }
    if let RunKind::Meta { backup_id } = &run.kind {
        let dest_line = GuiText::DestinationColon.with_args(&[dest_name]);
        return match backup_id {
            Some(bid) => {
                let bname = backup_name(bid).unwrap_or_else(|| GuiText::DeletedBackup.text());
                let backup_line = GuiText::BackupColon.with_args(&[&bname]);
                format!("{backup_line}\n{dest_line}")
            }
            None => dest_line,
        };
    }
    match &run.stats {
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
    run.commands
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
        lines.push(i18n("Snapshot created: %1").subs(&[&short_snapshot_id(id)]));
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

#[cfg(test)]
mod tests;
