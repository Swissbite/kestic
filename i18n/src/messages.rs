// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The single mapping from language-independent codes ([`crate::codes`]) to English msgids
//! (`docs/spec/dbus-api.md`).
//!
//! `core` never translates: it returns a [`Message`] (msgid + `%1`… arguments). The daemon (tray,
//! notifications, run history) and the GUI translate it with their own i18n in their own
//! language, both from `po/de/kestic.po`. Every msgid is wrapped in [`i18n_noop`] so
//! `xgettext --keyword=i18n_noop:1` extracts it.

use crate::codes::{
    BlockedReason, BlockingKind, ConnectionNoteCode, ConnectionTestCode, ErrorKind,
    InterruptionReason, OverallStatusKind, PendingReasonCode, RecoveryAction, ResticInstallCode,
    ResticInstallOutcome, ResticInstallPhase, ResticPathProblem, ResticStatusCode, RestoreNoteCode,
    RestoreOutcome, RestoreTargetCode, RunKindCode, RunProgressPhase, ServiceErrorCode, SkipReason,
    SourceStatus, code_enum,
};

/// Marks `msgid` for extraction (`xgettext --keyword=i18n_noop:1`) without translating it.
pub const fn i18n_noop(msgid: &'static str) -> &'static str {
    msgid
}

/// Marks a singular and plural msgid pair for extraction (`xgettext --keyword=i18np_noop:1,2`)
/// without translating it.
const fn i18np_noop(singular: &'static str, plural: &'static str) -> (&'static str, &'static str) {
    (singular, plural)
}

/// Pattern of a percentage: the place of the number and the percent sign differ between
/// languages («25%», «25 %»), so the catalog holds it, as in KDE's own catalogs.
pub const PERCENT_PATTERN: &str = i18n_noop("%1%");

/// A backup run that failed, with the name of the backup: the title of the notification and
/// what a screen reader announces in the window.
pub const BACKUP_FAILED: &str = i18n_noop("%1: Backup failed");

/// A maintenance run that failed, with the name of the destination: the title of the
/// notification and what a screen reader announces in the window.
pub const MAINTENANCE_FAILED: &str = i18n_noop("%1: Maintenance failed");

/// Refusal of a REST address with a user name or password in it: they would stand in the config
/// and in restic's arguments, so they belong in the form's own fields.
pub const REST_ADDRESS_WITH_LOGIN: &str = i18n_noop(
    "The address must not contain a user name or password. Enter them in the ‘Username’ and ‘Server password’ fields.",
);

/// Refusal of an SFTP path with a `..` folder in it: with symbolic links on the server it may
/// lead elsewhere than it reads, so two destinations could share one repository unnoticed.
pub const SFTP_PATH_WITH_PARENT: &str = i18n_noop(
    "The path must not contain ‘..’ as a folder name. Enter the path to the repository without it.",
);

/// Message shown when an SFTP destination path is not writable, hinting that SFTP servers such as
/// Synology expose shared folders rather than volume paths.
pub fn sftp_not_writable_message() -> Message {
    Message::new(i18n_noop(
        "The folder on the server is not writable. SFTP servers such as Synology show only shared folders (/<share>/… instead of /volume1/…).",
    ))
}

/// An argument of a [`Message`]: text as it is, or a percentage that each side formats for its
/// own language with [`PERCENT_PATTERN`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageArg {
    Text(String),
    Percent(u8),
}

/// The plural side of a [`Message`] whose form depends on a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluralForm {
    /// English plural msgid; [`Message::msgid`] holds the singular.
    pub msgid_plural: &'static str,
    /// The count that picks the form and fills `%1`.
    pub n: u64,
}

/// Translatable text: English msgid with `%1`… placeholders and their arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub msgid: &'static str,
    pub args: Vec<MessageArg>,
    /// Set for a text with singular and plural: `%1` is the count, `args` fill `%2`….
    pub plural: Option<PluralForm>,
}

impl Message {
    /// Message without placeholders.
    pub fn new(msgid: &'static str) -> Self {
        Self {
            msgid,
            args: Vec::new(),
            plural: None,
        }
    }

    /// Message in the singular or plural form of `forms` (from [`i18np_noop`]) for `n`; `%1` is
    /// `n`.
    fn plural(forms: (&'static str, &'static str), n: u64) -> Self {
        Self::plural_with_args(forms, n, &[])
    }

    /// Message in the singular or plural form of `forms` (from [`i18np_noop`]) for `n`; `%1` is
    /// `n` and `args` fill `%2`….
    fn plural_with_args(forms: (&'static str, &'static str), n: u64, args: &[&str]) -> Self {
        Self {
            msgid: forms.0,
            args: args
                .iter()
                .map(|a| MessageArg::Text((*a).to_string()))
                .collect(),
            plural: Some(PluralForm {
                msgid_plural: forms.1,
                n,
            }),
        }
    }

    /// Message whose `%1`… placeholders are filled from `args`.
    pub fn with_args(msgid: &'static str, args: &[&str]) -> Self {
        Self {
            msgid,
            args: args
                .iter()
                .map(|a| MessageArg::Text((*a).to_string()))
                .collect(),
            plural: None,
        }
    }

    /// Adds `percent` as the next argument.
    #[must_use]
    fn with_percent(mut self, percent: u8) -> Self {
        self.args.push(MessageArg::Percent(percent));
        self
    }

    /// The arguments as text, percentages formatted by `format_percent`.
    pub fn rendered_args(&self, format_percent: impl Fn(u8) -> String) -> Vec<String> {
        self.args
            .iter()
            .map(|arg| match arg {
                MessageArg::Text(text) => text.clone(),
                MessageArg::Percent(p) => format_percent(*p),
            })
            .collect()
    }

    /// Untranslated English text (msgid with substituted arguments), for logs and fallbacks.
    pub fn english(&self) -> String {
        let args = self.rendered_args(english_percent);
        match self.plural {
            Some(PluralForm { msgid_plural, n }) => {
                let template = if n == 1 { self.msgid } else { msgid_plural };
                let mut all = vec![n.to_string()];
                all.extend(args);
                substitute_placeholders(template, &all)
            }
            None => substitute_placeholders(self.msgid, &args),
        }
    }
}

/// `percent` in English («25%»).
pub fn english_percent(percent: u8) -> String {
    substitute_placeholders(PERCENT_PATTERN, &[percent.to_string()])
}

/// Single-pass `%1`..`%9` substitution (a `%` not followed by a used digit stays as it is).
pub fn substitute_placeholders(template: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%'
            && let Some(digit) = chars.peek().and_then(|d| d.to_digit(10))
            && digit > 0
            && let Some(arg) = args.get(digit as usize - 1)
        {
            out.push_str(arg);
            chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

/// Text shown to the user: either a translatable message or raw data (restic or system
/// error detail), which is shown as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiText {
    Message(Message),
    Raw(String),
}

/// Rounds a percentage to a whole number from 0 to 100; `NaN` becomes 0.
pub fn rounded_percent(value: f64) -> u8 {
    // A float has no checked conversion to an integer, so the whole number is found by
    // comparison instead of a cast.
    let rounded = value.round();
    (0..=100u8)
        .rev()
        .find(|&p| f64::from(p) <= rounded)
        .unwrap_or(0)
}

impl ErrorKind {
    /// Cause of a failed run or a run with warning. `exit_code` only matters for `unknown`
    /// errors; an `unknown` warning is «Backed up with warning».
    pub fn message(self, exit_code: Option<i32>, is_warning: bool) -> Message {
        let msgid = match self {
            Self::WrongPassword => i18n_noop("Saved password does not match"),
            Self::RepoMissing => i18n_noop("Repository is missing"),
            Self::Locked => i18n_noop("Repository is locked"),
            Self::DestinationUnreachable => i18n_noop("Destination unreachable"),
            Self::SourceUnavailable => i18n_noop("Source unavailable"),
            Self::AuthFailed => i18n_noop("Login to the destination failed"),
            Self::IncompleteSnapshot => {
                i18n_noop("Backed up – except some files that Kestic could not read.")
            }
            Self::RetentionPending => i18n_noop("Backed up, retention not applied yet"),
            Self::AppendOnly => i18n_noop(
                "The destination only allows appending. Retention cannot remove old snapshots here.",
            ),
            Self::Cancelled => i18n_noop("Cancelled by user"),
            Self::SecretStoreLocked => i18n_noop(
                "The password store (KWallet) is locked. Kestic cannot access the destinations.",
            ),
            Self::ResticUnavailable => i18n_noop("restic is unavailable or too old."),
            Self::HostKeyUnknown => i18n_noop("Unknown server"),
            Self::HostKeyChanged => {
                i18n_noop("The server identifies itself differently than before")
            }
            Self::CertificateUntrusted => i18n_noop(
                "The server’s certificate is not trusted. Install the server’s certificate authority in the system.",
            ),
            Self::PathNotInSnapshot => {
                i18n_noop("The chosen folder does not exist in the snapshot")
            }
            Self::SnapshotMissing => i18n_noop("The snapshot no longer exists at the destination"),
            Self::InvalidTarget => i18n_noop("This folder cannot be used for the restore"),
            Self::Unknown if is_warning => i18n_noop("Backed up with warning"),
            Self::Unknown => {
                return match exit_code {
                    Some(code) if code != 1 => Message::with_args(
                        i18n_noop("Unknown error (code %1)"),
                        &[&code.to_string()],
                    ),
                    _ => Message::new(i18n_noop("Backup command failed")),
                };
            }
        };
        Message::new(msgid)
    }
}

impl ErrorKind {
    /// Text of an error without run context: the message of the kind, for `unknown` the raw
    /// `detail` (English restic, system or daemon error text) when there is one, and for
    /// `invalid_target` the folder named in `detail`.
    pub fn text(self, detail: Option<&str>) -> UiText {
        match detail {
            Some(raw) if self == Self::Unknown && !raw.trim().is_empty() => {
                UiText::Raw(raw.to_string())
            }
            Some(path) if self == Self::InvalidTarget && !path.trim().is_empty() => {
                UiText::Message(Message::with_args(
                    i18n_noop("Cannot safely restore to %1. Choose ‘Into a new folder’ instead."),
                    &[path],
                ))
            }
            _ => UiText::Message(self.message(None, false)),
        }
    }
}

/// A different repository at the edited address; `detail` holds the short ID found and the short
/// ID expected, separated by a space.
pub fn other_repository_message(detail: &str) -> Message {
    match detail.split_once(' ') {
        Some((found, expected)) => Message::with_args(
            i18n_noop("There is a different repository at this address (ID %1, expected %2)."),
            &[found, expected],
        ),
        None => Message::new(i18n_noop(
            "There is a different repository at this address.",
        )),
    }
}

/// A destination whose backend needs one of the credential `variables` entered in it, and none
/// is: the form, the connection test and a refused run say the same.
pub fn credentials_not_entered_message(variables: &str) -> Message {
    Message::with_args(
        i18n_noop(
            "Enter one of these variables in this destination: %1. Kestic uses no other access data.",
        ),
        &[variables],
    )
}

/// How long ago something happened, `elapsed_secs` seconds before now: «just now», then whole
/// minutes, hours and days.
pub fn relative_time_message(elapsed_secs: i64) -> Message {
    if elapsed_secs < 60 {
        return Message::new(i18n_noop("just now"));
    }
    let minutes = elapsed_secs.unsigned_abs() / 60;
    if minutes < 60 {
        return Message::plural(i18np_noop("%1 minute ago", "%1 minutes ago"), minutes);
    }
    let hours = minutes / 60;
    if hours < 24 {
        return Message::plural(i18np_noop("%1 hour ago", "%1 hours ago"), hours);
    }
    Message::plural(i18np_noop("%1 day ago", "%1 days ago"), hours / 24)
}

/// A day near today, as a point in time is named relative to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NearDay {
    Yesterday,
    Today,
    Tomorrow,
}

/// `time` (`HH:MM`) on `day`: «today 12:00», «tomorrow 12:00», «yesterday 12:00».
pub fn near_day_time_message(day: NearDay, time: &str) -> Message {
    let msgid = match day {
        NearDay::Yesterday => i18n_noop("yesterday %1"),
        NearDay::Today => i18n_noop("today %1"),
        NearDay::Tomorrow => i18n_noop("tomorrow %1"),
    };
    Message::with_args(msgid, &[time])
}

/// `day` alone, as a heading of the rows of one day: «Today», «Yesterday», «Tomorrow».
pub fn near_day_message(day: NearDay) -> Message {
    Message::new(match day {
        NearDay::Yesterday => i18n_noop("Yesterday"),
        NearDay::Today => i18n_noop("Today"),
        NearDay::Tomorrow => i18n_noop("Tomorrow"),
    })
}

/// The next scheduled backup, `when` being its translated point in time: card, rows and tray.
pub fn next_backup_message(when: &str) -> Message {
    Message::with_args(i18n_noop("Next backup: %1"), &[when])
}

/// The last successful backup of a backup, `ago` being its translated
/// [`relative_time_message`]; without one, that it never succeeded.
pub fn last_success_message(ago: Option<&str>) -> Message {
    match ago {
        Some(ago) => Message::with_args(i18n_noop("Last successful: %1"), &[ago]),
        None => Message::new(i18n_noop("Never backed up successfully")),
    }
}

/// «Completed»: a run that ended without error.
pub fn completed_message() -> Message {
    Message::new(i18n_noop("Completed"))
}

/// The destination host name could not be resolved.
pub fn dns_failed_message() -> Message {
    Message::new(i18n_noop("Destination name not found (DNS)"))
}

impl RecoveryAction {
    /// Button label of the recovery action.
    pub fn label_message(self) -> Message {
        Message::new(match self {
            Self::UpdateStoredPassword => i18n_noop("Update Saved Password…"),
            Self::AddToExcludes => i18n_noop("Add to Exclude Rules…"),
            Self::CheckResticSource => i18n_noop("Configure restic Source…"),
            Self::UnlockRepository => i18n_noop("Release Lock…"),
        })
    }
}

impl PendingReasonCode {
    /// Status line «Waiting: …» of a waiting backup or of waiting maintenance;
    /// `retry_hint` is the formatted next attempt for `backoff` («–» when unknown).
    pub fn waiting_message(self, retry_hint: &str) -> Message {
        let msgid = match self {
            Self::SourceUnavailable => i18n_noop("Waiting: source unavailable"),
            Self::DestinationUnreachable => i18n_noop("Waiting: destination unreachable"),
            Self::OnBattery => i18n_noop("Waiting: AC power"),
            Self::NoNetwork => i18n_noop("Waiting: network"),
            Self::Metered => i18n_noop("Waiting: unmetered connection"),
            Self::WrongNetwork => i18n_noop("Waiting: allowed network"),
            Self::Queue => i18n_noop("Waiting: another run on this destination"),
            Self::Backoff => {
                let hint = if retry_hint.is_empty() {
                    "–"
                } else {
                    retry_hint
                };
                return Message::with_args(i18n_noop("Waiting: next attempt at %1"), &[hint]);
            }
        };
        Message::new(msgid)
    }

    /// The missing precondition as part of «Condition not met: …» (`battery_percent` and the
    /// allowed networks of the backup fill in the details).
    pub fn condition_message(
        self,
        battery_percent: Option<u8>,
        allowed_networks: &[String],
    ) -> Message {
        let msgid = match self {
            Self::OnBattery => {
                return match battery_percent {
                    Some(pct) => Message::new(i18n_noop("AC power (battery %1)")).with_percent(pct),
                    None => Message::new(i18n_noop("AC power")),
                };
            }
            Self::WrongNetwork => {
                return Message::with_args(
                    i18n_noop("allowed network (%1)"),
                    &[&allowed_networks.join(", ")],
                );
            }
            Self::NoNetwork => i18n_noop("network connection"),
            Self::Metered => i18n_noop("unmetered connection"),
            Self::SourceUnavailable => i18n_noop("source available"),
            Self::DestinationUnreachable => i18n_noop("destination reachable"),
            Self::Queue => i18n_noop("another run on this destination"),
            Self::Backoff => i18n_noop("waiting time before next attempt"),
        };
        Message::new(msgid)
    }
}

/// «Condition not met: %1» around the already translated, comma-joined condition parts.
pub fn unmet_conditions_message(translated_parts: &str) -> Message {
    Message::with_args(i18n_noop("Condition not met: %1"), &[translated_parts])
}

impl SourceStatus {
    /// Why the source is unavailable; `None` (no detail) is plain «Source unavailable».
    pub fn message(status: Option<Self>) -> Message {
        Message::new(match status {
            Some(Self::DriveNotMounted) => i18n_noop("Source unavailable: drive not mounted"),
            Some(Self::DriveMismatch) => i18n_noop("Source unavailable: different drive"),
            Some(Self::DriveEmpty) => i18n_noop("Source unavailable: folder is empty"),
            Some(Self::PathMissing) | None => i18n_noop("Source unavailable"),
        })
    }
}

impl BlockedReason {
    /// Availability reason next to «Back Up Now».
    pub fn message(self, source_status: Option<SourceStatus>) -> Message {
        match self {
            Self::SourceUnavailable => SourceStatus::message(source_status),
            Self::DestinationUnreachable => Message::new(i18n_noop("Destination unreachable")),
            Self::ConditionNotMet => Message::new(i18n_noop("Run conditions not met")),
        }
    }

    /// Status line of a scheduled backup that waits because it is unavailable; without a
    /// known reason «Waiting: unavailable».
    pub fn waiting_message(reason: Option<Self>, source_status: Option<SourceStatus>) -> Message {
        match reason {
            Some(Self::SourceUnavailable) => SourceStatus::message(source_status),
            Some(Self::DestinationUnreachable) => {
                PendingReasonCode::DestinationUnreachable.waiting_message("")
            }
            Some(Self::ConditionNotMet) | None => Message::new(i18n_noop("Waiting: unavailable")),
        }
    }

    /// Message after a blocked manual start (`ManualRunBlocked`).
    pub fn manual_block_message(self, backup_name: &str) -> Message {
        let msgid = match self {
            Self::SourceUnavailable => i18n_noop("Cannot back up ‘%1’: source is unavailable."),
            Self::ConditionNotMet => i18n_noop("Cannot back up ‘%1’: run conditions are not met."),
            Self::DestinationUnreachable => {
                i18n_noop("Cannot back up ‘%1’: destination is unreachable.")
            }
        };
        Message::with_args(msgid, &[backup_name])
    }
}

impl SkipReason {
    /// Reason of a backup skipped by «Back Up All Now». For `error`, `error_kind`
    /// names the cause; an unknown cause shows the raw `detail`.
    pub fn text(self, error_kind: Option<ErrorKind>, detail: Option<&str>) -> UiText {
        let msgid = match self {
            Self::PermanentError => i18n_noop("Permanent error, needs fixing"),
            Self::SourceUnavailable => return UiText::Message(SourceStatus::message(None)),
            Self::DestinationUnreachable => {
                return UiText::Message(ErrorKind::DestinationUnreachable.message(None, false));
            }
            Self::ConditionNotMet => {
                return UiText::Message(BlockedReason::ConditionNotMet.message(None));
            }
            Self::Error => return error_kind.unwrap_or(ErrorKind::Unknown).text(detail),
        };
        UiText::Message(Message::new(msgid))
    }

    /// The action that lets a backup skipped by «Back Up All Now» run again; for `error`,
    /// `error_kind` picks it.
    pub fn fix_message(self, error_kind: Option<ErrorKind>) -> Message {
        let cause = match self {
            Self::SourceUnavailable => Some(ErrorKind::SourceUnavailable),
            Self::DestinationUnreachable => Some(ErrorKind::DestinationUnreachable),
            Self::ConditionNotMet => {
                return Message::new(i18n_noop("start it with ‘Back Up Now’ on its card"));
            }
            Self::PermanentError | Self::Error => error_kind,
        };
        let msgid = match cause {
            Some(ErrorKind::SourceUnavailable) => i18n_noop("connect the source"),
            Some(ErrorKind::DestinationUnreachable) => {
                i18n_noop("connect the destination or check the network")
            }
            Some(ErrorKind::WrongPassword) => {
                i18n_noop("choose ‘Update Saved Password…’ on its card")
            }
            Some(ErrorKind::SecretStoreLocked) => i18n_noop("choose ‘Unlock…’"),
            Some(ErrorKind::ResticUnavailable) => i18n_noop("choose ‘Configure restic Source…’"),
            Some(ErrorKind::Locked) => i18n_noop("choose ‘Unlock…’ on the destination"),
            Some(ErrorKind::RepoMissing) => {
                i18n_noop("check the path with ‘Edit Connection…’ on the destination")
            }
            Some(ErrorKind::AuthFailed) => {
                i18n_noop("check the login with ‘Edit Connection…’ on the destination")
            }
            Some(ErrorKind::HostKeyUnknown) => i18n_noop(
                "test the connection with ‘Edit Connection…’ on the destination and trust the server",
            ),
            Some(ErrorKind::HostKeyChanged) => i18n_noop(
                "test the connection with ‘Edit Connection…’ on the destination and check the server’s new key",
            ),
            _ => i18n_noop("open the backup and look at its last run"),
        };
        Message::new(msgid)
    }
}

/// Parameters of the restic status texts (from `ResticStatusDto` and the minimum version).
#[derive(Debug, Clone, Copy, Default)]
pub struct ResticStatusParams<'a> {
    pub binary_path: Option<&'a str>,
    pub found_version: Option<&'a str>,
    /// Raw reason for `invalid_custom_path`, raw detail for `unreadable_version`.
    pub detail: Option<&'a str>,
    /// Why the path of `invalid_custom_path` cannot be used; `None` or `other` shows `detail`.
    pub path_problem: Option<ResticPathProblem>,
    /// Minimum restic version Kestic needs.
    pub min_version: &'a str,
}

impl ResticPathProblem {
    /// Why the restic path `path` cannot be used; `None` for `other`, whose raw detail is the
    /// information.
    pub fn message(self, path: &str) -> Option<Message> {
        let msgid = match self {
            Self::NotFound => i18n_noop("Custom restic path is invalid: %1 does not exist"),
            Self::PermissionDenied => {
                i18n_noop("Custom restic path is invalid: no permission to access %1")
            }
            Self::NotExecutable => i18n_noop("Custom restic path is invalid: %1 cannot be started"),
            Self::NotAFile => i18n_noop("Custom restic path is invalid: %1 is not a file"),
            Self::Other => return None,
        };
        Some(Message::with_args(msgid, &[path]))
    }
}

impl ResticStatusCode {
    /// Why restic is unusable, filled in from `params`.
    pub fn message(self, params: &ResticStatusParams<'_>) -> Message {
        let min = params.min_version;
        match self {
            Self::NotFound => {
                Message::with_args(i18n_noop("restic not found; at least %1 required"), &[min])
            }
            Self::TooOld => Message::with_args(
                i18n_noop("restic %1 is too old; Kestic needs at least %2"),
                &[params.found_version.unwrap_or_default(), min],
            ),
            Self::InvalidCustomPath => {
                let path = params.binary_path.unwrap_or_default();
                params
                    .path_problem
                    .and_then(|problem| problem.message(path))
                    .unwrap_or_else(|| {
                        Message::with_args(
                            i18n_noop("Custom restic path is invalid (%1): %2"),
                            &[path, params.detail.unwrap_or_default()],
                        )
                    })
            }
            Self::UnreadableVersion => Message::with_args(
                i18n_noop("Cannot read the restic version (%1)"),
                &[params.detail.unwrap_or_default()],
            ),
        }
    }
}

impl BlockingKind {
    /// Blocking-state text; `restic` is the reason of an unusable restic.
    pub fn message(self, restic: Option<Message>) -> Message {
        match self {
            Self::SecretStoreLocked => ErrorKind::SecretStoreLocked.message(None, false),
            Self::ResticUnavailable => {
                restic.unwrap_or_else(|| ErrorKind::ResticUnavailable.message(None, false))
            }
        }
    }
}

impl ConnectionTestCode {
    /// Failure text of a connection test. Only codes whose `detail` is the actual information
    /// (`invalid_input`, `internal`, `command_failed`, `daemon_unreachable`) show it raw.
    pub fn text(self, detail: &str) -> UiText {
        let message = match self {
            Self::DuplicateLocation => Message::with_args(
                i18n_noop("This location is already used by destination ‘%1’."),
                &[detail],
            ),
            Self::RepositoryExists => Message::new(i18n_noop(
                "This folder already contains a restic repository. Choose ‘Connect existing repository’ instead.",
            )),
            Self::NotWritable => Message::with_args(
                i18n_noop("Kestic cannot write to the folder: %1"),
                &[detail],
            ),
            Self::MissingPassword => {
                Message::new(i18n_noop("No backup password entered or saved."))
            }
            Self::DestinationUnreachable => ErrorKind::DestinationUnreachable.message(None, false),
            Self::SecretStoreLocked => ErrorKind::SecretStoreLocked.message(None, false),
            Self::ResticUnavailable => ErrorKind::ResticUnavailable.message(None, false),
            Self::WrongPassword => ErrorKind::WrongPassword.message(None, false),
            Self::AuthFailed => Message::new(i18n_noop(
                "The destination rejected the login. Check the access data and test again.",
            )),
            Self::RepositoryMissing => Message::new(i18n_noop("No backup here.")),
            Self::NotALocalPath => Message::with_args(
                i18n_noop(
                    "‘%1’ is a network address, not a folder on this computer. restic cannot use it; choose a local or mounted folder.",
                ),
                &[detail],
            ),
            Self::NotResponding => Message::new(i18n_noop(
                "The server does not respond. Check the address and test again.",
            )),
            Self::UnsupportedScheme => Message::new(i18n_noop(
                "The repository URL must start with b2:, azure:, gs:, swift: or rclone:.",
            )),
            Self::ReservedVariable => Message::with_args(
                i18n_noop(
                    "Kestic does not pass the variable ‘%1’ to restic. Use only capital letters, digits and underscores. Names starting with RESTIC_PASSWORD, RESTIC_REPOSITORY, LD_ or XDG_ are not allowed. Neither are RESTIC_KEY_HINT, PATH, HOME, TMPDIR, GCONV_PATH and the address of the session bus.",
                ),
                &[detail],
            ),
            Self::ProgramMissing => Message::with_args(
                i18n_noop(
                    "This destination needs the program ‘%1’, which is not installed. Install it with ‘sudo apt install %1’ and test again.",
                ),
                &[detail],
            ),
            Self::UnknownHostKey => Message::new(i18n_noop(
                "Unknown server. Compare its fingerprint and trust it to continue.",
            )),
            Self::HostKeyChanged => Message::with_args(
                i18n_noop(
                    "The server identifies itself differently than before. This can be an attack. Ask the operator of the server. Old entry: %1",
                ),
                &[detail],
            ),
            Self::SshKeyRejected => Message::new(i18n_noop(
                "The server rejected the login with your SSH key. Copy your public key to the server with ssh-copy-id, or load the key into the ssh-agent. Then test again.",
            )),
            Self::JumpHostUnsupported => Message::new(i18n_noop(
                "Servers behind a jump host are not supported yet.",
            )),
            Self::OtherRepository => other_repository_message(detail),
            Self::CredentialsRequired => Message::new(i18n_noop(
                "Enter the access data again. Kestic uses saved access data only for the server they were entered for.",
            )),
            Self::SecretInUrl => Message::with_args(
                i18n_noop(
                    "The repository URL contains the secret parameter ‘%1’. Enter it as a secret variable instead.",
                ),
                &[detail],
            ),
            Self::CredentialsNotEntered => credentials_not_entered_message(detail),
            Self::UnusableSshName => Message::with_args(
                i18n_noop(
                    "The ssh configuration gives this server the name ‘%1’, which Kestic cannot enter in known_hosts. Check HostName and HostKeyAlias in the ssh configuration.",
                ),
                &[detail],
            ),
            Self::UnquotablePath => Message::with_args(
                i18n_noop(
                    "Kestic cannot pass the path ‘%1’ to ssh: it contains a quote, backslash, percent sign, dollar sign or control character. SFTP destinations do not work while HOME or XDG_DATA_HOME points to such a folder.",
                ),
                &[detail],
            ),
            Self::SshConfigTimeout => Message::new(i18n_noop(
                "ssh did not finish reading its configuration in time. Check the commands the ssh configuration runs (Match exec) and test again.",
            )),
            Self::SftpUnavailable => Message::new(i18n_noop(
                "The server accepts the login but does not offer SFTP. Turn on SFTP on the server (in sshd_config: Subsystem sftp) and test again.",
            )),
            Self::CertificateUntrusted => ErrorKind::CertificateUntrusted.message(None, false),
            Self::InvalidInput | Self::Internal | Self::CommandFailed | Self::DaemonUnreachable => {
                return UiText::Raw(detail.to_string());
            }
        };
        UiText::Message(message)
    }
}

impl ConnectionNoteCode {
    /// Text shown with a successful connection test; `bucket` names the S3 bucket.
    pub fn message(self, bucket: &str) -> Message {
        match self {
            Self::CifsShare => Message::new(i18n_noop(
                "This folder is on a CIFS/SMB network share. restic advises against repositories on such shares. Use ‘NAS / Server via SSH’ instead.",
            )),
            Self::BucketMissing => Message::with_args(
                i18n_noop(
                    "Bucket ‘%1’ does not exist yet. Kestic creates it when the destination is added.",
                ),
                &[bucket],
            ),
        }
    }

    /// Whether the user has to confirm the note before the destination can be added; otherwise
    /// it is part of the test result.
    pub fn needs_confirmation(self) -> bool {
        match self {
            Self::CifsShare => true,
            Self::BucketMissing => false,
        }
    }
}

impl ServiceErrorCode {
    /// Text of a failed D-Bus call; the error message itself is never shown as main text.
    /// Codes with the same meaning as an [`ErrorKind`] use its text.
    pub fn message(self) -> Message {
        let msgid = match self {
            Self::InvalidInput => i18n_noop("Invalid input."),
            Self::NotFound => i18n_noop("The item no longer exists."),
            Self::InUse => i18n_noop("Remove or reassign all backups on this destination first."),
            Self::ManualRunBlocked => {
                i18n_noop("Backup could not start because source or destination is unavailable.")
            }
            Self::DestinationUnreachable => {
                return ErrorKind::DestinationUnreachable.message(None, false);
            }
            Self::WrongPassword => {
                i18n_noop("Wrong password: the repository rejected this password.")
            }
            Self::AuthFailed => return ErrorKind::AuthFailed.message(None, false),
            Self::SecretStoreLocked => return ErrorKind::SecretStoreLocked.message(None, false),
            Self::ResticUnavailable => return ErrorKind::ResticUnavailable.message(None, false),
            Self::AlreadyRunning => i18n_noop("Another run is already active on this destination."),
            Self::LockInUse => {
                i18n_noop("Cannot release the lock: another program still uses the repository.")
            }
            Self::DuplicateLocation => {
                i18n_noop("This location is already used by another destination.")
            }
            Self::HostKeyUnknown => {
                i18n_noop("Unknown server: test the connection and trust the server first.")
            }
            Self::HostKeyChanged => return ErrorKind::HostKeyChanged.message(None, false),
            Self::PreviewRequired => {
                i18n_noop("Check the preview again before restoring; it is missing or outdated.")
            }
            Self::KeyFlowFailed => {
                i18n_noop("The keys of this destination could not be changed as planned.")
            }
            Self::RestoreRunning => {
                i18n_noop("A restore from this destination is running or waiting.")
            }
            Self::Conflict => i18n_noop("Changed elsewhere in the meantime; nothing was saved."),
            Self::NotWritable => i18n_noop("The folder is not writable."),
            Self::InvalidPassword => i18n_noop(
                "The password must not start or end with a space or contain control characters (line break, tab).",
            ),
            Self::ReadOnlyDestination => i18n_noop("This destination is read-only."),
            Self::FuseUnavailable => i18n_noop(
                "Mounting as a folder is not available. FUSE (fusermount or /dev/fuse) is missing or cannot be used.",
            ),
            Self::MountBusy => i18n_noop("The mounted folder is still in use."),
            Self::DriveBusy => i18n_noop("The drive is still in use."),
            Self::Internal => i18n_noop("Internal error in the background service."),
            Self::DaemonUnreachable => i18n_noop("Background service unavailable."),
        };
        Message::new(msgid)
    }
}

/// Shown when a new password exceeds the 1024-byte limit.
pub const PASSWORD_TOO_LONG: &str = i18n_noop("The password must be at most 1024 bytes long.");

impl crate::codes::KeyFlowCode {
    /// Localized text for a specific key-flow failure code.
    pub fn message(self) -> Message {
        let msgid = match self {
            Self::RuntimeDirUnusable => i18n_noop(
                "The temporary runtime folder is missing or unsafe. Kestic cannot change keys right now.",
            ),
            Self::PasswordUnusable => return ServiceErrorCode::InvalidPassword.message(),
            Self::PasswordInUse => {
                i18n_noop("This password is already used by a key in this destination.")
            }
            Self::PasswordViaEnv => i18n_noop(
                "This password uses an environment variable. Change it via the shell environment.",
            ),
            Self::StoredPasswordWrong => {
                i18n_noop("The saved password does not match. Update the saved password first.")
            }
            Self::NotAdded => {
                i18n_noop("Could not add the new key. Your existing keys stay unchanged.")
            }
            Self::Unverifiable => i18n_noop(
                "Could not verify the new key. Check the destination before trying again.",
            ),
            Self::ProofFailed => {
                i18n_noop("The new key did not open the repository. Your old password stays valid.")
            }
            Self::SecretNotSecured => i18n_noop(
                "Could not save the new password in your password store. The old password stays valid.",
            ),
            Self::RemovalRefused => {
                i18n_noop("Kestic refused to remove this key to protect your access.")
            }
            Self::NotRemoved => {
                i18n_noop("The old key could not be removed from the repository yet.")
            }
            Self::StayingKeyLost => i18n_noop(
                "A remaining key went missing during the key change. Check your keys right away.",
            ),
            Self::OldKitPending => i18n_noop(
                "An earlier recovery kit key is still in the repository. Remove it first.",
            ),
            Self::KitExists => i18n_noop(
                "The recovery kit was changed elsewhere in the meantime. Open the page again.",
            ),
            Self::OldKitKept => i18n_noop(
                "The new recovery kit is active, but the earlier kit key could not be removed yet.",
            ),
            Self::OldDailyKeyPending => i18n_noop(
                "An earlier backup password is still in the repository. Remove the old key first.",
            ),
            Self::OldDailyKeyKept => i18n_noop(
                "The new password is active and saved, but the old key could not be removed yet.",
            ),
            Self::DestinationChanged => {
                i18n_noop("This destination was changed elsewhere during the key change.")
            }
            Self::Failed => return ServiceErrorCode::KeyFlowFailed.message(),
        };
        Message::new(msgid)
    }
}

impl ResticInstallPhase {
    /// Progress line of a running installation of the restic managed by Kestic.
    pub fn message(self) -> Message {
        let msgid = match self {
            Self::FetchingRelease => i18n_noop("Looking for the latest restic release…"),
            Self::Downloading => i18n_noop("Downloading restic…"),
            Self::Verifying => i18n_noop("Checking the signature and checksum of restic…"),
            Self::WaitingForRuns => {
                i18n_noop("Waiting until no run or preview uses restic any more…")
            }
            Self::Replacing => i18n_noop("Installing restic…"),
        };
        Message::new(msgid)
    }
}

impl ResticInstallOutcome {
    /// Result line of a finished installation; `version` is the installed restic version.
    pub fn message(self, version: &str) -> Message {
        let msgid = match self {
            Self::Installed => i18n_noop("restic %1 is installed."),
            Self::AlreadyCurrent => i18n_noop("restic %1 is already the latest version."),
        };
        Message::with_args(msgid, &[version])
    }
}

impl ResticInstallCode {
    /// Why an installation of the restic managed by Kestic failed; the installed restic stays
    /// as it was.
    pub fn message(self) -> Message {
        let msgid = match self {
            Self::Network => {
                i18n_noop("Could not download restic. Check the internet connection and try again.")
            }
            Self::HostNotAllowed => i18n_noop(
                "The download was redirected to a server that does not belong to restic’s releases. Nothing was installed.",
            ),
            Self::AssetMissing => i18n_noop(
                "The restic release is incomplete or not in the expected form. Nothing was installed.",
            ),
            Self::UnsupportedArchitecture => {
                i18n_noop("restic offers no Linux build for this processor.")
            }
            Self::GpgvMissing => i18n_noop(
                "gpgv is missing. Kestic needs it to check the signature of restic. Install the package gpgv.",
            ),
            Self::SignatureInvalid => i18n_noop(
                "The signature of the restic release is not valid. Nothing was installed.",
            ),
            Self::ChecksumMismatch => i18n_noop(
                "The downloaded restic does not match its checksum. Nothing was installed.",
            ),
            Self::VersionMismatch => i18n_noop(
                "The downloaded restic reports another version than its release. Nothing was installed.",
            ),
            Self::TooOld => i18n_noop(
                "The restic release is older than the version Kestic needs or already has. Nothing was installed.",
            ),
            Self::WriteFailed => i18n_noop("Could not save restic in the data folder of Kestic."),
        };
        Message::new(msgid)
    }
}

/// Result line of a connection test: «Reachable» or the failure text.
pub fn connection_test_text(ok: bool, code: Option<ConnectionTestCode>, detail: &str) -> UiText {
    match (ok, code) {
        (true, _) => UiText::Message(Message::new(i18n_noop("Reachable"))),
        (false, Some(code)) => code.text(detail),
        (false, None) => UiText::Raw(detail.to_string()),
    }
}

/// «Schedules paused» (overview, tray).
pub fn schedules_paused_message() -> Message {
    Message::new(i18n_noop("Schedules paused"))
}

/// «No backups configured yet» (overview, tray, backup list).
fn no_backups_message() -> Message {
    Message::new(i18n_noop("No backups configured yet"))
}

/// «Not backed up yet» (overview, backup card).
pub fn not_backed_up_message() -> Message {
    Message::new(i18n_noop("Not backed up yet"))
}

/// «All data backed up» (overview, tray).
pub fn all_backed_up_message() -> Message {
    Message::new(i18n_noop("All data backed up"))
}

/// Maintenance of a destination is running right now (status line, tray).
pub fn maintaining_message(destination_name: &str) -> Message {
    Message::with_args(i18n_noop("Maintaining %1"), &[destination_name])
}

/// Maintenance is running, without naming the destination.
pub fn maintenance_running_message() -> Message {
    Message::new(i18n_noop("Maintenance running"))
}

/// Name shown for a destination that no longer exists (run history).
pub fn deleted_destination_message() -> Message {
    Message::new(i18n_noop("Deleted destination"))
}

/// A run stopped because the computer went to sleep (run history, backup card).
pub fn interrupted_by_sleep_message() -> Message {
    Message::new(i18n_noop("Interrupted by system sleep"))
}

/// Summary of a run the daemon stopped because it was ended itself (logout, shutdown).
pub fn interrupted_by_stop_message() -> Message {
    Message::new(i18n_noop("Interrupted because Kestic was stopped"))
}

impl InterruptionReason {
    /// Localized status line of a run stopped by the daemon (backup card, restore banner, run
    /// history).
    pub fn message(self) -> Message {
        match self {
            Self::Sleep => interrupted_by_sleep_message(),
            Self::Stop => interrupted_by_stop_message(),
        }
    }
}

/// Pause line: `since` and `until` are already formatted times.
pub fn pause_message(since: &str, until: Option<&str>) -> Message {
    match until {
        Some(until) => Message::with_args(i18n_noop("Paused since %1 (until %2)"), &[since, until]),
        None => Message::with_args(i18n_noop("Paused since %1"), &[since]),
    }
}

code_enum! {
    /// UI labels that both the tray (daemon) and the window (GUI) show. QML asks for them by
    /// code (`Texts.label("back_up_now")`).
    Label {
        BackUpNow => "back_up_now",
        PauseSchedules => "pause_schedules",
        ResumeSchedules => "resume_schedules",
        AllBackups => "all_backups",
        PauseOneHour => "pause_one_hour",
        PauseThreeHours => "pause_three_hours",
        PauseUntilTomorrow => "pause_until_tomorrow",
        PauseUntilResume => "pause_until_resume",
        NoBackups => "no_backups",
        AllBackedUp => "all_data_backed_up",
        /// A destination with backups cannot be removed (same text as the `InUse` error).
        RemoveBackupsFirst => "remove_backups_first",
        /// Opens a detail: in the window and on a notification.
        Details => "details",
        /// Starts a backup again: in the window and on a notification.
        Retry => "retry",
        /// Label for a local folder (GUI forms, restore target and Plasma JobView).
        Folder => "folder",
        /// Action on a removable-drive completion notification.
        SafelyRemove => "safely_remove",
    }
}

impl Label {
    pub fn message(self) -> Message {
        match self {
            Self::BackUpNow => Message::new(i18n_noop("Back Up Now")),
            Self::PauseSchedules => Message::new(i18n_noop("Pause Schedules")),
            Self::ResumeSchedules => Message::new(i18n_noop("Resume Schedules")),
            Self::AllBackups => Message::new(i18n_noop("All Backups")),
            Self::PauseOneHour => Message::new(i18n_noop("1 Hour")),
            Self::PauseThreeHours => Message::new(i18n_noop("3 Hours")),
            Self::PauseUntilTomorrow => Message::new(i18n_noop("Until Tomorrow")),
            Self::PauseUntilResume => Message::new(i18n_noop("Until I Resume")),
            Self::NoBackups => no_backups_message(),
            Self::AllBackedUp => all_backed_up_message(),
            Self::RemoveBackupsFirst => ServiceErrorCode::InUse.message(),
            Self::Details => Message::new(i18n_noop("Details")),
            Self::Retry => Message::new(i18n_noop("Retry")),
            Self::Folder => Message::new(i18n_noop("Folder")),
            Self::SafelyRemove => Message::new(i18n_noop("Safely Remove")),
        }
    }
}

/// The active run as shown in headline, tray and subtitle.
#[derive(Debug, Clone, Copy)]
pub struct ActiveRunInfo<'a> {
    /// Backup name, or destination name for maintenance and for a restore without backup.
    pub name: &'a str,
    pub kind: RunKindCode,
    /// While `Scanning` there is no percentage (restic is still finding files).
    pub phase: RunProgressPhase,
    pub percent_done: f64,
    /// Per-file errors reported by restic on stderr so far during the run.
    pub errors: u64,
}

/// «%1 error» / «%1 errors» for appending to a backup status line.
pub fn error_count_message(errors: u64) -> Message {
    Message::plural(i18np_noop("%1 error", "%1 errors"), errors)
}

/// «‹Backup›: backing up · n%», while restic still finds files «‹Backup›: backing up · looking
/// through files», «Maintaining ‹Destination›» or «‹Backup›: restoring · n%» (glossary:
/// Wartung, Dateien durchsehen, Wiederherstellen). Appends the live error count when `errors > 0`.
pub fn active_run_message(run: &ActiveRunInfo<'_>) -> Message {
    match run.kind {
        RunKindCode::Maintenance => return maintaining_message(run.name),
        RunKindCode::Restore => {
            if run.errors > 0 {
                return match run.phase {
                    RunProgressPhase::Scanning => Message::plural_with_args(
                        i18np_noop("%2: restoring · %1 error", "%2: restoring · %1 errors"),
                        run.errors,
                        &[run.name],
                    ),
                    RunProgressPhase::ScanFinished => Message::plural_with_args(
                        i18np_noop(
                            "%2: restoring · %3 · %1 error",
                            "%2: restoring · %3 · %1 errors",
                        ),
                        run.errors,
                        &[run.name],
                    )
                    .with_percent(rounded_percent(run.percent_done)),
                };
            }
            return match run.phase {
                RunProgressPhase::Scanning => {
                    Message::with_args(i18n_noop("%1: restoring"), &[run.name])
                }
                RunProgressPhase::ScanFinished => {
                    Message::with_args(i18n_noop("%1: restoring · %2"), &[run.name])
                        .with_percent(rounded_percent(run.percent_done))
                }
            };
        }
        RunKindCode::Backup | RunKindCode::Meta => {}
    }
    if run.errors > 0 {
        return match run.phase {
            RunProgressPhase::Scanning => Message::plural_with_args(
                i18np_noop(
                    "%2: backing up · looking through files · %1 error",
                    "%2: backing up · looking through files · %1 errors",
                ),
                run.errors,
                &[run.name],
            ),
            RunProgressPhase::ScanFinished => Message::plural_with_args(
                i18np_noop(
                    "%2: backing up · %3 · %1 error",
                    "%2: backing up · %3 · %1 errors",
                ),
                run.errors,
                &[run.name],
            )
            .with_percent(rounded_percent(run.percent_done)),
        };
    }
    match run.phase {
        RunProgressPhase::Scanning => Message::with_args(
            i18n_noop("%1: backing up · looking through files"),
            &[run.name],
        ),
        RunProgressPhase::ScanFinished => {
            Message::with_args(i18n_noop("%1: backing up · %2"), &[run.name])
                .with_percent(rounded_percent(run.percent_done))
        }
    }
}

/// Counts behind the overall status (`OverallStatusDto`).
#[derive(Debug, Clone, Copy)]
pub struct OverallCounts {
    pub kind: OverallStatusKind,
    pub failed: usize,
    pub overdue: usize,
    pub warning: usize,
    pub waiting: usize,
    pub backups: usize,
    /// Schedules paused globally.
    pub paused: bool,
}

/// Headline of the overall status (priority: blocked, failed, overdue, warning, running,
/// waiting, paused, empty, interrupted, cancelled, never run, ok) for overview and tray.
pub fn overall_headline(
    counts: &OverallCounts,
    active: Option<&ActiveRunInfo<'_>>,
    blocking: Option<Message>,
) -> Message {
    let n = |c: usize| c.to_string();
    if let Some(blocking) = blocking {
        return blocking;
    }
    if counts.failed > 0 {
        return match counts.failed {
            1 => Message::new(i18n_noop("1 backup failed")),
            c => Message::with_args(i18n_noop("%1 backups failed"), &[&n(c)]),
        };
    }
    if counts.overdue > 0 {
        return match counts.overdue {
            1 => Message::new(i18n_noop("1 backup overdue")),
            c => Message::with_args(i18n_noop("%1 backups overdue"), &[&n(c)]),
        };
    }
    // A warning need not come from a run (a snapshot missing from the destination), so the
    // headline names no run; the card says what it is.
    if counts.warning > 0 {
        return match counts.warning {
            1 => Message::new(i18n_noop("1 backup needs attention")),
            c => Message::with_args(i18n_noop("%1 backups need attention"), &[&n(c)]),
        };
    }
    if let Some(active) = active {
        return active_run_message(active);
    }
    if counts.waiting > 0 {
        return waiting_headline(counts);
    }
    if counts.paused || counts.kind == OverallStatusKind::Paused {
        return schedules_paused_message();
    }
    if counts.backups == 0 {
        return no_backups_message();
    }
    match counts.kind {
        OverallStatusKind::Interrupted => Message::new(i18n_noop("Last run interrupted")),
        OverallStatusKind::Cancelled => Message::new(i18n_noop("Last run cancelled")),
        OverallStatusKind::NeverRun => not_backed_up_message(),
        _ => all_backed_up_message(),
    }
}

fn waiting_headline(counts: &OverallCounts) -> Message {
    let waiting = counts.waiting.to_string();
    match (counts.paused, counts.waiting) {
        (true, 1) => Message::new(i18n_noop("Schedules paused · 1 backup waiting")),
        (true, _) => Message::with_args(
            i18n_noop("Schedules paused · %1 backups waiting"),
            &[&waiting],
        ),
        (false, 1) => Message::new(i18n_noop("1 backup waiting")),
        (false, _) => Message::with_args(
            i18n_noop("%1 of %2 backups waiting"),
            &[&waiting, &counts.backups.to_string()],
        ),
    }
}

/// Subtitle while a run is active next to failed or overdue backups (the headline names
/// those); `None` otherwise.
pub fn overall_subtitle(
    counts: &OverallCounts,
    active: Option<&ActiveRunInfo<'_>>,
) -> Option<Message> {
    let active = active?;
    if counts.failed == 0 && counts.overdue == 0 {
        return None;
    }
    if active.kind != RunKindCode::Backup {
        return Some(active_run_message(active));
    }
    if active.errors > 0 {
        return Some(match active.phase {
            RunProgressPhase::Scanning => Message::plural_with_args(
                i18np_noop(
                    "Currently running: %2 · %1 error",
                    "Currently running: %2 · %1 errors",
                ),
                active.errors,
                &[active.name],
            ),
            RunProgressPhase::ScanFinished => Message::plural_with_args(
                i18np_noop(
                    "Currently running: %2 (%3) · %1 error",
                    "Currently running: %2 (%3) · %1 errors",
                ),
                active.errors,
                &[active.name],
            )
            .with_percent(rounded_percent(active.percent_done)),
        });
    }
    Some(match active.phase {
        RunProgressPhase::Scanning => {
            Message::with_args(i18n_noop("Currently running: %1"), &[active.name])
        }
        RunProgressPhase::ScanFinished => {
            Message::with_args(i18n_noop("Currently running: %1 (%2)"), &[active.name])
                .with_percent(rounded_percent(active.percent_done))
        }
    })
}

/// Why a recovery kit cannot be created now: the destination is not reachable.
pub const KIT_BLOCK_UNREACHABLE: &str = i18n_noop("First make the destination reachable");

/// Why a recovery kit cannot be created now: the password store is locked.
pub const KIT_BLOCK_SECRET_STORE_LOCKED: &str = i18n_noop("First unlock the password store");

/// Why a recovery kit cannot be created now: restic rejected the saved password.
pub const KIT_BLOCK_PASSWORD_REJECTED: &str = i18n_noop("First update the saved password");

impl RestoreOutcome {
    /// What happens to a file in a restore, as the preview lists and filters it.
    pub fn message(self) -> Message {
        Message::new(match self {
            Self::New => i18n_noop("New"),
            Self::Overwritten => i18n_noop("Overwritten"),
            Self::Kept => i18n_noop("Not overwritten"),
            Self::Identical => i18n_noop("Unchanged"),
        })
    }
}

impl RestoreNoteCode {
    /// A note of the restore preview.
    pub fn message(self) -> Message {
        Message::new(match self {
            Self::OwnershipNotRestored => {
                i18n_noop("Owners and groups are not restored; the files will belong to you.")
            }
            Self::HardLinksAffected => i18n_noop(
                "Some files that are overwritten have further hard links; restic replaces them, and the other names keep the old content.",
            ),
            Self::NothingSelectedMatches => {
                i18n_noop("Nothing in the snapshot matches the selection.")
            }
            Self::SymlinkInTarget => i18n_noop(
                "The chosen folder contains symbolic links where the snapshot has files or folders; restic may replace such a link, but it never writes through it.",
            ),
            Self::FolderMetadataReset => i18n_noop(
                "Existing folders at this location get the permissions and modification time from the snapshot. This also happens when no file is overwritten.",
            ),
        })
    }
}

impl RestoreTargetCode {
    /// Result of the target check; `None` for a target that can be used as it is. `detail` is
    /// the checked path.
    pub fn message(self, detail: &str) -> Option<Message> {
        let msgid = match self {
            Self::Ok => return None,
            Self::ExistsNotEmpty => i18n_noop("%1 already contains files"),
            Self::NotADirectory => i18n_noop("%1 is not a folder"),
            Self::NotWritable => i18n_noop("%1 is not writable"),
            Self::MissingMappedDir => i18n_noop("%1 does not exist; choose a folder"),
            Self::InsideRepository => {
                i18n_noop("Restoring to %1 would write into the repository of a destination")
            }
            Self::KesticData => i18n_noop(
                "Restoring to %1 would overwrite Kestic’s own settings and history. Deselect Kestic’s folder or restore into a new folder.",
            ),
        };
        Some(Message::with_args(msgid, &[detail]))
    }
}

/// «Restored»: a restore run that ended without error, and the default folder below home.
pub fn restored_message() -> Message {
    Message::new(i18n_noop("Restored"))
}

/// A restore that wrote nothing because its selection matched nothing (run status `Warnung`).
pub fn nothing_restored_message() -> Message {
    Message::new(i18n_noop("Nothing restored"))
}

/// First line of a recovery kit, with the name of the destination.
pub const KIT_TITLE: &str = i18n_noop("Kestic recovery kit for ‘%1’");

/// The repository address on a recovery kit, without a password that a URL might carry.
pub const KIT_ADDRESS: &str = i18n_noop("Repository address: %1");

/// The recovery passphrase on a recovery kit.
pub const KIT_PASSPHRASE: &str = i18n_noop("Recovery passphrase: %1");

/// Access to a REST server with a login, with the user name; the server password is not on the
/// kit.
pub const KIT_ACCESS_LOGIN: &str = i18n_noop("Server access: user name %1 and the server password");

/// Access to an SFTP server, with the user name; the SSH key is not on the kit.
pub const KIT_ACCESS_SSH_KEY: &str = i18n_noop("Server access: user %1 with your SSH key");

/// Access to S3 storage; the keys are not on the kit.
pub const KIT_ACCESS_KEYS: &str =
    i18n_noop("Storage access: your S3 access key ID and secret access key");

/// Access through environment variables, with their names; the values are not on the kit.
pub const KIT_ACCESS_VARIABLES: &str =
    i18n_noop("Storage access: the values of these variables: %1");

/// What the kit is for and how to use it with restic alone, with the repository address.
pub const KIT_USAGE: &str = i18n_noop(
    "With this passphrase, the backups can be read without this computer and without the saved password, also with restic alone: restic -r %1 snapshots",
);

/// Warning on a recovery kit and when saving it as a file.
pub const KIT_PLAIN_TEXT: &str = i18n_noop(
    "Anyone can read the password in this kit. Print it, or keep it on a separate, safe medium, not in a backed-up folder.",
);

/// Warning shown when a recovery kit was saved inside the source of a backup.
pub const KIT_FILE_IN_SOURCE: &str = i18n_noop(
    "Recovery kit saved inside a backed-up folder. Move it to a password manager or separate medium and delete this copy afterwards.",
);

/// Refusal to save a recovery kit over an existing file.
pub const KIT_FILE_EXISTS: &str =
    i18n_noop("A file with this name already exists. Choose another name.");

/// Refusal to save a recovery kit before Kestic knows the backup sources it checks against.
pub const KIT_FILE_SOURCES_UNKNOWN: &str =
    i18n_noop("Kestic cannot check the backed-up folders yet. Try again in a moment.");

/// A recovery kit file that could not be written, with the reason.
pub const KIT_FILE_FAILED: &str = i18n_noop("The kit could not be saved: %1");

/// Read-back verification of a written recovery kit file failed due to an I/O error.
pub const KIT_FILE_READ_BACK_FAILED: &str =
    i18n_noop("The saved kit could not be verified when reading it back: %1");

/// Read-back verification found that the target is not a regular file.
pub const KIT_FILE_READ_BACK_NOT_FILE: &str =
    i18n_noop("The saved kit could not be verified because the path is not a regular file.");

/// Read-back verification found that the read bytes differed from the written kit.
pub const KIT_FILE_READ_BACK_MISMATCH: &str =
    i18n_noop("The saved kit did not match when reading it back, so it was removed.");

/// Refusal to write an empty recovery kit.
pub const KIT_TEXT_EMPTY: &str = i18n_noop("There is no recovery kit to save yet.");

/// The chosen removable drive mount point is missing or no longer a directory.
pub const KIT_DRIVE_UNAVAILABLE: &str =
    i18n_noop("The selected removable drive is no longer available.");

/// Recovery kit written to a removable drive, verified by reading it back, with unmount advice.
pub const KIT_DRIVE_SAVED: &str = i18n_noop(
    "Recovery kit saved to “%1” and verified. Safely eject the drive now so the kit stays separate from this computer.",
);

/// Recovery kit written to a removable drive that is inside a backup source.
pub const KIT_DRIVE_SAVED_IN_SOURCE: &str = i18n_noop(
    "Recovery kit saved to “%1” and verified, but this folder is part of a backup. Move the kit to a separate drive, delete this copy, and safely eject the drive.",
);

#[cfg(test)]
mod tests;
