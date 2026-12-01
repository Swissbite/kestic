// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! A private stand-in for `$XDG_RUNTIME_DIR`, for tests that run restic in-process and pass the
//! runtime directory explicitly.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// A temp directory with mode 0700, the same for the whole test process; it is never the
/// user's runtime directory.
pub fn private_runtime_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::Builder::new()
            .prefix("kestic-test-run-")
            .tempdir()
            .expect("create private runtime dir")
            .keep();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .expect("chmod 0700 runtime dir");
        dir
    })
}
