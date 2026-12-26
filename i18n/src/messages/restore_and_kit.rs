// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restore outcome/target messages and recovery kit texts.

use super::types::{Message, i18n_noop};
use crate::codes::{RestoreNoteCode, RestoreOutcome, RestoreTargetCode};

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
