// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic status, connection test, key flow, and restic install messages.

use super::errors::{credentials_not_entered_message, other_repository_message};
use super::types::{Message, UiText, i18n_noop};
use crate::codes::{
    BlockingKind, ConnectionNoteCode, ConnectionTestCode, ErrorKind, ResticInstallCode,
    ResticInstallOutcome, ResticInstallPhase, ResticPathProblem, ResticStatusCode,
    ServiceErrorCode,
};

/// Why a recovery kit cannot be created now: the destination is not reachable.
pub const KIT_BLOCK_UNREACHABLE: &str = i18n_noop("First make the destination reachable");

/// Why a recovery kit cannot be created now: the password store is locked.
pub const KIT_BLOCK_SECRET_STORE_LOCKED: &str = i18n_noop("First unlock the password store");

/// Why a recovery kit cannot be created now: restic rejected the saved password.
pub const KIT_BLOCK_PASSWORD_REJECTED: &str = i18n_noop("First update the saved password");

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
