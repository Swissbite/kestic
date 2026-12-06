// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Error information of finished runs for state DTOs: whether an error blocks the schedule,
//! stable error-kind codes for the GUI (`error_kind`, locale independent), and the
//! unreadable-file list of incomplete snapshots (cached, never read from disk under the lock).
//!
//! The restic exit/text classification itself lives in `kestic_core::restic::classify_exit`
//! (keyword matching) and `ResticFailureKind::{is_permanent, error_kind}`; this module only
//! maps a stored [`Run`] onto it.

use crate::i18n::tr;
use kestic_core::config::AppConfig;
use kestic_core::model::{DestinationId, PendingReason, Run, RunStatus};
use kestic_core::restic::{
    ErrorPresentation, RecoveryAction, ResticFailureKind, ResticStreamEvent, Transport,
    classify_exit_for, parse_json_line,
};
use kestic_core::run::log::split_timed_line;
use kestic_i18n::codes::ErrorKind;

/// Error details of the last finished run of a backup.
pub(in crate::service) struct LastRunErrorInfo {
    pub(in crate::service) has_error: bool,
    /// Last run ended with a permanent error that blocks scheduled runs.
    pub(in crate::service) blocks_schedule: bool,
    pub(in crate::service) error_action: Option<RecoveryAction>,
    pub(in crate::service) error_kind: Option<ErrorKind>,
    pub(in crate::service) error_detail: Option<String>,
    pub(in crate::service) error_exit_code: Option<i32>,
    pub(in crate::service) wrong_password: bool,
    pub(in crate::service) unreadable_files: Vec<String>,
}

/// How restic reaches the destination `id`; a removed destination is not read as SFTP.
pub(in crate::service) fn destination_transport(
    config: &AppConfig,
    id: &DestinationId,
) -> Transport {
    config
        .destination(id)
        .map_or(Transport::Other, |d| Transport::of(&d.kind))
}

/// The action from the error table that fixes the error or warning of the finished `run`, as
/// its run detail offers it; `unreadable` are the files restic could not read.
pub(in crate::service) fn run_recovery_action(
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

/// Classifies the failure of `run`, which ended with `exit_code`, from its stored summary;
/// `transport` is that of its destination.
fn classify_run(run: &Run, exit_code: i32, transport: Transport) -> ErrorPresentation {
    let raw_detail = run.summary_message.as_deref().unwrap_or("");
    if run.error_kind == Some(ErrorKind::CertificateUntrusted)
        || raw_detail == tr(&ErrorKind::CertificateUntrusted.message(None, false))
    {
        return ErrorPresentation {
            status: RunStatus::Error,
            kind: ResticFailureKind::CertificateUntrusted,
            action: None,
            raw_detail: Some(raw_detail.to_string()),
        };
    }
    if run.error_kind == Some(ErrorKind::AppendOnly)
        || raw_detail == tr(&ErrorKind::AppendOnly.message(None, false))
    {
        return ErrorPresentation {
            status: RunStatus::Warning,
            kind: ResticFailureKind::AppendOnly,
            action: None,
            raw_detail: Some(raw_detail.to_string()),
        };
    }
    classify_exit_for(transport, exit_code, None, Vec::new(), raw_detail)
}

/// Whether `run` (the last finished backup run) ended with a **permanent** error that blocks
/// scheduled runs until fixed (Exit 12 wrong password, Exit 10 missing repository,
/// rejected backend credentials, see [`ResticFailureKind::is_permanent`]).
///
/// Transient failures (network/destination unreachable, DNS, lock / Exit 11), other errors
/// (e.g. disk full, unknown exit codes: the next regular slot runs again) and pre-start
/// availability failures (source unavailable, destination unreachable — recorded without exit
/// code) never block the schedule, also when they ended a manual run.
pub(in crate::service) fn run_blocks_schedule(run: &Run, transport: Transport) -> bool {
    if run.status != RunStatus::Error {
        return false;
    }
    let Some(exit_code) = run.exit_code else {
        return false;
    };
    classify_run(run, exit_code, transport).kind.is_permanent()
}

/// Error kind of an `Error` run (see [`ResticFailureKind::error_kind`]).
///
/// Runs without exit code failed before restic started; their cause is recorded in
/// `pending_reason` (source unavailable / destination unreachable), anything else is `unknown`.
pub(crate) fn error_run_kind(run: &Run, transport: Transport) -> ErrorKind {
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

/// Collects the unreadable items (`message_type: error` with `item`) from restic JSON log lines,
/// with or without the times they were read.
pub(crate) fn unreadable_items_from_lines<'a>(
    lines: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    lines
        .into_iter()
        .filter_map(|line| match parse_json_line(split_timed_line(line).1) {
            Ok(ResticStreamEvent::Error(err)) => err.item,
            _ => None,
        })
        .collect()
}

/// Builds the error info of `last_run`; `unreadable` is the cached unreadable-file list of that
/// run (no file I/O here: this runs under the `DaemonCore` lock).
pub(in crate::service) fn extract_last_run_error_info(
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
            } else if run.summary_message.as_deref()
                == Some(tr(&ErrorKind::AppendOnly.message(None, false)).as_str())
            {
                info.error_kind = Some(ErrorKind::AppendOnly);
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
