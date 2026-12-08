// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Error classification of finished runs: whether an error blocks the schedule, stable error-kind
//! codes (`ErrorKind`), recovery actions, unreadable-file extraction from logs, and restore error
//! code resolution.

use crate::config::AppConfig;
use crate::model::{DestinationId, PendingReason, Run, RunStatus};
use crate::restic::{
    ErrorPresentation, RecoveryAction, ResticFailureKind, ResticStreamEvent, Transport,
    classify_exit_for, parse_json_line,
};
use crate::run::log::split_timed_line;
use kestic_i18n::codes::ErrorKind;

/// The first log line by which restores before `RestoreStats::error_kind` named their error code.
const ERROR_KIND_LINE: &str = "error_kind: ";

/// Error details of the last finished run of a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastRunErrorInfo {
    pub has_error: bool,
    /// Last run ended with a permanent error that blocks scheduled runs.
    pub blocks_schedule: bool,
    pub error_action: Option<RecoveryAction>,
    pub error_kind: Option<ErrorKind>,
    pub error_detail: Option<String>,
    pub error_exit_code: Option<i32>,
    pub wrong_password: bool,
    pub unreadable_files: Vec<String>,
}

/// How restic reaches destination `id`; a removed destination is not read as SFTP.
pub fn destination_transport(config: &AppConfig, id: &DestinationId) -> Transport {
    config
        .destination(id)
        .map_or(Transport::Other, |d| Transport::of(&d.kind))
}

/// The action from the error table that fixes the error or warning of finished `run`, as its run
/// detail offers it; `unreadable` are the files restic could not read.
pub fn run_recovery_action(
    run: &Run,
    transport: Transport,
    unreadable: &[String],
) -> Option<RecoveryAction> {
    let offers_action = run.status == RunStatus::Error
        || (run.status == RunStatus::Warning
            && (run.exit_code == Some(3) || !unreadable.is_empty()));
    if !offers_action {
        return None;
    }
    classify_exit_for(
        transport,
        run.exit_code.unwrap_or(1),
        run.summary_message.as_deref(),
        unreadable.to_vec(),
        "",
    )
    .action
}

/// Classifies the failure of `run`, which ended with `exit_code`, from its structured
/// `error_kind` or restic exit code; `transport` is that of its destination.
pub fn classify_run(run: &Run, exit_code: i32, transport: Transport) -> ErrorPresentation {
    let raw_detail = run.summary_message.as_deref().unwrap_or("");
    let stored = [
        (
            ErrorKind::CertificateUntrusted,
            RunStatus::Error,
            ResticFailureKind::CertificateUntrusted,
        ),
        (
            ErrorKind::AppendOnly,
            RunStatus::Warning,
            ResticFailureKind::AppendOnly,
        ),
        (
            ErrorKind::SnapshotMissing,
            RunStatus::Error,
            ResticFailureKind::SnapshotMissing,
        ),
    ];
    for (error_kind, status, failure_kind) in stored {
        if run.error_kind == Some(error_kind) {
            return ErrorPresentation {
                status,
                kind: failure_kind,
                action: None,
                raw_detail: Some(raw_detail.to_string()),
            };
        }
    }
    classify_exit_for(transport, exit_code, None, Vec::new(), raw_detail)
}

/// Whether `run` (the last finished backup run) ended with a **permanent** error that blocks
/// scheduled runs until fixed (Exit 12 wrong password, Exit 10 missing repository, rejected
/// backend credentials, untrusted certificate / host key).
///
/// Transient failures (network/destination unreachable, DNS, lock / Exit 11), other errors
/// (e.g. disk full, unknown exit codes: the next regular slot runs again) and pre-start
/// availability failures (source unavailable, destination unreachable — recorded without exit
/// code) never block the schedule, also when they ended a manual run.
pub fn run_blocks_schedule(run: &Run, transport: Transport) -> bool {
    if run.status != RunStatus::Error {
        return false;
    }
    let Some(exit_code) = run.exit_code else {
        return false;
    };
    classify_run(run, exit_code, transport).kind.is_permanent()
}

/// Error kind of an `Error` run. Runs without exit code failed before restic started; their
/// cause is recorded in `pending_reason`.
pub fn error_run_kind(run: &Run, transport: Transport) -> ErrorKind {
    if let Some(kind) = run
        .error_kind
        .or_else(|| run.restore.as_ref().and_then(|s| s.error_kind))
    {
        return kind;
    }
    match run.exit_code {
        Some(code) => classify_run(run, code, transport).kind.error_kind(),
        None => match run.pending_reason {
            Some(PendingReason::SourceUnavailable) => ErrorKind::SourceUnavailable,
            Some(PendingReason::DestinationUnreachable) => ErrorKind::DestinationUnreachable,
            _ => ErrorKind::Unknown,
        },
    }
}

/// Collects unreadable items (`message_type: error` with `item`) from restic JSON log lines,
/// with or without timestamps.
pub fn unreadable_items_from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    lines
        .into_iter()
        .filter_map(|line| match parse_json_line(split_timed_line(line).1) {
            Ok(ResticStreamEvent::Error(err)) => err.item,
            _ => None,
        })
        .collect()
}

/// Builds the error info of `last_run`; `unreadable` is the cached unreadable-file list of that
/// run.
pub fn extract_last_run_error_info(
    last_run: Option<&Run>,
    transport: Transport,
    pending_forget: bool,
    unreadable: Option<&Vec<String>>,
) -> LastRunErrorInfo {
    let mut info = LastRunErrorInfo {
        has_error: false,
        blocks_schedule: false,
        error_action: None,
        error_kind: None,
        error_detail: None,
        error_exit_code: None,
        wrong_password: false,
        unreadable_files: Vec::new(),
    };
    let Some(run) = last_run else {
        return info;
    };
    match run.status {
        RunStatus::Error => {
            info.has_error = true;
            info.blocks_schedule = run_blocks_schedule(run, transport);
            let exit_code = run.exit_code.unwrap_or(1);
            let pres = classify_run(run, exit_code, transport);
            info.error_action = pres.action;
            info.error_kind = Some(error_run_kind(run, transport));
            info.error_detail = run.summary_message.clone();
            info.error_exit_code = run.exit_code;
            info.wrong_password = matches!(pres.kind, ResticFailureKind::WrongPassword);
        }
        RunStatus::Warning => {
            info.unreadable_files = unreadable.cloned().unwrap_or_default();
            info.error_detail = run.summary_message.clone();
            info.error_exit_code = run.exit_code;
            if let Some(kind) = run.error_kind {
                if kind == ErrorKind::IncompleteSnapshot
                    && (run.exit_code == Some(3) || !info.unreadable_files.is_empty())
                {
                    info.error_action = Some(RecoveryAction::AddToExcludes);
                }
                info.error_kind = Some(kind);
            } else if run.exit_code == Some(3) || !info.unreadable_files.is_empty() {
                info.error_action = Some(RecoveryAction::AddToExcludes);
                info.error_kind = Some(ErrorKind::IncompleteSnapshot);
            } else if pending_forget {
                info.error_kind = Some(ErrorKind::RetentionPending);
            } else {
                info.error_kind = Some(ErrorKind::Unknown);
            }
        }
        _ => {}
    }
    info
}

/// Error code of a restore run: from its stats, or from the `error_kind: ` line of a legacy log;
/// `None` for a restore that did not fail.
pub fn restore_error_kind(run: &Run, log_lines: &[String]) -> Option<ErrorKind> {
    if run.status != RunStatus::Error {
        return None;
    }
    let kind = run.restore.as_ref().and_then(|s| s.error_kind).or_else(|| {
        log_lines
            .iter()
            .find_map(|l| split_timed_line(l).1.strip_prefix(ERROR_KIND_LINE))
            .and_then(ErrorKind::parse)
    });
    Some(kind.unwrap_or(ErrorKind::Unknown))
}

#[cfg(test)]
mod tests;
