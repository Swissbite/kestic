// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Error classification and retry-abort heuristics for destination probes.

use crate::keys::flow::is_write_refusal_error;
use crate::restic::{
    ErrorPresentation, ResticFailureKind, Transport, classify_exit, classify_exit_for,
    without_locations,
};

/// Whether a restic message says the S3 bucket does not exist; the repository address restic
/// repeats in its messages does not count (a bucket may be called `nosuchbucket`).
pub(super) fn is_missing_bucket(message: &str) -> bool {
    let text = without_locations(&message.to_lowercase());
    text.contains("bucket does not exist") || text.contains("nosuchbucket")
}

/// How a probe sees restic's result: like a run, except that a missing S3 bucket means «no
/// repository yet» (`init` creates the bucket).
pub(super) fn classify_probe(
    transport: Transport,
    exit_code: i32,
    exit_error_msg: Option<&str>,
    raw_stderr: &str,
) -> ErrorPresentation {
    let mut presentation =
        classify_exit_for(transport, exit_code, exit_error_msg, Vec::new(), raw_stderr);
    if exit_code == 1 && is_missing_bucket(&presentation.detail_or_summary()) {
        presentation.kind = ResticFailureKind::RepositoryMissing;
    }
    if presentation.kind == ResticFailureKind::GenericFailure
        && let Some(rclone) = rclone_failure(exit_error_msg, raw_stderr)
    {
        return rclone;
    }
    presentation
}

/// When restic reports only that rclone ended («error talking HTTP to rclone»), the reason is in
/// rclone's own lines (`rclone: … CRITICAL: …`): their classification, if it names a cause.
fn rclone_failure(exit_error_msg: Option<&str>, raw_stderr: &str) -> Option<ErrorPresentation> {
    let restic_says_rclone_ended = exit_error_msg
        .unwrap_or(raw_stderr)
        .contains("error talking HTTP to rclone");
    if !restic_says_rclone_ended {
        return None;
    }
    raw_stderr
        .lines()
        .filter(|line| line.trim_start().starts_with("rclone:"))
        .map(|line| classify_exit(1, Some(line), Vec::new(), ""))
        .find(|p| p.kind != ResticFailureKind::GenericFailure)
}

/// Whether `error` (from [`conclusive_retry_error`]) says the server could not be reached, as
/// opposed to a refused login or a missing repository.
pub(super) fn is_connection_error(error: &str) -> bool {
    matches!(
        classify_probe(Transport::Other, 1, Some(error), "").kind,
        ResticFailureKind::DestinationUnreachable | ResticFailureKind::DnsResolutionFailed
    )
}

/// Extracts the trailing error reason from a restic retry stderr line
/// (`<op> returned error, retrying after <duration>: <error>`), ignoring `subprocess ...` lines.
pub(crate) fn retry_error_reason(line: &str) -> Option<&str> {
    // A line of ssh, such as the server's banner, is no retry of restic.
    if line.trim_start().starts_with("subprocess ") {
        return None;
    }
    // Only the trailing error is classified and reported; the random duration could look like an
    // HTTP status.
    line.split_once("retrying after ")
        .and_then(|(_, rest)| rest.split_once(": "))
        .map(|(_, error)| error)
}

/// The error of a restic line that announces a retry of an error that will not go away by
/// waiting: the backend rejected the login, the bucket does not exist, the server cannot be
/// reached, or the repository refused writes (e.g. HTTP 403/405).
pub(super) fn conclusive_retry_error(line: &str) -> Option<&str> {
    let error = retry_error_reason(line)?;
    (matches!(
        classify_probe(Transport::Other, 1, Some(error), "").kind,
        ResticFailureKind::BackendAuthFailed
            | ResticFailureKind::RepositoryMissing
            | ResticFailureKind::DestinationUnreachable
            | ResticFailureKind::DnsResolutionFailed
    ) || is_write_refusal_error(error))
    .then_some(error)
}

#[cfg(test)]
mod tests;
