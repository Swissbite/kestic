// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Atomic file replacement (temporary sibling file, `sync_all`, `rename`, cleanup on failure).

use crate::model::RunId;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

/// Options for [`write_atomic`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AtomicWriteOptions<'a> {
    /// Leading prefix of the temporary sibling filename (`.<temp_prefix>.<nonce>.tmp`).
    pub(crate) temp_prefix: &'a str,
    /// Optional POSIX file mode for the newly created temporary file (e.g. `Some(0o600)`).
    pub(crate) file_mode: Option<u32>,
    /// Optional POSIX directory mode when creating missing parent directories (e.g. `Some(0o700)`).
    pub(crate) dir_mode: Option<u32>,
    /// Whether to `sync_all` the parent directory after renaming into place.
    pub(crate) sync_parent_dir: bool,
}

/// Atomically replaces `path` with `content` by writing a unique sibling temp file, syncing it,
/// renaming it over `path`, and removing the temp file if any step fails.
pub(crate) fn write_atomic(
    path: &Path,
    content: &[u8],
    opts: AtomicWriteOptions<'_>,
) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Some(dir_mode) = opts.dir_mode {
        DirBuilder::new()
            .recursive(true)
            .mode(dir_mode)
            .create(dir)?;
    } else {
        fs::create_dir_all(dir)?;
    }

    let nonce = RunId::generate().map_err(|e| io::Error::other(e.to_string()))?;
    let temp = dir.join(format!(".{}.{nonce}.tmp", opts.temp_prefix));
    let written = (|| -> io::Result<()> {
        let mut open = OpenOptions::new();
        open.write(true).create_new(true);
        if let Some(mode) = opts.file_mode {
            open.mode(mode);
        }
        let mut file = open.open(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        if opts.sync_parent_dir {
            File::open(dir)?.sync_all()?;
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests;
