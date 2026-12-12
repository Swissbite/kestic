// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the log of a run for its run detail page: every line restic wrote (JSON messages,
//! the `forget --json` result, text output) becomes one entry with a severity, a message with
//! its values and, where the line carries one, the time since restic started. Progress lines
//! are condensed to one entry per phase. Texts are made by the GUI; this module only decides
//! what a line says.
//!
//! Each line of a log file begins with the time Kestic read it (`2026-11-30T10:15:02Z`, a tab,
//! then the line); logs written before Kestic recorded that time have lines without it.

use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// `text` as a line of a log file: the time `at` (UTC, whole seconds), a tab, then `text`.
pub fn timed_line(at: OffsetDateTime, text: &str) -> String {
    let at = at
        .to_offset(UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(at);
    match at.format(&Rfc3339) {
        Ok(stamp) => format!("{stamp}\t{text}"),
        Err(_) => text.to_string(),
    }
}

/// A failure Kestic writes into the log of a run itself, with the time `at`: it begins with
/// «Error: », so the log view shows it as an error.
pub fn kestic_error_line(at: OffsetDateTime, message: &str) -> String {
    timed_line(at, &format!("Error: {message}"))
}

/// The time a log line was read, when it carries one, and the line without it.
pub fn split_timed_line(line: &str) -> (Option<OffsetDateTime>, &str) {
    if let Some((stamp, text)) = line.split_once('\t')
        && let Ok(at) = OffsetDateTime::parse(stamp, &Rfc3339)
    {
        return (Some(at), text);
    }
    (None, line)
}

/// How serious a log entry is; the log view filters on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogSeverity {
    Info,
    Warning,
    Error,
}

/// Phase of a run that restic reports progress for in its `status` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressPhase {
    /// A backup is still finding files; the total grows, so there is no percentage.
    Scanning,
    /// A backup knows its total (restic sent `seconds_remaining`).
    BackingUp,
    /// A restore.
    Restoring,
}

/// What restic did with one file (`verbose_status`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileAction {
    New,
    Changed,
    Unchanged,
    Restored,
    Updated,
    Deleted,
    /// An action this version of Kestic does not know, as restic named it.
    Other(String),
}

/// What one log entry says.
#[derive(Debug, Clone, PartialEq)]
pub enum LogMessage {
    /// The last `status` message of a phase.
    Progress {
        phase: ProgressPhase,
        /// 0–100; `None` while a backup is scanning.
        percent: Option<f64>,
        files_done: u64,
        total_files: Option<u64>,
        bytes_done: u64,
        total_bytes: Option<u64>,
    },
    /// The last text progress line of a phase (`[0:01] 100.00%  1 / 1 packs repacked`), without
    /// its time.
    TextProgress(String),
    /// One file of a backup or restore (`verbose_status`).
    File { action: FileAction, item: String },
    /// A backup finished looking for files (`verbose_status` with `scan_finished`).
    ScanFinished {
        files: Option<u64>,
        bytes: Option<u64>,
    },
    /// The `summary` of a backup.
    BackupSummary {
        files_new: u64,
        files_changed: u64,
        files_unmodified: u64,
        data_added: u64,
        snapshot_id: Option<String>,
    },
    /// The `summary` of a restore.
    RestoreSummary {
        files_restored: u64,
        total_files: u64,
        bytes_restored: u64,
    },
    /// The `summary` of `prune --json` (restic 0.20.0 and later).
    PruneSummary { freed_bytes: u64 },
    /// The `summary` of `check --json`.
    CheckSummary { errors: u64 },
    /// A `summary` of another command: its values.
    OtherSummary(Vec<(String, String)>),
    /// An `error` message, e.g. a file restic could not read.
    Error {
        message: String,
        item: Option<String>,
    },
    /// The `exit_error` message restic ends with.
    ExitError { code: Option<i32>, message: String },
    /// The result of `forget --json`: snapshots kept and removed over all groups.
    Retention { kept: usize, removed: usize },
    /// The result of `snapshots --json`: number of snapshots listed.
    Snapshots { count: usize },
    /// The result of `list locks --json`: number of locks listed.
    Locks { count: usize },
    /// Any other JSON array output from restic: number of entries.
    JsonList { count: usize },
    /// A JSON message of a type Kestic does not know: its type and values.
    Unknown {
        message_type: Option<String>,
        fields: Vec<(String, String)>,
    },
    /// A text line (restic's text output, a line of Kestic).
    Text(String),
}

/// One entry of the log view.
#[derive(Debug, Clone, PartialEq)]
pub struct LogEntry {
    /// When Kestic read the line; `None` in logs written before Kestic recorded it.
    pub at: Option<OffsetDateTime>,
    /// Seconds since restic started, when the line says it.
    pub elapsed_secs: Option<u64>,
    pub severity: LogSeverity,
    pub message: LogMessage,
    /// The line as restic wrote it, without its time (secrets already redacted).
    pub raw: String,
}

/// The entries of the log `lines`, in order, with progress condensed to one entry per phase.
///
/// A progress line replaces the entry of the previous progress line of the same phase, as long
/// as no progress of another phase came in between; the entry moves to the place of its last
/// line. Empty lines are left out.
pub fn read_log(lines: &[String]) -> Vec<LogEntry> {
    let mut entries: Vec<LogEntry> = Vec::new();
    let mut state = ReadState {
        scan_finished: false,
        restore: lines
            .iter()
            .any(|line| is_restore_line(split_timed_line(line).1)),
    };
    // Phase key and index of the last progress entry.
    let mut last_progress: Option<(String, usize)> = None;
    for line in lines {
        let (at, text) = split_timed_line(line);
        if text.trim().is_empty() {
            continue;
        }
        let mut entry = read_line(text, &mut state);
        entry.at = at;
        if let Some(key) = progress_key(&entry.message) {
            if let Some((last_key, index)) = &last_progress
                && *last_key == key
            {
                entries.remove(*index);
            }
            entries.push(entry);
            last_progress = Some((key, entries.len() - 1));
        } else {
            entries.push(entry);
        }
    }
    entries
}

/// The phase a progress message belongs to; `None` for other messages.
fn progress_key(message: &LogMessage) -> Option<String> {
    match message {
        LogMessage::Progress { phase, .. } => Some(format!("{phase:?}")),
        LogMessage::TextProgress(text) => Some(text_progress_phase(text)),
        _ => None,
    }
}

/// The words of a text progress line without its numbers: `packs repacked` for
/// `100.00%  1 / 1 packs repacked`.
fn text_progress_phase(text: &str) -> String {
    text.split_whitespace()
        .filter(|word| !word.chars().any(|c| c.is_ascii_digit()) && *word != "/")
        .collect::<Vec<_>>()
        .join(" ")
}

fn entry(raw: &str, severity: LogSeverity, message: LogMessage) -> LogEntry {
    LogEntry {
        at: None,
        elapsed_secs: None,
        severity,
        message,
        raw: raw.to_string(),
    }
}

fn read_line(raw: &str, state: &mut ReadState) -> LogEntry {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        match serde_json::from_str::<Value>(trimmed) {
            Ok(Value::Object(map)) => return read_message(raw, &map, state),
            Ok(Value::Array(items)) => return read_array(raw, &items),
            _ => {}
        }
    }
    if let Some((elapsed, rest)) = text_progress(trimmed) {
        let mut progress = entry(raw, LogSeverity::Info, LogMessage::TextProgress(rest));
        progress.elapsed_secs = Some(elapsed);
        return progress;
    }
    entry(
        raw,
        text_severity(trimmed),
        LogMessage::Text(trimmed.to_string()),
    )
}

/// Severity of a text line from how restic begins it.
fn text_severity(text: &str) -> LogSeverity {
    let lower = text.to_lowercase();
    if ["fatal:", "error:", "error "]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        LogSeverity::Error
    } else if ["warning:", "warning ", "ignoring "]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        LogSeverity::Warning
    } else {
        LogSeverity::Info
    }
}

/// A text progress line `[m:ss] …` or `[h:mm:ss] …`: its time in seconds and the rest.
fn text_progress(text: &str) -> Option<(u64, String)> {
    let rest = text.strip_prefix('[')?;
    let (time, rest) = rest.split_once(']')?;
    let mut seconds: u64 = 0;
    let parts: Vec<&str> = time.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    for part in parts {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(part.parse().ok()?)?;
    }
    let rest = rest.trim();
    (!rest.is_empty()).then(|| (seconds, rest.to_string()))
}

/// Summarizes a JSON array line from restic so raw JSON payloads do not flood the log view.
fn read_array(raw: &str, items: &[Value]) -> LogEntry {
    let message = if items.is_empty() {
        LogMessage::JsonList { count: 0 }
    } else if let Some(msg) = retention(items) {
        msg
    } else if is_snapshots_array(items) {
        LogMessage::Snapshots { count: items.len() }
    } else if is_locks_array(items) {
        LogMessage::Locks { count: items.len() }
    } else {
        LogMessage::JsonList { count: items.len() }
    };
    entry(raw, LogSeverity::Info, message)
}

fn is_snapshots_array(items: &[Value]) -> bool {
    items.iter().all(|item| {
        item.as_object().is_some_and(|map| {
            map.get("id").is_some_and(Value::is_string)
                && map.get("time").is_some_and(Value::is_string)
        })
    })
}

fn is_locks_array(items: &[Value]) -> bool {
    items.iter().all(|item| {
        item.as_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            || item.as_object().is_some_and(|map| {
                map.get("exclusive").is_some_and(Value::is_boolean)
                    && map.get("hostname").is_some_and(Value::is_string)
            })
    })
}

/// The result of `forget --json`: an array of groups with `keep` and `remove`.
fn retention(groups: &[Value]) -> Option<LogMessage> {
    let mut kept = 0;
    let mut removed = 0;
    for group in groups {
        let group = group.as_object()?;
        if !matches!(group.get("keep"), Some(Value::Array(_) | Value::Null))
            || !matches!(group.get("remove"), Some(Value::Array(_) | Value::Null))
        {
            return None;
        }
        let count = |key: &str| group.get(key).and_then(Value::as_array).map_or(0, Vec::len);
        kept += count("keep");
        removed += count("remove");
    }
    Some(LogMessage::Retention { kept, removed })
}

type JsonMap = serde_json::Map<String, Value>;

fn read_message(raw: &str, map: &JsonMap, state: &mut ReadState) -> LogEntry {
    let message_type = map.get("message_type").and_then(Value::as_str);
    match message_type {
        Some("status") => status(raw, map, state),
        Some("verbose_status") => entry(raw, LogSeverity::Info, verbose_status(map)),
        Some("summary") => summary(raw, map, state.restore),
        Some("error") => {
            let message = map
                .get("error")
                .and_then(|e| e.get("message"))
                .or_else(|| map.get("message"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let item = text_field(map, "item").filter(|i| !i.is_empty());
            entry(raw, LogSeverity::Error, LogMessage::Error { message, item })
        }
        Some("exit_error") => {
            let code = map
                .get("code")
                .and_then(Value::as_i64)
                .and_then(|c| i32::try_from(c).ok());
            let message = text_field(map, "message").unwrap_or_default();
            // Exit code 3: the snapshot was made, some files could not be read.
            let severity = if code == Some(3) {
                LogSeverity::Warning
            } else {
                LogSeverity::Error
            };
            entry(raw, severity, LogMessage::ExitError { code, message })
        }
        _ => entry(
            raw,
            LogSeverity::Info,
            LogMessage::Unknown {
                message_type: message_type.map(ToOwned::to_owned),
                fields: plain_fields(map),
            },
        ),
    }
}

fn text_field(map: &JsonMap, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(ToOwned::to_owned)
}

fn number(map: &JsonMap, key: &str) -> Option<u64> {
    map.get(key).and_then(Value::as_u64)
}

/// The values of a message that are text, numbers or booleans, by name, without its type.
fn plain_fields(map: &JsonMap) -> Vec<(String, String)> {
    map.iter()
        .filter(|(key, _)| *key != "message_type")
        .filter_map(|(key, value)| {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => return None,
            };
            Some((key.clone(), text))
        })
        .collect()
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawStatus {
    seconds_elapsed: Option<u64>,
    seconds_remaining: Option<u64>,
    percent_done: f64,
    total_files: Option<u64>,
    files_done: Option<u64>,
    total_bytes: Option<u64>,
    bytes_done: Option<u64>,
    files_restored: Option<u64>,
    bytes_restored: Option<u64>,
}

/// What reading the lines before a line found out.
struct ReadState {
    /// A backup has finished looking for files.
    scan_finished: bool,
    /// The log is the log of a restore.
    restore: bool,
}

/// Fields only the messages of `restore --json` carry. restic leaves out a count that is zero,
/// so a single `status` line of a restore need not have any of them; one line of the log is
/// enough to tell a restore from a backup.
const RESTORE_FIELDS: [&str; 5] = [
    "files_restored",
    "bytes_restored",
    "files_skipped",
    "bytes_skipped",
    "files_deleted",
];

/// Whether `line` is a message only a restore writes.
fn is_restore_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return false;
    }
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) else {
        return false;
    };
    let message_type = map.get("message_type").and_then(Value::as_str);
    matches!(message_type, Some("status" | "summary"))
        && RESTORE_FIELDS.iter().any(|field| map.contains_key(*field))
}

/// A `status` message. A backup is scanning until restic sends `seconds_remaining` for the
/// first time, like the progress of a running backup; every `status` of a restore's log is
/// restore progress.
fn status(raw: &str, map: &JsonMap, state: &mut ReadState) -> LogEntry {
    let status: RawStatus = serde_json::from_value(Value::Object(map.clone())).unwrap_or_default();
    let restore = state.restore;
    if status.seconds_remaining.is_some_and(|s| s > 0) {
        state.scan_finished = true;
    }
    let phase = if restore {
        ProgressPhase::Restoring
    } else if state.scan_finished {
        ProgressPhase::BackingUp
    } else {
        ProgressPhase::Scanning
    };
    let percent =
        (phase != ProgressPhase::Scanning).then(|| (status.percent_done * 100.0).clamp(0.0, 100.0));
    let (files_done, bytes_done) = if restore {
        (status.files_restored, status.bytes_restored)
    } else {
        (status.files_done, status.bytes_done)
    };
    let mut progress = entry(
        raw,
        LogSeverity::Info,
        LogMessage::Progress {
            phase,
            percent,
            files_done: files_done.unwrap_or_default(),
            total_files: status.total_files,
            bytes_done: bytes_done.unwrap_or_default(),
            total_bytes: status.total_bytes,
        },
    );
    progress.elapsed_secs = status.seconds_elapsed;
    progress
}

fn verbose_status(map: &JsonMap) -> LogMessage {
    let action = text_field(map, "action").unwrap_or_default();
    if action == "scan_finished" {
        return LogMessage::ScanFinished {
            files: number(map, "total_files"),
            bytes: number(map, "data_size"),
        };
    }
    let action = match action.as_str() {
        "new" => FileAction::New,
        "modified" => FileAction::Changed,
        "unchanged" => FileAction::Unchanged,
        "restored" => FileAction::Restored,
        "updated" => FileAction::Updated,
        "deleted" => FileAction::Deleted,
        _ => FileAction::Other(action),
    };
    LogMessage::File {
        action,
        item: text_field(map, "item").unwrap_or_default(),
    }
}

/// A `summary` message: which command wrote it shows in its fields, or, for a restore that
/// restored nothing (restic leaves out the zero counts), that the log is a restore's.
fn summary(raw: &str, map: &JsonMap, restore: bool) -> LogEntry {
    let freed = map
        .get("bytes")
        .and_then(|b| b.get("remove_total"))
        .and_then(Value::as_u64);
    let mut elapsed = None;
    let (severity, message) = if let Some(freed_bytes) = freed {
        (LogSeverity::Info, LogMessage::PruneSummary { freed_bytes })
    } else if let Some(errors) = number(map, "num_errors") {
        let severity = if errors > 0 {
            LogSeverity::Error
        } else {
            LogSeverity::Info
        };
        (severity, LogMessage::CheckSummary { errors })
    } else if restore || map.contains_key("files_restored") {
        elapsed = number(map, "seconds_elapsed");
        (
            LogSeverity::Info,
            LogMessage::RestoreSummary {
                files_restored: number(map, "files_restored").unwrap_or_default(),
                total_files: number(map, "total_files").unwrap_or_default(),
                bytes_restored: number(map, "bytes_restored").unwrap_or_default(),
            },
        )
    } else if map.contains_key("files_new") {
        elapsed = map
            .get("total_duration")
            .and_then(Value::as_f64)
            .and_then(|d| Duration::try_from_secs_f64(d).ok())
            .map(|d| d.as_secs());
        (
            LogSeverity::Info,
            LogMessage::BackupSummary {
                files_new: number(map, "files_new").unwrap_or_default(),
                files_changed: number(map, "files_changed").unwrap_or_default(),
                files_unmodified: number(map, "files_unmodified").unwrap_or_default(),
                data_added: number(map, "data_added").unwrap_or_default(),
                snapshot_id: text_field(map, "snapshot_id"),
            },
        )
    } else {
        (
            LogSeverity::Info,
            LogMessage::OtherSummary(plain_fields(map)),
        )
    };
    let mut summary = entry(raw, severity, message);
    summary.elapsed_secs = elapsed;
    summary
}
