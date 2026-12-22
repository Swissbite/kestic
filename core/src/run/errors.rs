// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Error classification of finished runs: whether an error blocks the schedule, stable error-kind
//! codes (`ErrorKind`), recovery actions, unreadable-file extraction from logs, and restore error
//! code resolution.

use crate::config::AppConfig;
use crate::model::{DestinationId, Run, RunKind, RunStatus};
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

/// Error details extracted for `GetRunDetail`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDetailErrorInfo {
    pub error_action: Option<RecoveryAction>,
    pub error_kind: Option<ErrorKind>,
    pub error_raw_detail: Option<String>,
}

/// Converts a structured [`ErrorKind`] directly into its [`ErrorPresentation`] without inspecting
/// localized summary strings.
fn presentation_from_error_kind(
    kind: ErrorKind,
    exit_code: i32,
    unreadable_items: Vec<String>,
    raw_detail: Option<String>,
) -> ErrorPresentation {
    let (status, failure_kind, action) = match kind {
        ErrorKind::WrongPassword => (
            RunStatus::Error,
            ResticFailureKind::WrongPassword,
            Some(RecoveryAction::UpdateStoredPassword),
        ),
        ErrorKind::RepoMissing => (RunStatus::Error, ResticFailureKind::RepositoryMissing, None),
        ErrorKind::Locked => (
            RunStatus::Error,
            ResticFailureKind::RepositoryLocked,
            Some(RecoveryAction::UnlockRepository),
        ),
        ErrorKind::AppendOnly => (RunStatus::Warning, ResticFailureKind::AppendOnly, None),
        ErrorKind::DestinationUnreachable => (
            RunStatus::Error,
            ResticFailureKind::DestinationUnreachable,
            None,
        ),
        ErrorKind::AuthFailed => (RunStatus::Error, ResticFailureKind::BackendAuthFailed, None),
        ErrorKind::HostKeyUnknown => (RunStatus::Error, ResticFailureKind::HostKeyUnknown, None),
        ErrorKind::HostKeyChanged => (RunStatus::Error, ResticFailureKind::HostKeyChanged, None),
        ErrorKind::CertificateUntrusted => (
            RunStatus::Error,
            ResticFailureKind::CertificateUntrusted,
            None,
        ),
        ErrorKind::SnapshotMissing => (RunStatus::Error, ResticFailureKind::SnapshotMissing, None),
        ErrorKind::IncompleteSnapshot => (
            RunStatus::Warning,
            ResticFailureKind::IncompleteSnapshot { unreadable_items },
            Some(RecoveryAction::AddToExcludes),
        ),
        ErrorKind::Cancelled => (RunStatus::Cancelled, ResticFailureKind::Cancelled, None),
        ErrorKind::SourceUnavailable
        | ErrorKind::RetentionPending
        | ErrorKind::SecretStoreLocked
        | ErrorKind::ResticUnavailable
        | ErrorKind::PathNotInSnapshot
        | ErrorKind::InvalidTarget
        | ErrorKind::Unknown => (
            RunStatus::Error,
            ResticFailureKind::Unknown { exit_code },
            None,
        ),
    };
    ErrorPresentation {
        status,
        kind: failure_kind,
        action,
        raw_detail,
    }
}

/// The action from the error table that fixes the error or warning of finished `run`, as its run
/// detail offers it; `unreadable` are the files restic could not read.
pub fn run_recovery_action(
    run: &Run,
    transport: Transport,
    unreadable: &[String],
) -> Option<RecoveryAction> {
    let offers_action = run.status() == RunStatus::Error
        || (run.status() == RunStatus::Warning
            && if matches!(run.kind(), RunKind::Maintenance) {
                run.error_kind()
                    .is_some_and(|k| k != ErrorKind::IncompleteSnapshot)
                    || matches!(run.exit_code(), Some(11 | 12))
            } else {
                run.exit_code() == Some(3) || !unreadable.is_empty()
            });
    if !offers_action {
        return None;
    }
    if let Some(error_kind) = run.error_kind() {
        return presentation_from_error_kind(
            error_kind,
            run.exit_code().unwrap_or(1),
            unreadable.to_vec(),
            run.summary_message().map(str::to_owned),
        )
        .action;
    }
    classify_exit_for(
        transport,
        run.exit_code().unwrap_or(1),
        None,
        unreadable.to_vec(),
        "",
    )
    .action
}

/// Classifies the failure of `run`, which ended with `exit_code`, from its structured
/// `error_kind` or restic exit code; `transport` is that of its destination.
pub fn classify_run(run: &Run, exit_code: i32, transport: Transport) -> ErrorPresentation {
    if let Some(error_kind) = run.error_kind() {
        return presentation_from_error_kind(
            error_kind,
            exit_code,
            Vec::new(),
            run.summary_message().map(str::to_owned),
        );
    }
    let raw_detail = run.summary_message().unwrap_or("");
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
    if run.status() != RunStatus::Error {
        return false;
    }
    let Some(exit_code) = run.exit_code() else {
        return false;
    };
    classify_run(run, exit_code, transport).kind.is_permanent()
}

/// Whether a destination's latest maintenance run ended on an untrusted host key or TLS
/// certificate, which blocks scheduled maintenance until a run ends without it.
pub fn maintenance_run_blocks_schedule(run: &Run, transport: Transport) -> bool {
    run.status() == RunStatus::Error
        && matches!(
            error_run_kind(run, transport),
            ErrorKind::HostKeyUnknown | ErrorKind::HostKeyChanged | ErrorKind::CertificateUntrusted
        )
}

/// Error kind of an `Error` run.
pub fn error_run_kind(run: &Run, transport: Transport) -> ErrorKind {
    if let Some(kind) = run
        .error_kind()
        .or_else(|| run.restore().and_then(|s| s.error_kind))
    {
        return kind;
    }
    match run.exit_code() {
        Some(code) => classify_run(run, code, transport).kind.error_kind(),
        None => ErrorKind::Unknown,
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
    match run.status() {
        RunStatus::Error => {
            info.has_error = true;
            info.blocks_schedule = run_blocks_schedule(run, transport);
            let exit_code = run.exit_code().unwrap_or(1);
            let pres = classify_run(run, exit_code, transport);
            info.error_action = pres.action;
            info.error_kind = Some(error_run_kind(run, transport));
            info.error_detail = run.summary_message().map(str::to_owned);
            info.error_exit_code = run.exit_code();
            info.wrong_password = matches!(pres.kind, ResticFailureKind::WrongPassword);
        }
        RunStatus::Warning => {
            info.unreadable_files = unreadable.cloned().unwrap_or_default();
            info.error_detail = run.summary_message().map(str::to_owned);
            info.error_exit_code = run.exit_code();
            if let Some(kind) = run.error_kind() {
                if kind == ErrorKind::IncompleteSnapshot
                    && (run.exit_code() == Some(3) || !info.unreadable_files.is_empty())
                {
                    info.error_action = Some(RecoveryAction::AddToExcludes);
                }
                info.error_kind = Some(kind);
            } else if run.exit_code() == Some(3) || !info.unreadable_files.is_empty() {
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

/// Error code of a restore run: from the run itself, its stats, the `error_kind: ` line of a
/// legacy log, or its exit code; `None` for a restore that did not fail.
pub fn restore_error_kind(run: &Run, log_lines: &[String]) -> Option<ErrorKind> {
    if run.status() != RunStatus::Error {
        return None;
    }
    let kind = run
        .error_kind()
        .or_else(|| run.restore().and_then(|s| s.error_kind))
        .or_else(|| {
            log_lines
                .iter()
                .find_map(|l| split_timed_line(l).1.strip_prefix(ERROR_KIND_LINE))
                .and_then(ErrorKind::parse)
        })
        .or_else(|| {
            run.exit_code().map(|code| {
                if code == 3 {
                    ErrorKind::Unknown
                } else {
                    classify_exit_for(Transport::Other, code, None, Vec::new(), "")
                        .kind
                        .error_kind()
                }
            })
        });
    Some(kind.unwrap_or(ErrorKind::Unknown))
}

/// The recovery action for a failed restore run from its classified `error_kind` and exit code.
pub fn restore_error_action(kind: ErrorKind, exit_code: Option<i32>) -> Option<RecoveryAction> {
    if kind == ErrorKind::IncompleteSnapshot {
        return None;
    }
    presentation_from_error_kind(kind, exit_code.unwrap_or(1), Vec::new(), None).action
}

/// Computes `GetRunDetail` error code, recovery action, and raw detail without inspecting
/// localized summary strings.
pub fn run_detail_error_info(
    run: &Run,
    transport: Transport,
    unreadable_files: &[String],
) -> RunDetailErrorInfo {
    if !matches!(run.status(), RunStatus::Error | RunStatus::Warning) {
        return RunDetailErrorInfo {
            error_action: None,
            error_kind: None,
            error_raw_detail: None,
        };
    }
    if run.status() == RunStatus::Error
        || if matches!(run.kind(), RunKind::Maintenance) {
            run.error_kind()
                .is_some_and(|k| k != ErrorKind::IncompleteSnapshot)
                || matches!(run.exit_code(), Some(11 | 12))
        } else {
            run.exit_code() == Some(3) || !unreadable_files.is_empty()
        }
    {
        let error_action = run_recovery_action(run, transport, unreadable_files);
        let error_kind = Some(
            if run.status() == RunStatus::Error || matches!(run.kind(), RunKind::Maintenance) {
                error_run_kind(run, transport)
            } else {
                run.error_kind().unwrap_or(ErrorKind::IncompleteSnapshot)
            },
        );
        let raw_detail = if let Some(kind) = run.error_kind() {
            presentation_from_error_kind(
                kind,
                run.exit_code().unwrap_or(1),
                unreadable_files.to_vec(),
                run.summary_message().map(str::to_owned),
            )
            .raw_detail
        } else {
            classify_exit_for(
                transport,
                run.exit_code().unwrap_or(1),
                None,
                unreadable_files.to_vec(),
                "",
            )
            .raw_detail
        };
        RunDetailErrorInfo {
            error_action,
            error_kind,
            error_raw_detail: raw_detail,
        }
    } else if let Some(kind) = run.error_kind() {
        RunDetailErrorInfo {
            error_action: None,
            error_kind: Some(kind),
            error_raw_detail: None,
        }
    } else {
        RunDetailErrorInfo {
            error_action: None,
            error_kind: Some(ErrorKind::RetentionPending),
            error_raw_detail: None,
        }
    }
}

#[cfg(test)]
mod tests;
