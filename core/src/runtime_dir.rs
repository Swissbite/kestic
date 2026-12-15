// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared `$XDG_RUNTIME_DIR` validation and private `0700` directory creation used by key flows
//! and FUSE mountpoints.

use rustix::process::getuid;
use std::fs::{self, DirBuilder, Metadata, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Why a runtime base or private subdirectory below `$XDG_RUNTIME_DIR` cannot be used.
#[derive(Debug)]
pub(crate) enum RuntimeDirError {
    Missing,
    Unusable(String),
    Io(io::Error),
}

impl From<io::Error> for RuntimeDirError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

fn unusable(path: &Path, why: &str) -> RuntimeDirError {
    RuntimeDirError::Unusable(format!("{}: {why}", path.display()))
}

/// Validates a `$XDG_RUNTIME_DIR` path: set, absolute, an existing non-symlink directory owned by
/// the current user with no group/other permission bits (`mode & 0o077 == 0`).
///
/// Strips trailing `/` or `/.` before `lstat` so symlinks are inspected directly rather than via
/// their target. Returns the normalized base path and current effective UID.
pub(crate) fn validate_runtime_base(
    runtime_dir: Option<&Path>,
) -> Result<(PathBuf, u32), RuntimeDirError> {
    let raw = runtime_dir
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or(RuntimeDirError::Missing)?;
    if !raw.is_absolute() {
        return Err(unusable(raw, "not an absolute path"));
    }
    let base: PathBuf = raw.components().collect();
    let uid = getuid().as_raw();
    let meta = fs::symlink_metadata(&base).map_err(|_| unusable(&base, "does not exist"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(unusable(&base, "not a directory"));
    }
    if meta.uid() != uid {
        return Err(unusable(&base, "owned by another user"));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(unusable(&base, "others can enter it"));
    }
    Ok((base, uid))
}

/// Ensures `path` exists as a real (non-symlink) `0700` directory owned by `uid`.
pub(crate) fn ensure_private_dir(path: &Path, uid: u32) -> Result<(), RuntimeDirError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => existing_private_dir(path, &meta, uid),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            match DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => {
                    fs::set_permissions(path, Permissions::from_mode(0o700))?;
                    Ok(())
                }
                // Another caller created it in between: check it like any existing directory.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let meta = fs::symlink_metadata(path)?;
                    existing_private_dir(path, &meta, uid)
                }
                Err(e) => Err(e.into()),
            }
        }
        Err(e) => Err(e.into()),
    }
}

fn existing_private_dir(path: &Path, meta: &Metadata, uid: u32) -> Result<(), RuntimeDirError> {
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(unusable(path, "not a directory"));
    }
    if meta.uid() != uid {
        return Err(unusable(path, "owned by another user"));
    }
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(path, Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
