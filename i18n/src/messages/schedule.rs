// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Schedule, relative time, and precondition/skip reason messages.

use super::errors::{DESTINATION_UNREACHABLE, SOURCE_UNAVAILABLE};
use super::types::{Message, UiText, i18n_noop, i18np_noop};
use crate::codes::{
    BlockedReason, ErrorKind, PendingReasonCode, RecoveryAction, SkipReason, SourceStatus,
};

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
            Some(Self::PathMissing) | None => SOURCE_UNAVAILABLE,
        })
    }
}

impl BlockedReason {
    /// Availability reason next to «Back Up Now».
    pub fn message(self, source_status: Option<SourceStatus>) -> Message {
        match self {
            Self::SourceUnavailable => SourceStatus::message(source_status),
            Self::DestinationUnreachable => Message::new(DESTINATION_UNREACHABLE),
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
            Some(ErrorKind::Locked) => i18n_noop("choose ‘Release Lock…’ on the destination"),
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
