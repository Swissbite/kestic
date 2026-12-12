// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup source types (`Source`, `SourceKind`, `SourceIdentity`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Kind of backup source (glossary: `Source`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    #[default]
    Folder,
    Drive,
}

/// Persistent hardware/mount identity for a removable or mounted drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceIdentity {
    /// Block device filesystem UUID (resolved via udev / `/dev/disk/by-uuid`, never mountinfo).
    FsUuid { fs_uuid: String },
    /// Filesystem without UUID (e.g. `nfs4`, `sshfs`, `tmpfs`).
    MountSource {
        mount_source: String,
        fs_type: String,
    },
}

/// Backup source directory/drive (glossary: `Source`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    #[serde(default)]
    pub kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<SourceIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drive_label: Option<String>,
}

impl Source {
    /// Creates a [`Source`] of kind [`SourceKind::Folder`].
    pub fn folder(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            kind: SourceKind::Folder,
            identity: None,
            drive_label: None,
        }
    }

    /// Creates a [`Source`] of kind [`SourceKind::Drive`].
    pub fn drive(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            kind: SourceKind::Drive,
            identity: None,
            drive_label: None,
        }
    }

    /// Creates a [`Source`] of kind [`SourceKind::Drive`] with detected identity & label.
    pub fn drive_with_identity(
        path: impl Into<PathBuf>,
        identity: Option<SourceIdentity>,
        drive_label: Option<String>,
    ) -> Self {
        Self {
            path: path.into(),
            kind: SourceKind::Drive,
            identity,
            drive_label,
        }
    }
}
