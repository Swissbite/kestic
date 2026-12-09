// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic exit-code and error-text classification.

use crate::destination::sftp;
use crate::destination::sftp::SshFailure;
use crate::model::{RunStats, RunStatus};
use kestic_i18n::codes::ErrorKind;
use kestic_i18n::messages::{Message, completed_message, dns_failed_message};
use serde::Deserialize;

/// Action offered to the user for recoverable errors; a code from
/// `kestic-i18n`, re-exported for the restic error mapping.
pub use kestic_i18n::codes::RecoveryAction;

/// Classified restic outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResticFailureKind {
    None,
    Cancelled,
    IncompleteSnapshot {
        unreadable_items: Vec<String>,
    },
    DestinationUnreachable,
    DnsResolutionFailed,
    BackendAuthFailed,
    GenericFailure,
    RepositoryMissing,
    RepositoryLocked,
    AppendOnly,
    WrongPassword,
    /// SFTP: the server's host key is not in any `known_hosts` file.
    HostKeyUnknown,
    /// SFTP: a `known_hosts` file has another host key of the same type for the server.
    HostKeyChanged,
    /// HTTPS/TLS: the server's certificate is not trusted by the system.
    CertificateUntrusted,
    /// The snapshot ID no longer exists in the repository.
    SnapshotMissing,
    Unknown {
        exit_code: i32,
    },
}

impl ResticFailureKind {
    /// Whether this failure needs the user before any further scheduled run makes sense
    /// (e.g. exit 12 wrong password, exit 10 missing repository, rejected backend credentials). Other
    /// failures (e.g. disk full, unknown errors) are alerted at once but do not
    /// block the next regular slot.
    pub fn is_permanent(&self) -> bool {
        matches!(
            self,
            Self::WrongPassword
                | Self::RepositoryMissing
                | Self::BackendAuthFailed
                | Self::HostKeyUnknown
                | Self::HostKeyChanged
                | Self::CertificateUntrusted
        )
    }

    /// Stable, locale-independent error-kind code used in D-Bus DTOs (`error_kind`).
    ///
    /// DNS failures count as `destination_unreachable`, everything unrecognised as `unknown`;
    /// the raw restic/daemon text is carried separately as detail.
    pub fn error_kind(&self) -> ErrorKind {
        match self {
            Self::WrongPassword => ErrorKind::WrongPassword,
            Self::RepositoryMissing => ErrorKind::RepoMissing,
            Self::RepositoryLocked => ErrorKind::Locked,
            Self::AppendOnly => ErrorKind::AppendOnly,
            Self::DestinationUnreachable | Self::DnsResolutionFailed => {
                ErrorKind::DestinationUnreachable
            }
            Self::BackendAuthFailed => ErrorKind::AuthFailed,
            Self::HostKeyUnknown => ErrorKind::HostKeyUnknown,
            Self::HostKeyChanged => ErrorKind::HostKeyChanged,
            Self::CertificateUntrusted => ErrorKind::CertificateUntrusted,
            Self::SnapshotMissing => ErrorKind::SnapshotMissing,
            Self::IncompleteSnapshot { .. } => ErrorKind::IncompleteSnapshot,
            Self::Cancelled => ErrorKind::Cancelled,
            Self::None | Self::GenericFailure | Self::Unknown { .. } => ErrorKind::Unknown,
        }
    }

    /// One-sentence summary for notifications and the run history; finer than
    /// [`ErrorKind`] (DNS, «Completed», exit code of unknown errors).
    pub fn summary_message(&self) -> Message {
        match self {
            Self::None => completed_message(),
            Self::DnsResolutionFailed => dns_failed_message(),
            Self::Unknown { exit_code } => ErrorKind::Unknown.message(Some(*exit_code), false),
            other => other.error_kind().message(None, false),
        }
    }

    /// Canonical English summary; the translatable form is
    /// [`ResticFailureKind::summary_message`].
    pub fn default_summary(&self) -> String {
        self.summary_message().english()
    }
}

/// User-facing error metadata derived from exit code and stderr/`exit_error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorPresentation {
    pub status: RunStatus,
    pub kind: ResticFailureKind,
    pub action: Option<RecoveryAction>,
    pub raw_detail: Option<String>,
}

impl ErrorPresentation {
    /// Returns `raw_detail` when present, falling back to [`ResticFailureKind::default_summary`].
    pub fn detail_or_summary(&self) -> String {
        self.raw_detail
            .clone()
            .unwrap_or_else(|| self.kind.default_summary())
    }
}

/// Parsed `message_type = "status"` line from `restic backup --json`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ResticStatusMessage {
    pub percent_done: f64,
    pub total_files: Option<u64>,
    pub files_done: Option<u64>,
    pub total_bytes: Option<u64>,
    pub bytes_done: Option<u64>,
    pub seconds_elapsed: Option<u64>,
    pub seconds_remaining: Option<u64>,
    pub(crate) current_files: Vec<String>,
}

/// Parsed `message_type = "error"` line from `restic --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ResticErrorMessage {
    pub message: String,
    pub item: Option<String>,
    pub(super) during: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawSummaryMessage {
    files_new: u64,
    files_changed: u64,
    files_unmodified: u64,
    dirs_new: u64,
    dirs_changed: u64,
    dirs_unmodified: u64,
    data_added: u64,
    total_files_processed: u64,
    total_bytes_processed: u64,
    snapshot_id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawExitErrorMessage {
    code: Option<i32>,
    message: String,
}

/// Parsed `message_type = "verbose_status"` line from `restic backup -vv --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ResticVerboseStatusMessage {
    pub action: String,
    pub item: String,
    pub(super) duration: Option<serde_json::Value>,
    pub(crate) data_size: Option<u64>,
    pub(super) metadata_size: Option<u64>,
    pub total_files: Option<u64>,
}

/// Tolerant event representation for NDJSON lines emitted by `restic --json`.
#[derive(Debug, Clone, PartialEq)]
pub enum ResticStreamEvent {
    Status(ResticStatusMessage),
    VerboseStatus(ResticVerboseStatusMessage),
    Summary(RunStats),
    Error(ResticErrorMessage),
    ExitError { code: Option<i32>, message: String },
    Unknown { message_type: Option<String> },
}

/// Parses one JSON line emitted by `restic --json`, ignoring unknown fields/types.
pub fn parse_json_line(line: &str) -> Result<ResticStreamEvent, serde_json::Error> {
    let value: serde_json::Value = serde_json::from_str(line.trim())?;
    let msg_type = value
        .get("message_type")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);

    match msg_type.as_deref() {
        Some("status") => {
            let status: ResticStatusMessage = serde_json::from_value(value)?;
            Ok(ResticStreamEvent::Status(status))
        }
        Some("verbose_status") => {
            let vstatus: ResticVerboseStatusMessage = serde_json::from_value(value)?;
            Ok(ResticStreamEvent::VerboseStatus(vstatus))
        }
        Some("summary") => {
            let raw: RawSummaryMessage = serde_json::from_value(value)?;
            Ok(ResticStreamEvent::Summary(RunStats {
                files_new: raw.files_new,
                files_changed: raw.files_changed,
                files_unmodified: raw.files_unmodified,
                dirs_new: raw.dirs_new,
                dirs_changed: raw.dirs_changed,
                dirs_unmodified: raw.dirs_unmodified,
                data_added: raw.data_added,
                total_files_processed: raw.total_files_processed,
                total_bytes_processed: raw.total_bytes_processed,
                snapshot_id: raw
                    .snapshot_id
                    .and_then(|id| crate::snapshot::SnapshotId::parse(id).ok()),
            }))
        }
        Some("error") => {
            let err: ResticErrorMessage = serde_json::from_value(value)?;
            Ok(ResticStreamEvent::Error(err))
        }
        Some("exit_error") => {
            let err: RawExitErrorMessage = serde_json::from_value(value)?;
            Ok(ResticStreamEvent::ExitError {
                code: err.code,
                message: err.message,
            })
        }
        _ => Ok(ResticStreamEvent::Unknown {
            message_type: msg_type,
        }),
    }
}

/// How restic reaches a destination, as far as it decides what its error output can mean: only
/// an SFTP destination has lines of ssh and Kestic's own host key check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Sftp,
    Other,
}

impl Transport {
    pub fn of(kind: &crate::model::DestinationKind) -> Self {
        if matches!(kind, crate::model::DestinationKind::Sftp { .. }) {
            Self::Sftp
        } else {
            Self::Other
        }
    }
}

/// Maps restic exit code and error output of a destination that is not SFTP into
/// [`ErrorPresentation`].
pub fn classify_exit(
    exit_code: i32,
    exit_error_msg: Option<&str>,
    unreadable_items: Vec<String>,
    raw_stderr: &str,
) -> ErrorPresentation {
    classify_exit_for(
        Transport::Other,
        exit_code,
        exit_error_msg,
        unreadable_items,
        raw_stderr,
    )
}

/// Maps restic exit code and error output into [`ErrorPresentation`]. Lines of ssh and Kestic's
/// host key markers count only for [`Transport::Sftp`]: elsewhere they can only come from file
/// names or server texts.
pub fn classify_exit_for(
    transport: Transport,
    exit_code: i32,
    exit_error_msg: Option<&str>,
    unreadable_items: Vec<String>,
    raw_stderr: &str,
) -> ErrorPresentation {
    let raw_detail = exit_error_msg
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            let trimmed = raw_stderr.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });

    // restic only says the SFTP session ended; the reason is in the line of ssh.
    let sftp_failure = exit_code == 1 && transport == Transport::Sftp;
    // ssh's lines name a failure only when the SFTP session never started: after a login the
    // server's banner, shown with the same prefix, can say anything.
    // restic's own message, not its error lines, which carry file names: without the JSON
    // message it is restic's last line, after any line a file name with line breaks may have
    // added. ssh's lines are passed on by another thread of restic and may still follow it.
    let session_not_started = exit_error_msg.map_or_else(
        || {
            raw_stderr
                .lines()
                .rfind(|l| !l.trim().is_empty() && !l.starts_with("subprocess ssh: "))
                .is_some_and(|l| l.starts_with("Fatal: ") && l.contains(SFTP_SESSION_NOT_STARTED))
        },
        |msg| msg.contains(SFTP_SESSION_NOT_STARTED),
    );
    let ssh_failure = sftp::ssh_failure(raw_stderr).filter(|_| sftp_failure && session_not_started);
    let raw_detail = ssh_failure
        .as_ref()
        .map_or(raw_detail, |failure| Some(failure.line().to_string()));
    let detail_lower = raw_detail.as_deref().unwrap_or_default().to_lowercase();
    let ssh_kind = ssh_failure.map(|failure| match failure {
        SshFailure::KeyRejected(_) => ResticFailureKind::BackendAuthFailed,
        SshFailure::HostKeyVerificationFailed(_) => ResticFailureKind::HostKeyUnknown,
        SshFailure::HostKeyChanged(_) => ResticFailureKind::HostKeyChanged,
        SshFailure::SubsystemRefused(_) => ResticFailureKind::DestinationUnreachable,
    });
    if let Some(kind) = ssh_kind.or_else(|| {
        sftp_failure
            .then(|| host_key_failure(&detail_lower))
            .flatten()
    }) {
        return ErrorPresentation {
            status: RunStatus::Error,
            kind,
            action: None,
            raw_detail,
        };
    }

    let snapshot_missing_line = exit_error_msg
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                raw_stderr
                    .lines()
                    .rfind(|l| !l.trim().is_empty() && !l.starts_with("subprocess ssh: "))
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase()
            },
            str::to_lowercase,
        );

    let stderr_lower = raw_stderr.to_lowercase();

    match exit_code {
        0 if is_append_only_refusal(&stderr_lower, &detail_lower) => ErrorPresentation {
            status: RunStatus::Warning,
            kind: ResticFailureKind::AppendOnly,
            action: None,
            raw_detail,
        },
        0 => ErrorPresentation {
            status: RunStatus::Ok,
            kind: ResticFailureKind::None,
            action: None,
            raw_detail,
        },
        3 => {
            if unreadable_items.is_empty() && is_append_only_refusal(&stderr_lower, &detail_lower) {
                ErrorPresentation {
                    status: RunStatus::Warning,
                    kind: ResticFailureKind::AppendOnly,
                    action: None,
                    raw_detail,
                }
            } else {
                ErrorPresentation {
                    status: RunStatus::Warning,
                    kind: ResticFailureKind::IncompleteSnapshot { unreadable_items },
                    action: Some(RecoveryAction::AddToExcludes),
                    raw_detail,
                }
            }
        }
        10 => ErrorPresentation {
            status: RunStatus::Error,
            kind: ResticFailureKind::RepositoryMissing,
            action: None,
            raw_detail,
        },
        11 => ErrorPresentation {
            status: RunStatus::Error,
            kind: ResticFailureKind::RepositoryLocked,
            action: Some(RecoveryAction::UnlockRepository),
            raw_detail,
        },
        12 => ErrorPresentation {
            status: RunStatus::Error,
            kind: ResticFailureKind::WrongPassword,
            action: Some(RecoveryAction::UpdateStoredPassword),
            raw_detail,
        },
        1 => classify_exit_1(
            transport,
            &detail_lower,
            &stderr_lower,
            &snapshot_missing_line,
            raw_detail,
        ),
        other => ErrorPresentation {
            status: RunStatus::Error,
            kind: ResticFailureKind::Unknown { exit_code: other },
            action: None,
            raw_detail,
        },
    }
}

fn classify_exit_1(
    transport: Transport,
    detail_lower: &str,
    stderr_lower: &str,
    snapshot_missing_line: &str,
    raw_detail: Option<String>,
) -> ErrorPresentation {
    let kind = if detail_lower.contains("x509: certificate signed by unknown authority") {
        ResticFailureKind::CertificateUntrusted
    } else if is_snapshot_missing_message(snapshot_missing_line) {
        ResticFailureKind::SnapshotMissing
    } else if is_append_only_refusal(stderr_lower, detail_lower) {
        ResticFailureKind::AppendOnly
    } else if detail_lower.contains("no such host")
        || detail_lower.contains("temporary failure in name resolution")
        || detail_lower.contains("name or service not known")
        || detail_lower.contains("lookup ")
    {
        ResticFailureKind::DnsResolutionFailed
    } else if is_backend_auth_failure(detail_lower)
        || transport == Transport::Sftp && ssh_rejected_key(detail_lower)
    {
        ResticFailureKind::BackendAuthFailed
    } else if detail_lower.contains("connection refused")
        || detail_lower.contains("connection reset")
        || detail_lower.contains("connection closed")
        || detail_lower.contains("broken pipe")
        || detail_lower.contains("unexpected eof")
        || detail_lower.contains("use of closed network connection")
        || detail_lower.contains("network is unreachable")
        || detail_lower.contains("no route to host")
        || detail_lower.contains("i/o timeout")
        || detail_lower.contains("timed out")
        || detail_lower.contains("handshake timeout")
        || detail_lower.contains("context deadline exceeded")
        // ssh ended before the SFTP session started and named no login or host key
        // failure: the server was not reached.
        || transport == Transport::Sftp && detail_lower.contains(SFTP_SESSION_NOT_STARTED)
    {
        ResticFailureKind::DestinationUnreachable
    } else {
        ResticFailureKind::GenericFailure
    };
    let status = if kind == ResticFailureKind::AppendOnly {
        RunStatus::Warning
    } else {
        RunStatus::Error
    };
    ErrorPresentation {
        status,
        kind,
        action: None,
        raw_detail,
    }
}

/// Whether restic's own exit error / final stderr line reports a missing snapshot ID
/// (`no matching ID found` or `failed to load snapshot …` with a not-found backend cause),
/// without matching auth, permission, corruption, or network errors.
fn is_snapshot_missing_message(line_lower: &str) -> bool {
    let s = line_lower.trim();
    let s = s.strip_prefix("fatal: ").unwrap_or(s).trim_start();
    let s = s
        .strip_prefix("failed to find snapshot: ")
        .unwrap_or(s)
        .trim_start();
    if s.starts_with("no matching id found") {
        return true;
    }
    s.starts_with("failed to load snapshot ")
        && (s.ends_with(": no such file or directory")
            || s.ends_with(" does not exist")
            || s.ends_with("the specified key does not exist.")
            || s.ends_with("the specified key does not exist"))
}

/// Text Kestic records when its own host key check stops an SFTP run before restic starts
/// (see `DestinationError`); a run's error kind is read back from it.
pub(crate) const HOST_KEY_UNKNOWN_MARKER: &str = "unknown ssh host key of ";
/// See [`HOST_KEY_UNKNOWN_MARKER`].
pub(crate) const HOST_KEY_CHANGED_MARKER: &str = "ssh host key changed; the old entry is in ";

/// The host key failure a lowercase message of an SFTP destination names: Kestic's own check,
/// whose text starts the message, or a line of ssh (see [`ssh_lines`]). A marker elsewhere is
/// part of a file name or a server text.
fn host_key_failure(detail_lower: &str) -> Option<ResticFailureKind> {
    let detail = detail_lower.trim_start();
    let ssh_line = |test: &dyn Fn(&str) -> bool| ssh_lines(detail).any(test);
    if detail.starts_with(HOST_KEY_CHANGED_MARKER)
        || ssh_line(&|rest| {
            rest.starts_with("host key for") && rest.contains("has changed and you have requested")
        })
    {
        Some(ResticFailureKind::HostKeyChanged)
    } else if detail.starts_with(HOST_KEY_UNKNOWN_MARKER)
        || ssh_line(&|rest| rest.starts_with("host key verification failed"))
    {
        Some(ResticFailureKind::HostKeyUnknown)
    } else {
        None
    }
}

/// What restic says when ssh ended before the SFTP session started.
pub(crate) const SFTP_SESSION_NOT_STARTED: &str = "unable to start the sftp session";

/// The line of ssh that a lowercase message is: the detail of an ssh failure, and a run's
/// stored summary of one, is ssh's single line (restic starts it with `subprocess ssh: `).
/// restic's own output around a banner has more lines.
fn ssh_lines(detail_lower: &str) -> impl Iterator<Item = &str> {
    let detail = detail_lower.trim();
    (!detail.contains('\n'))
        .then(|| detail.strip_prefix("subprocess ssh: "))
        .flatten()
        .into_iter()
}

/// Whether a lowercase message is a line of ssh saying that the SFTP server refused the login,
/// as [`crate::destination::sftp::ssh_failure`] reads it.
fn ssh_rejected_key(detail_lower: &str) -> bool {
    ssh_lines(detail_lower).any(|rest| {
        rest.contains("permission denied (") || rest.contains("too many authentication failures")
    })
}

/// Whether restic's output shows that the destination refused `forget` or `prune` because it
/// only allows appending (e.g. `rest-server --append-only` returning 403 on `Remove(...)`).
fn is_append_only_refusal(stderr_lower: &str, detail_lower: &str) -> bool {
    if stderr_lower.contains("append-only mode") || detail_lower.contains("append-only mode") {
        return true;
    }
    let is_removal = stderr_lower.contains("remove(")
        || stderr_lower.contains("unable to remove")
        || detail_lower.contains("failed to remove one or more snapshots");
    let is_denied = stderr_lower.contains("403")
        || stderr_lower.contains("forbidden")
        || stderr_lower.contains("access denied")
        || stderr_lower.contains("immutable")
        || stderr_lower.contains("object lock");
    is_removal && is_denied
}

/// Whether the lowercase restic message says the backend rejected the login: HTTP 401/403 or
/// the S3 errors for a wrong access key or secret key.
fn is_backend_auth_failure(detail_lower: &str) -> bool {
    let text = without_locations(detail_lower);
    // A status code counts only as a word of its own, apart from surrounding punctuation:
    // ports (`:40312`), durations (`403.2ms`, `1.403s`), path parts (`/srv/403`) and ids in the
    // same message must not look like one.
    let status = text
        .split_whitespace()
        .filter(|word| !word.contains('/'))
        .map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .any(|token| token == "401" || token == "403");
    status
        || [
            "unauthorized",
            "forbidden",
            "authentication",
            "access denied",
            "signature we calculated does not match",
            "signaturedoesnotmatch",
            "access key id you provided does not exist",
            "invalidaccesskeyid",
        ]
        .iter()
        .any(|needle| text.contains(needle))
}

/// `message` without the places it names: quoted URLs (`Get "http://host/bucket/…"`) and
/// addresses (`127.0.0.1:9000`, `[fd00::403]:9000`). A bucket, path or host name there must not
/// read as a login error.
pub(crate) fn without_locations(message: &str) -> String {
    let unquoted: String = message
        .split('"')
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, part)| part)
        .collect::<Vec<_>>()
        .join(" ");
    unquoted
        .split_whitespace()
        .filter(|word| !is_location(word))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A URL, an IPv6 address or a `host:port` address.
fn is_location(word: &str) -> bool {
    let has_port = |w: &str| {
        w.trim_end_matches(':')
            .rsplit_once(':')
            .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
    };
    word.contains("://") || word.contains('[') || has_port(word)
}
