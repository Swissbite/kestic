// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Error and warning messages shared between daemon and GUI.

use super::types::{Message, UiText, i18n_noop};
use crate::codes::ErrorKind;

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

pub(super) const DESTINATION_UNREACHABLE: &str = i18n_noop("Destination unreachable");
pub(super) const SOURCE_UNAVAILABLE: &str = i18n_noop("Source unavailable");

impl ErrorKind {
    /// Cause of a failed run or a run with warning. `exit_code` only matters for `unknown`
    /// errors; an `unknown` warning is «Backed up with warning».
    pub fn message(self, exit_code: Option<i32>, is_warning: bool) -> Message {
        let msgid = match self {
            Self::WrongPassword => i18n_noop("Saved password does not match"),
            Self::RepoMissing => i18n_noop("Repository is missing"),
            Self::Locked => i18n_noop("Repository is locked"),
            Self::DestinationUnreachable => DESTINATION_UNREACHABLE,
            Self::SourceUnavailable => SOURCE_UNAVAILABLE,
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
