// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic command construction, tolerant `--json` stream parsing, execution, and error mapping.

pub mod command_kinds;
pub mod gate;
pub mod install;
pub mod release;

use crate::clock::Clock;
use crate::destination::credentials::{BackendCredentials, BackendSecretSlot};
use crate::destination::sftp;
use crate::destination::sftp::SshFailure;
use crate::model::{CommandRecord, Destination, DestinationId, RunStats, RunStatus};
use crate::process::child_guard::ChildGuard;
use crate::process::child_registry::ChildRegistry;
use crate::provider::ResolvedRestic;
use crate::restic::gate::ResticBinaryGate;
use crate::run::log;
use crate::secrets::{SecretError, SecretStore, SecretValue};
use crate::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use kestic_i18n::messages::{Message, completed_message, dns_failed_message};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use thiserror::Error;
use time::OffsetDateTime;

/// Secret kind selector passed to `kestic secret get <dest-id> [kind]`.
pub const SECRET_KIND_REPO: &str = "repo";
pub use crate::destination::credentials::SECRET_KIND_REST;

/// Shared runtime dependencies required to execute `restic` commands cleanly.
#[derive(Clone, Copy)]
pub struct ResticRuntime<'a> {
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub secret_store: &'a dyn SecretStore,
    pub clock: &'a dyn Clock,
    pub cache_dir: Option<&'a Path>,
    /// The session's `$XDG_RUNTIME_DIR`: a connection check passes the repository password to
    /// restic in a private file below it, and refuses to run without it.
    pub runtime_dir: Option<&'a Path>,
    /// The ssh configuration file every ssh call reads instead of the user's
    /// (see [`crate::destination::sftp::KnownHostsPaths::ssh_config`]); `None` in the app.
    pub ssh_config: Option<&'a Path>,
}

impl ResticRuntime<'_> {
    /// Runs `spec` against `destination`, looking secrets up in the runtime's secret store.
    pub(crate) fn run<F>(
        &self,
        spec: &ResticCommandSpec,
        destination: &Destination,
        cancel: Option<&CancelHandle>,
        extra_env: &[(&str, &str)],
        on_event: F,
    ) -> Result<ResticExecutionResult, ResticRunError>
    where
        F: FnMut(&ResticStreamEvent) + Send,
    {
        run_restic(
            &spec.clone().with_ssh_config(self.ssh_config),
            destination,
            Some(self.secret_store),
            self.clock,
            cancel,
            extra_env,
            on_event,
        )
    }
}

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
    pub current_files: Vec<String>,
}

/// Parsed `message_type = "error"` line from `restic --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ResticErrorMessage {
    pub message: String,
    pub item: Option<String>,
    pub during: Option<String>,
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
    pub duration: Option<serde_json::Value>,
    pub data_size: Option<u64>,
    pub metadata_size: Option<u64>,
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
                snapshot_id: raw.snapshot_id,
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

    let stderr_lower = raw_stderr.to_lowercase();
    if is_append_only_refusal(&detail_lower, &stderr_lower) {
        return ErrorPresentation {
            status: RunStatus::Error,
            kind: ResticFailureKind::AppendOnly,
            action: None,
            raw_detail,
        };
    }

    match exit_code {
        0 => ErrorPresentation {
            status: RunStatus::Ok,
            kind: ResticFailureKind::None,
            action: None,
            raw_detail,
        },
        3 => {
            let stderr_lower = raw_stderr.to_lowercase();
            if is_append_only_refusal(&stderr_lower, &detail_lower) {
                ErrorPresentation {
                    status: RunStatus::Error,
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
        1 => classify_exit_1(transport, &detail_lower, &stderr_lower, raw_detail),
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
    raw_detail: Option<String>,
) -> ErrorPresentation {
    let kind = if detail_lower.contains("x509: certificate signed by unknown authority") {
        ResticFailureKind::CertificateUntrusted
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
    ErrorPresentation {
        status: RunStatus::Error,
        kind,
        action: None,
        raw_detail,
    }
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
    if stderr_lower.contains("append-only") || detail_lower.contains("append-only") {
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

/// Replaces any known secret values in `text` with `***REDACTED***`, also where restic wrote
/// them escaped inside a JSON message: the log view decodes those messages.
pub fn redact_secrets(text: &str, secrets: &[&str]) -> String {
    let mut forms: Vec<String> = Vec::with_capacity(secrets.len() * 2);
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        let escaped = go_json_escaped(secret);
        if escaped != *secret {
            forms.push(escaped);
        }
        forms.push((*secret).to_string());
    }
    // Longest first: a secret that contains a shorter one must not be cut apart before its turn.
    forms.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = text.to_string();
    for form in forms {
        out = out.replace(&form, "***REDACTED***");
    }
    out
}

/// `text` as Go's `encoding/json` writes it inside a JSON string (restic's `--json` output),
/// without the quotes: besides quotes, backslashes and control characters it escapes `<`, `>`,
/// `&`, U+2028 and U+2029.
fn go_json_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// Errors encountered before or while spawning a restic child process.
#[derive(Debug, Error)]
pub enum ResticRunError {
    #[error("failed to read repository secret: {0}")]
    Secret(#[from] SecretError),
    #[error("missing backend credential `{kind}` in secret store for destination `{destination}`")]
    MissingBackendSecret {
        destination: DestinationId,
        kind: String,
    },
    /// The destination's backend needs one of the credential variables `variables` entered in
    /// the destination itself, and none is (an `azure:` or `gs:` destination).
    #[error("destination `{destination}` needs one of these variables entered in it: {variables}")]
    CredentialsNotEntered {
        destination: DestinationId,
        variables: String,
    },
    #[error("failed to spawn restic command: {0}")]
    Io(#[from] std::io::Error),
}

/// Specification for running a restic command safely via `RESTIC_PASSWORD_COMMAND`.
#[derive(Debug, Clone)]
pub struct ResticCommandSpec {
    pub restic_binary: PathBuf,
    pub kestic_binary: PathBuf,
    pub destination_id: DestinationId,
    pub repository_uri: String,
    /// How restic reaches the destination (which error output can name ssh or a host key).
    pub transport: Transport,
    /// Backend options (`-o key=value`) after the repository: `sftp.args` for SFTP.
    pub backend_options: Vec<String>,
    pub subcommand_args: Vec<String>,
    /// Name prefixes of variables in the caller's environment restic must not see (inherited
    /// backend credentials and settings).
    pub backend_env_cleared_prefixes: Vec<&'static str>,
    /// Backend variables that are not secret (REST user name, S3 region).
    pub backend_env: Vec<(String, String)>,
    /// Backend credentials restic reads from the environment.
    pub backend_secret_slots: Vec<BackendSecretSlot>,
    pub low_priority: bool,
    pub json_output: bool,
    pub password_command_override: Option<String>,
    pub cache_dir: Option<PathBuf>,
    /// Bytes written to restic's standard input (`backup --stdin`); `None` gives restic no input.
    pub stdin: Option<Arc<[u8]>>,
}

impl ResticCommandSpec {
    /// Creates a new specification for running restic against `destination`.
    pub fn for_destination(
        restic_binary: impl Into<PathBuf>,
        kestic_binary: impl Into<PathBuf>,
        destination: &Destination,
        subcommand_args: Vec<String>,
    ) -> Self {
        Self {
            restic_binary: restic_binary.into(),
            kestic_binary: kestic_binary.into(),
            destination_id: destination.id.clone(),
            repository_uri: destination.kind.repository_uri(),
            transport: Transport::of(&destination.kind),
            backend_options: destination.kind.restic_backend_options(),
            subcommand_args,
            backend_env_cleared_prefixes: destination.kind.backend_env_cleared_prefixes(),
            backend_env: destination.kind.backend_plain_env(),
            backend_secret_slots: destination.kind.backend_secret_slots(),
            low_priority: true,
            json_output: true,
            password_command_override: None,
            cache_dir: None,
            stdin: None,
        }
    }

    /// Lets ssh read `config` instead of the user's configuration when restic reaches an SFTP
    /// destination (see [`crate::destination::sftp::KnownHostsPaths::ssh_config`]); other
    /// destinations are left as they are.
    #[must_use]
    pub fn with_ssh_config(mut self, config: Option<&Path>) -> Self {
        if self.transport == Transport::Sftp {
            self.backend_options = sftp::restic_options(config);
        }
        self
    }

    /// Sets an explicit `RESTIC_CACHE_DIR` for this command invocation.
    pub fn with_cache_dir(mut self, dir: Option<&Path>) -> Self {
        self.cache_dir = dir.map(Path::to_path_buf);
        self
    }

    /// Creates a specification for running `restic unlock` against `destination`.
    pub fn unlock(
        restic_binary: impl Into<PathBuf>,
        kestic_binary: impl Into<PathBuf>,
        destination: &Destination,
    ) -> Self {
        let mut spec = Self::for_destination(
            restic_binary,
            kestic_binary,
            destination,
            vec!["unlock".to_string()],
        );
        spec.low_priority = false;
        spec
    }

    /// Formats the command invocation for user inspection / clipboard.
    ///
    /// Never includes plaintext secrets.
    pub fn to_transparent_shell_command(&self) -> String {
        let mut parts = Vec::new();
        if let Some(input) = &self.stdin {
            parts.push("printf".to_string());
            parts.push("'%s'".to_string());
            parts.push(quote_shell(&String::from_utf8_lossy(input)));
            parts.push("|".to_string());
        }
        parts.extend(self.shell_assignments());
        if self.low_priority {
            parts.push("ionice".to_string());
            parts.push("-c".to_string());
            parts.push("3".to_string());
            parts.push("nice".to_string());
            parts.push("-n".to_string());
            parts.push("10".to_string());
        }

        parts.push(quote_shell(&self.restic_binary.to_string_lossy()));
        for arg in self.restic_argv() {
            parts.push(quote_shell(&arg));
        }
        parts.join(" ")
    }

    /// The variables restic needs besides its arguments, as shell assignments `NAME=value`: the
    /// password command, the plain backend settings, and every backend credential read through
    /// `kestic secret get <id> <name>` when the shell runs the line.
    pub fn shell_assignments(&self) -> Vec<String> {
        let pw_cmd = self
            .password_command_override
            .clone()
            .unwrap_or_else(|| format!("kestic secret get {}", self.destination_id));
        let mut parts = vec![format!("RESTIC_PASSWORD_COMMAND={}", quote_shell(&pw_cmd))];
        for (name, value) in &self.backend_env {
            parts.push(format!("{name}={}", quote_shell(value)));
        }
        for slot in &self.backend_secret_slots {
            parts.push(format!(
                "{}=\"$(kestic secret get {} {})\"",
                slot.env_name, self.destination_id, slot.kind
            ));
        }
        parts
    }

    /// Returns the argument vector passed directly to `restic`.
    pub fn restic_argv(&self) -> Vec<String> {
        let mut args = vec!["-r".to_string(), self.repository_uri.clone()];
        args.extend(self.backend_options.iter().cloned());
        if self.json_output && !self.subcommand_args.iter().any(|a| a == "--json") {
            args.push("--json".to_string());
        }
        args.extend(self.subcommand_args.iter().cloned());
        args
    }

    fn resolve_invocation(&self) -> (PathBuf, Vec<String>) {
        let restic_args = self.restic_argv();
        if !self.low_priority {
            return (self.restic_binary.clone(), restic_args);
        }

        let has_ionice = which::which("ionice").is_ok();
        let has_nice = which::which("nice").is_ok();

        match (has_ionice, has_nice) {
            (true, true) => {
                let mut args = vec![
                    "-c".to_string(),
                    "3".to_string(),
                    "nice".to_string(),
                    "-n".to_string(),
                    "10".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("ionice"), args)
            }
            (false, true) => {
                let mut args = vec![
                    "-n".to_string(),
                    "10".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("nice"), args)
            }
            (true, false) => {
                let mut args = vec![
                    "-c".to_string(),
                    "3".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("ionice"), args)
            }
            (false, false) => (self.restic_binary.clone(), restic_args),
        }
    }
}

/// A recorded restic invocation split back into its parts: the inverse of the low-priority
/// wrapper `ionice -c 3 [nice -n 10] <restic>` / `nice -n 10 <restic>` that
/// [`ResticCommandSpec`] adds when it runs restic, and of `-r <repo> [-o <option>…] [--json]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedInvocation {
    pub restic_binary: String,
    pub low_priority: bool,
    pub json_output: bool,
    pub subcommand_args: Vec<String>,
}

/// Splits a recorded `executable` + `args` (history `CommandRecord`) into a [`RecordedInvocation`].
pub fn parse_recorded_invocation(executable: &str, args: &[String]) -> RecordedInvocation {
    let tokens: Vec<&str> = std::iter::once(executable)
        .chain(args.iter().map(String::as_str))
        .collect();
    let is_program = |token: Option<&&str>, name: &str| {
        token.is_some_and(|t| Path::new(t).file_name().is_some_and(|n| n == name))
    };
    let mut i = 0;
    let mut low_priority = false;
    if is_program(tokens.get(i), "ionice")
        && tokens.get(i + 1) == Some(&"-c")
        && tokens.len() > i + 3
    {
        i += 3;
        low_priority = true;
    }
    if is_program(tokens.get(i), "nice") && tokens.get(i + 1) == Some(&"-n") && tokens.len() > i + 3
    {
        i += 3;
        low_priority = true;
    }
    let restic_binary = tokens.get(i).copied().unwrap_or(executable).to_string();
    let mut rest = tokens.get(i + 1..).unwrap_or(&[]);
    if rest.first() == Some(&"-r") && rest.len() >= 2 {
        rest = &rest[2..];
    }
    while rest.first() == Some(&"-o") && rest.len() >= 2 {
        rest = &rest[2..];
    }
    let json_output = rest.first() == Some(&"--json");
    if json_output {
        rest = &rest[1..];
    }
    RecordedInvocation {
        restic_binary,
        low_priority,
        json_output,
        subcommand_args: rest.iter().map(|s| (*s).to_string()).collect(),
    }
}

pub fn quote_shell(raw: &str) -> String {
    // `try_quote` refuses a NUL byte; single quotes with every `'` escaped keep the rest inert.
    shlex::try_quote(raw).map_or_else(
        |_| format!("'{}'", raw.replace('\'', "'\\''")),
        |cow| cow.into_owned(),
    )
}

/// Handle allowing another thread to request graceful cancellation (`SIGTERM`).
#[derive(Debug, Clone, Default)]
pub struct CancelHandle {
    cancelled: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
}

/// Clears the child pid of a [`CancelHandle`] when dropped, also on an early return or a panic.
struct PidRegistration<'a>(Option<&'a CancelHandle>);

impl Drop for PidRegistration<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            handle.set_pid(None);
        }
    }
}

impl CancelHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks the run cancelled and sends `SIGTERM` if the child process is currently running.
    /// A process gets one `SIGTERM` only, also when the daemon stops it as well: a second one
    /// could cut short restic's own clean-up.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let pid_opt = *self.child_pid.lock_unpoisoned();
        if let Some(pid) = pid_opt {
            // If `ionice`/`nice` wrapped `restic`, the registry signals the direct children too.
            ChildRegistry::global().terminate(pid);
        }
    }

    /// Returns `true` if cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn set_pid(&self, pid: Option<u32>) {
        let mut guard = self.child_pid.lock_unpoisoned();
        *guard = pid;
    }
}

/// Sends `SIGTERM` to the children of `pid` (restic behind a wrapper) and to `pid` itself.
pub(crate) fn send_sigterm_to_tree(pid: u32) {
    send_signal_to_tree(pid, "-TERM");
}

/// Sends `SIGTERM` to the process group led by `pid` (a process started with its own group) and
/// to the direct children of `pid`, which may have a group of their own (restic starts `rclone`
/// so).
pub(crate) fn send_sigterm_to_group(pid: u32) {
    send_signal_to_group(pid, "-TERM");
}

/// Like [`send_sigterm_to_group`] with `SIGKILL`, for processes that ignored `SIGTERM`.
pub(crate) fn send_sigkill_to_group(pid: u32) {
    send_signal_to_group(pid, "-KILL");
}

fn send_signal_to_group(pid: u32, signal: &str) {
    let _ = Command::new("kill")
        .args([signal, "--", &format!("-{pid}")])
        .status();
    send_signal_to_tree(pid, signal);
}

fn send_signal_to_tree(pid: u32, signal: &str) {
    // `nice`/`ionice` exec into restic directly on Linux (`execve`), so `pid` IS restic,
    // but signalling its children (`pkill -P <pid>`) first handles wrapper shells too.
    let _ = Command::new("pkill")
        .args([signal, "-P", &pid.to_string()])
        .status();
    let _ = Command::new("kill")
        .args([signal, &pid.to_string()])
        .status();
}

/// Removes the password and repository file restic would take from the caller's environment:
/// restic refuses a password file next to Kestic's password and a repository file next to `-r`,
/// so inherited ones would make every call fail. Also removes the inherited TLS client
/// certificate and CA certificate, which would send a key to, or trust, a server the user did
/// not set up for this destination; a generic destination can set them itself.
pub(crate) fn remove_inherited_restic_access(cmd: &mut Command) {
    for name in INHERITED_RESTIC_ACCESS {
        cmd.env_remove(name);
    }
}

/// The variables [`remove_inherited_restic_access`] removes.
pub(crate) const INHERITED_RESTIC_ACCESS: [&str; 5] = [
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_REPOSITORY_FILE",
    "RESTIC_TLS_CLIENT_CERT",
    "RESTIC_CACERT",
];

/// Result of executing a restic command via [`run_restic`].
#[derive(Debug, Clone)]
pub struct ResticExecutionResult {
    pub exit_code: i32,
    pub cancelled: bool,
    pub presentation: ErrorPresentation,
    pub stats: Option<RunStats>,
    pub command_record: CommandRecord,
    pub log_lines: Vec<String>,
    /// When each line of `log_lines` was read.
    pub log_times: Vec<OffsetDateTime>,
    pub errors: Vec<ResticErrorMessage>,
    /// The first stdout line holding a JSON array (`restic snapshots --json`), before
    /// redaction: replacing a secret that happens to equal a tag, host name or key would change
    /// the data. It is only parsed, never logged.
    pub stdout_json_array: Option<UnredactedLine>,
}

impl ResticExecutionResult {
    /// The log lines as a log file holds them, each with the time it was read (a line without
    /// a recorded time stays as it is).
    pub fn timed_log_lines(&self) -> Vec<String> {
        self.log_lines
            .iter()
            .enumerate()
            .map(|(i, line)| match self.log_times.get(i) {
                Some(at) => log::timed_line(*at, line),
                None => line.clone(),
            })
            .collect()
    }
}

/// A restic output line before redaction; its `Debug` output leaves the text out, so it never
/// reaches a log through `{:?}`.
#[derive(Clone, PartialEq, Eq)]
pub struct UnredactedLine(pub String);

impl std::fmt::Debug for UnredactedLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnredactedLine(..)")
    }
}

struct ResolvedRunSecrets {
    backend: BackendCredentials,
    repo_password_for_redaction: Option<SecretValue>,
}

/// Refuses to start restic for `destination` when its backend needs a credential variable
/// entered in the destination and none is (with the secret values in `backend`): restic would
/// otherwise log in with credentials it finds on the machine.
pub fn refuse_credentials_not_entered(
    destination: &Destination,
    backend: &BackendCredentials,
) -> Result<(), ResticRunError> {
    match destination.kind.missing_credential_variables(backend) {
        Some(variables) => Err(ResticRunError::CredentialsNotEntered {
            destination: destination.id.clone(),
            variables,
        }),
        None => Ok(()),
    }
}

fn resolve_restic_secrets(
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
) -> Result<ResolvedRunSecrets, ResticRunError> {
    let mut backend = BackendCredentials::none();
    let mut repo_password_for_redaction: Option<SecretValue> = None;
    if let Some(store) = secret_store {
        if let Some(pw) = store.get_secret(destination.id.as_str(), SECRET_KIND_REPO)? {
            repo_password_for_redaction = Some(pw);
        }
        backend = BackendCredentials::load_stored(destination, store)?;
    }
    refuse_credentials_not_entered(destination, &backend)?;
    if secret_store.is_some()
        && let Some(kind) = backend.first_missing(&destination.kind)
    {
        return Err(ResticRunError::MissingBackendSecret {
            destination: destination.id.clone(),
            kind,
        });
    }
    Ok(ResolvedRunSecrets {
        backend,
        repo_password_for_redaction,
    })
}

struct PreparedCommand {
    cmd: Command,
    executable: String,
    args: Vec<String>,
    env_keys: Vec<String>,
}

/// Sets the cache directory and the backend variables of `spec` (credentials from `backend`) on
/// `cmd`; returns the names of the variables set so a command record can list them without
/// values.
pub(crate) fn apply_backend_env(
    cmd: &mut Command,
    spec: &ResticCommandSpec,
    backend: &BackendCredentials,
) -> Result<Vec<String>, SecretError> {
    let mut env_keys = Vec::new();
    if !spec.backend_env_cleared_prefixes.is_empty() {
        for (name, _) in std::env::vars_os() {
            let bytes = name.as_encoded_bytes();
            if spec
                .backend_env_cleared_prefixes
                .iter()
                .any(|prefix| bytes.starts_with(prefix.as_bytes()))
            {
                cmd.env_remove(&name);
            }
        }
    }
    for (name, value) in &spec.backend_env {
        cmd.env(name, value);
        env_keys.push(name.clone());
    }
    env_keys.extend(backend.apply_env(cmd, &spec.backend_secret_slots)?);
    // Set last, so a variable of a generic destination cannot move Kestic's own cache.
    if let Some(ref cache_dir) = spec.cache_dir {
        cmd.env("RESTIC_CACHE_DIR", cache_dir);
        env_keys.push("RESTIC_CACHE_DIR".to_string());
    }
    Ok(env_keys)
}

fn build_restic_command(
    spec: &ResticCommandSpec,
    backend: &BackendCredentials,
    extra_env: &[(&str, &str)],
) -> Result<PreparedCommand, ResticRunError> {
    let pw_command = spec.password_command_override.clone().unwrap_or_else(|| {
        format!(
            "{} secret get {}",
            quote_shell(&spec.kestic_binary.to_string_lossy()),
            spec.destination_id
        )
    });

    let (executable, args) = spec.resolve_invocation();
    let mut cmd = Command::new(&executable);
    let stdin = if spec.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    cmd.args(&args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("RESTIC_PASSWORD_COMMAND", &pw_command);
    remove_inherited_restic_access(&mut cmd);

    let mut env_keys = vec!["RESTIC_PASSWORD_COMMAND".to_string()];

    env_keys.extend(apply_backend_env(&mut cmd, spec, backend)?);
    for (k, v) in extra_env {
        cmd.env(k, v);
        env_keys.push((*k).to_string());
    }

    Ok(PreparedCommand {
        cmd,
        executable: executable.to_string_lossy().into_owned(),
        args,
        env_keys,
    })
}

/// What a restic call wrote, collected while it runs.
#[derive(Default)]
struct StreamLog {
    lines: Vec<String>,
    times: Vec<OffsetDateTime>,
    stderr_lines: Vec<String>,
    stats: Option<RunStats>,
    errors: Vec<ResticErrorMessage>,
    exit_error: Option<String>,
    stdout_json_array: Option<UnredactedLine>,
}

/// Sends every line of `stream` with the time it was read to `tx`, marked as stdout or stderr.
fn send_lines(
    stream: impl std::io::Read,
    is_stdout: bool,
    clock: &dyn Clock,
    tx: &mpsc::Sender<(bool, OffsetDateTime, String)>,
) {
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        if tx.send((is_stdout, clock.now_utc(), line)).is_err() {
            break;
        }
    }
}

fn handle_stream_line<F>(
    line: &str,
    secrets_to_redact: &[&str],
    is_stdout: bool,
    log: &mut StreamLog,
    on_event: &mut F,
) -> String
where
    F: FnMut(&ResticStreamEvent),
{
    let redacted = redact_secrets(line, secrets_to_redact);
    if let Ok(event) = parse_json_line(&redacted) {
        match &event {
            ResticStreamEvent::Summary(s) if is_stdout => log.stats = Some(s.clone()),
            ResticStreamEvent::Error(e) => log.errors.push(e.clone()),
            ResticStreamEvent::ExitError { message, .. } => {
                log.exit_error = Some(message.clone());
            }
            ResticStreamEvent::Summary(_)
            | ResticStreamEvent::Status(_)
            | ResticStreamEvent::VerboseStatus(_)
            | ResticStreamEvent::Unknown { .. } => {}
        }
        on_event(&event);
    }
    redacted
}

/// Executes `spec` with environment isolation (`RESTIC_PASSWORD_COMMAND`, `RESTIC_PASSWORD` unset).
///
/// If `secret_store` is provided, looks up the backend credentials of `destination` (REST
/// password, S3 keys) and passes them as environment variables (never as arguments).
pub fn run_restic<F>(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    on_event: F,
) -> Result<ResticExecutionResult, ResticRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(spec, &access, on_event, StdoutSink::Log)
}

/// Like [`run_restic`], but hands every stdout line unredacted to `on_line` instead of logging
/// and parsing it: the lines are data (file names of a snapshot) that redaction would change
/// and that must never reach a log. Errors and `exit_error` still come from stderr.
pub(crate) fn run_restic_streaming(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, ResticRunError> {
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(spec, &access, |_| {}, StdoutSink::Data(on_line))
}

/// Like [`run_restic_streaming`], but hands stdout to `read` as one reader, for output that is
/// not split into lines (`find --json` prints one JSON array, possibly very long). Whatever
/// `read` leaves unread is drained, so restic never blocks on a full pipe.
pub(crate) fn run_restic_reading(
    spec: &ResticCommandSpec,
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
    clock: &dyn Clock,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    read: &mut dyn FnMut(&mut dyn BufRead),
) -> Result<ResticExecutionResult, ResticRunError> {
    let access = RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    };
    run_restic_with(spec, &access, |_| {}, StdoutSink::Reader(read))
}

/// What a restic call reaches and how it can be cancelled.
struct RunAccess<'a> {
    destination: &'a Destination,
    secret_store: Option<&'a dyn SecretStore>,
    clock: &'a dyn Clock,
    cancel: Option<&'a CancelHandle>,
    extra_env: &'a [(&'a str, &'a str)],
}

/// Where the stdout lines of a restic call go.
enum StdoutSink<'a> {
    /// Redacted into the log and parsed as events.
    Log,
    /// Unredacted to the caller only.
    Data(&'a mut dyn FnMut(&str)),
    /// Unredacted to the caller only, as one reader.
    Reader(&'a mut dyn FnMut(&mut dyn BufRead)),
}

fn run_restic_with<F>(
    spec: &ResticCommandSpec,
    access: &RunAccess<'_>,
    mut on_event: F,
    mut sink: StdoutSink<'_>,
) -> Result<ResticExecutionResult, ResticRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    let RunAccess {
        destination,
        secret_store,
        clock,
        cancel,
        extra_env,
    } = *access;
    let started_at = clock.now_utc();
    let secrets = resolve_restic_secrets(destination, secret_store)?;
    let mut prepared = build_restic_command(spec, &secrets.backend, extra_env)?;

    let mut secrets_to_redact: Vec<&str> = Vec::new();
    if let Some(s) = secrets.repo_password_for_redaction.as_ref() {
        secrets_to_redact.push(s.as_str()?);
    }
    secrets_to_redact.extend(secrets.backend.redaction_values());

    // Held until restic has ended, so the app-managed binary is not replaced meanwhile; an
    // early return stops restic before the lease ends.
    let _lease = ResticBinaryGate::global().read_for(&spec.restic_binary);
    let mut child = ChildGuard::spawn(&mut prepared.cmd)?;
    // On an early return or a panic it is dropped before `child`, so the pid is forgotten
    // before the process is reaped and its pid can be reused.
    let registration = PidRegistration(cancel);
    let (stdin, stdout, stderr) = {
        let mut started = child.lock();
        if let Some(handle) = cancel {
            handle.set_pid(Some(started.id()));
            if handle.is_cancelled() {
                handle.cancel();
            }
        }
        (
            started.stdin.take(),
            started.stdout.take(),
            started.stderr.take(),
        )
    };

    let mut log = StreamLog::default();
    thread::scope(|scope| {
        // Written from its own thread, so a child that does not read cannot block the run; the
        // pipe closes when the input is written or the child has gone.
        if let (Some(mut pipe), Some(input)) = (stdin, spec.stdin.as_deref()) {
            scope.spawn(move || {
                use std::io::Write;
                // A child that ends early closes the pipe; its exit status tells what happened.
                let _ = pipe.write_all(input);
            });
        }
        let (tx, rx) = mpsc::channel::<(bool, OffsetDateTime, String)>();
        let stderr_tx = tx.clone();
        scope.spawn(move || {
            if let Some(err_stream) = stderr {
                send_lines(err_stream, false, clock, &stderr_tx);
            }
        });
        match (stdout, &mut sink) {
            (Some(mut out_stream), StdoutSink::Reader(read)) => {
                let mut reader = BufReader::new(&mut out_stream);
                read(&mut reader);
                // Unread output is dropped; reading errors end the drain like the end of the output.
                let _ = std::io::copy(&mut reader, &mut std::io::sink());
            }
            (Some(out_stream), StdoutSink::Data(on_line)) => {
                for line in BufReader::new(out_stream).lines().map_while(Result::ok) {
                    on_line(&line);
                }
            }
            (Some(out_stream), StdoutSink::Log) => {
                let stdout_tx = tx.clone();
                scope.spawn(move || send_lines(out_stream, true, clock, &stdout_tx));
            }
            (None, _) => {}
        }
        drop(tx);
        // Lines of stdout and stderr in the order restic wrote them, each with the time it was
        // read.
        for (is_stdout, at, line) in rx {
            if is_stdout && log.stdout_json_array.is_none() && line.trim_start().starts_with('[') {
                log.stdout_json_array = Some(UnredactedLine(line.clone()));
            }
            let redacted = handle_stream_line(
                &line,
                &secrets_to_redact,
                is_stdout,
                &mut log,
                &mut on_event,
            );
            if !is_stdout {
                log.stderr_lines.push(redacted.clone());
            }
            log.lines.push(redacted);
            log.times.push(at);
        }
    });

    let status = child.wait();
    drop(registration);
    let status = status?;

    let finished_at = clock.now_utc();
    let duration_ms = crate::clock::elapsed_ms(started_at, finished_at);
    let exit_code = status.code().unwrap_or(130);
    let cancelled = cancel.is_some_and(CancelHandle::is_cancelled);

    let raw_stderr = log.stderr_lines.join("\n");
    let unreadable_items = log.errors.iter().filter_map(|e| e.item.clone()).collect();
    let mut presentation = classify_exit_for(
        Transport::of(&destination.kind),
        exit_code,
        log.exit_error.as_deref(),
        unreadable_items,
        &raw_stderr,
    );
    if cancelled {
        presentation.status = RunStatus::Cancelled;
        presentation.kind = ResticFailureKind::Cancelled;
        presentation.action = None;
    }

    Ok(ResticExecutionResult {
        exit_code,
        cancelled,
        presentation,
        stats: log.stats,
        command_record: CommandRecord {
            executable: prepared.executable,
            args: prepared.args,
            env_keys: prepared.env_keys,
            started_at,
            duration_ms,
            exit_code,
        },
        log_lines: log.lines,
        log_times: log.times,
        errors: log.errors,
        stdout_json_array: log.stdout_json_array,
    })
}

#[cfg(test)]
mod tests {
    use super::quote_shell;

    /// A value `shlex` cannot quote (a NUL byte) is still quoted so that a `'` in it cannot end
    /// the quotes in the shown command.
    #[test]
    fn quote_shell_escapes_quotes_when_shlex_refuses() {
        let quoted = quote_shell("x\u{0}';id;'");
        assert_eq!(quoted, "'x\u{0}'\\'';id;'\\'''");
    }
}
