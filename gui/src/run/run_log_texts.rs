// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Texts of the log view and of the clean-up table on the run detail page: what each entry of
//! [`kestic_core::run::log`] says in the GUI language, the filter of the log view and the text
//! that «Copy Log» puts on the clipboard.

use crate::backup::summary_texts::format_bytes;
use crate::i18n::{format_percent, i18n, i18np};
use crate::qt_bridge::ffi::format_count;
use crate::ui_texts::GuiText;
use kestic_core::maintenance::{PruneTableRowKind, parse_prune_table};
use kestic_core::run::log::{
    FileAction, LogEntry, LogMessage, LogSeverity, ProgressPhase, read_log,
};

/// One row of the log view as the GUI shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LogRowView {
    /// Local time Kestic read the line (`10:15:02`), «–» in logs written before Kestic recorded
    /// it.
    pub(super) time: String,
    /// `info`, `warning` or `error`: the code QML colours and filters by.
    pub(super) level: &'static str,
    /// The severity as a word in the GUI language.
    pub(super) severity: String,
    /// What the entry says, in the GUI language.
    pub(super) text: String,
    /// The line as it stands in the log file.
    pub(super) raw: String,
}

impl LogRowView {
    fn of(entry: &LogEntry) -> Self {
        Self {
            time: entry
                .at
                .map_or_else(|| String::from("–"), crate::time_texts::format_time_seconds),
            level: level_code(entry.severity),
            severity: severity_text(entry.severity),
            text: message_text(&entry.message),
            raw: entry.raw.clone(),
        }
    }

    /// Name for screen readers: warnings and errors begin with their severity («Warning: …»).
    pub(super) fn accessible_name(&self) -> String {
        if self.level == "info" {
            self.text.clone()
        } else {
            format!("{}: {}", self.severity, self.text)
        }
    }
}

/// The rows of the log view for the log `lines` of a run.
pub(super) fn log_rows(lines: &[String]) -> Vec<LogRowView> {
    read_log(lines).iter().map(LogRowView::of).collect()
}

/// Severity filter of the log view (`[All ▾]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LevelFilter {
    All,
    /// Warnings and errors.
    Warnings,
    Errors,
}

impl LevelFilter {
    /// The filter for the code QML sends (`warnings`, `errors`, anything else: all).
    pub(super) fn parse(code: &str) -> Self {
        match code {
            "warnings" => Self::Warnings,
            "errors" => Self::Errors,
            _ => Self::All,
        }
    }
}

/// Whether `row` passes the severity filter and contains `query` (any case) in its shown text.
pub(super) fn row_matches(row: &LogRowView, filter: LevelFilter, query: &str) -> bool {
    let level_ok = match filter {
        LevelFilter::All => true,
        LevelFilter::Warnings => row.level != "info",
        LevelFilter::Errors => row.level == "error",
    };
    let query = query.trim().to_lowercase();
    level_ok && (query.is_empty() || row.text.to_lowercase().contains(&query))
}

/// The rows as «Copy Log» copies them: one line each with time, severity and text.
pub(super) fn copy_text(rows: &[LogRowView]) -> String {
    rows.iter()
        .map(|r| format!("{}  {}  {}", r.time, r.severity, r.text))
        .collect::<Vec<_>>()
        .join("\n")
}

fn level_code(severity: LogSeverity) -> &'static str {
    match severity {
        LogSeverity::Info => "info",
        LogSeverity::Warning => "warning",
        LogSeverity::Error => "error",
    }
}

/// The severity as a word: «Info», «Warning», «Error».
fn severity_text(severity: LogSeverity) -> String {
    match severity {
        LogSeverity::Info => i18n("Info").to_string(),
        LogSeverity::Warning => GuiText::Warning.text(),
        LogSeverity::Error => i18n("Error").to_string(),
    }
}

/// The longest of the severity words, for the width of their column.
pub(super) fn longest_severity_text() -> String {
    [LogSeverity::Info, LogSeverity::Warning, LogSeverity::Error]
        .map(severity_text)
        .into_iter()
        .max_by_key(|word| word.chars().count())
        .unwrap_or_default()
}

fn count(n: u64) -> String {
    format_count(i64::try_from(n).unwrap_or(i64::MAX))
}

fn count_of(n: usize) -> String {
    count(u64::try_from(n).unwrap_or(u64::MAX))
}

fn bytes(n: u64) -> String {
    format_bytes(n)
}

fn percent(value: f64) -> String {
    let whole = (0u8..=100)
        .rev()
        .find(|p| f64::from(*p) <= value)
        .unwrap_or(0);
    format_percent(whole)
}

/// Values of a message Kestic does not know, as `name: value, …`.
fn fields_text(fields: &[(String, String)]) -> String {
    if fields.is_empty() {
        return String::from("–");
    }
    fields
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What `message` says, in the GUI language. Texts restic wrote itself (its errors and text
/// output) stay as restic wrote them.
fn message_text(message: &LogMessage) -> String {
    match message {
        LogMessage::Progress {
            phase,
            percent: done,
            files_done,
            total_files,
            bytes_done,
            total_bytes,
        } => progress_text(
            *phase,
            *done,
            (*files_done, total_files.unwrap_or(*files_done)),
            (*bytes_done, total_bytes.unwrap_or(*bytes_done)),
        ),
        LogMessage::TextProgress(text) | LogMessage::Text(text) => text.clone(),
        LogMessage::File { action, item } => file_text(action, item),
        LogMessage::ScanFinished { files, bytes: size } => {
            i18n("Finished looking for files: %1 files, %2").subs(&[
                &count(files.unwrap_or_default()),
                &bytes(size.unwrap_or_default()),
            ])
        }
        LogMessage::BackupSummary {
            files_new,
            files_changed,
            files_unmodified,
            data_added,
            snapshot_id,
        } => {
            let text = i18n("Backup finished: %1 new, %2 changed, %3 unchanged files, %4 added")
                .subs(&[
                    &count(*files_new),
                    &count(*files_changed),
                    &count(*files_unmodified),
                    &bytes(*data_added),
                ]);
            match snapshot_id {
                Some(id) => {
                    let short: String = id.chars().take(8).collect();
                    let snapshot = i18n("Snapshot %1").subs(&[&short]);
                    GuiText::TwoParts.with_args(&[&text, &snapshot])
                }
                None => text,
            }
        }
        LogMessage::RestoreSummary {
            files_restored,
            total_files,
            bytes_restored,
        } => i18n("Restore finished: %1 of %2 files, %3").subs(&[
            &count(*files_restored),
            &count(*total_files),
            &bytes(*bytes_restored),
        ]),
        LogMessage::PruneSummary { freed_bytes } => {
            i18n("Clean up finished: %1 freed").subs(&[&bytes(*freed_bytes)])
        }
        LogMessage::CheckSummary { errors: 0 } => {
            i18n("Verify finished: no errors found").to_string()
        }
        LogMessage::CheckSummary { errors } => i18np(
            "Verify finished: %1 error found",
            "Verify finished: %1 errors found",
            *errors,
            &[],
        ),
        LogMessage::OtherSummary(fields) => i18n("Summary: %1").subs(&[&fields_text(fields)]),
        LogMessage::Error { message, item } => match item {
            Some(item) if message.is_empty() => i18n("Could not read %1").subs(&[item]),
            _ => message.clone(),
        },
        LogMessage::ExitError {
            code: Some(code),
            message,
        } => i18n("restic ended with exit code %1: %2").subs(&[&code.to_string(), message]),
        LogMessage::ExitError {
            code: None,
            message,
        } => i18n("restic ended: %1").subs(&[message]),
        LogMessage::Retention { kept, removed } => i18np(
            "Retention plan: keep %2, remove %1 snapshot",
            "Retention plan: keep %2, remove %1 snapshots",
            i64::try_from(*removed).unwrap_or(i64::MAX),
            &[&count_of(*kept)],
        ),
        LogMessage::Snapshots { count } => i18np(
            "Snapshots listed: %1 snapshot",
            "Snapshots listed: %1 snapshots",
            i64::try_from(*count).unwrap_or(i64::MAX),
            &[],
        ),
        LogMessage::Locks { count } => i18np(
            "Locks listed: %1 lock",
            "Locks listed: %1 locks",
            i64::try_from(*count).unwrap_or(i64::MAX),
            &[],
        ),
        LogMessage::JsonList { count: 0 } => i18n("restic output: empty list").to_string(),
        LogMessage::JsonList { count } => i18np(
            "restic output: %1 entry",
            "restic output: %1 entries",
            i64::try_from(*count).unwrap_or(i64::MAX),
            &[],
        ),
        LogMessage::Unknown {
            message_type: Some(kind),
            fields,
        } => i18n("restic message %1: %2").subs(&[kind, &fields_text(fields)]),
        LogMessage::Unknown {
            message_type: None,
            fields,
        } => i18n("restic output: %1").subs(&[&fields_text(fields)]),
    }
}

fn progress_text(
    phase: ProgressPhase,
    done: Option<f64>,
    files: (u64, u64),
    size: (u64, u64),
) -> String {
    let percent_text = percent(done.unwrap_or_default());
    match phase {
        ProgressPhase::Scanning => {
            i18n("Looking for files: %1 files, %2").subs(&[&count(files.0), &bytes(size.0)])
        }
        ProgressPhase::BackingUp => i18n("Backing up: %1 · %2 of %3 files · %4 of %5").subs(&[
            &percent_text,
            &count(files.0),
            &count(files.1),
            &bytes(size.0),
            &bytes(size.1),
        ]),
        ProgressPhase::Restoring => i18n("Restoring: %1 · %2 of %3 files · %4 of %5").subs(&[
            &percent_text,
            &count(files.0),
            &count(files.1),
            &bytes(size.0),
            &bytes(size.1),
        ]),
    }
}

fn file_text(action: &FileAction, item: &str) -> String {
    match action {
        FileAction::New => i18n("New: %1").subs(&[item]),
        FileAction::Changed => i18n("Changed: %1").subs(&[item]),
        FileAction::Unchanged => i18n("Unchanged: %1").subs(&[item]),
        FileAction::Restored => i18n("Restored: %1").subs(&[item]),
        FileAction::Updated => i18n("Updated: %1").subs(&[item]),
        FileAction::Deleted => i18n("Deleted: %1").subs(&[item]),
        FileAction::Other(name) => format!("{name}: {item}"),
    }
}

/// One row of the clean-up table as the GUI shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PruneRowView {
    label: String,
    /// Number of blobs, «–» where restic counts none.
    blobs: String,
    size: String,
}

/// The clean-up table of a maintenance run from its log `lines` (only with `prune --json`).
pub(crate) fn prune_rows(lines: &[String]) -> Vec<PruneRowView> {
    parse_prune_table(lines).map_or_else(Vec::new, |table| {
        table
            .rows
            .iter()
            .map(|row| PruneRowView {
                label: prune_row_label(row.kind),
                blobs: row.blobs.map_or_else(|| String::from("–"), count),
                size: bytes(row.bytes),
            })
            .collect()
    })
}

fn prune_row_label(kind: PruneTableRowKind) -> String {
    match kind {
        PruneTableRowKind::Repacked => i18n("Repacked").to_string(),
        PruneTableRowKind::Removed => GuiText::Removed.text(),
        PruneTableRowKind::Deleted => i18n("Deleted").to_string(),
        PruneTableRowKind::TotalFreed => i18n("Total freed").to_string(),
        PruneTableRowKind::Remaining => i18n("Remaining").to_string(),
        PruneTableRowKind::UnusedAfterPrune => i18n("Unused after clean up").to_string(),
    }
}

#[cfg(test)]
mod tests;
