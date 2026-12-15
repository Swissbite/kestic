// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{AtomicWriteOptions, write_atomic};
use std::fs;
use std::os::unix::fs::PermissionsExt;

#[test]
fn write_atomic_creates_parent_sets_mode_and_replaces_existing_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let target = tmp.path().join("nested").join("data.txt");

    write_atomic(
        &target,
        b"first",
        AtomicWriteOptions {
            temp_prefix: "test",
            file_mode: Some(0o600),
            dir_mode: Some(0o700),
            sync_parent_dir: true,
        },
    )
    .expect("initial write");

    assert_eq!(fs::read(&target).expect("read"), b"first");
    let mode = fs::metadata(&target).expect("stat").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    write_atomic(
        &target,
        b"second",
        AtomicWriteOptions {
            temp_prefix: "test",
            file_mode: Some(0o600),
            dir_mode: None,
            sync_parent_dir: false,
        },
    )
    .expect("overwrite");
    assert_eq!(fs::read(&target).expect("read"), b"second");

    // No temp files left behind in parent directory.
    let leftover: Vec<_> = fs::read_dir(target.parent().expect("parent"))
        .expect("read_dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftover.is_empty(), "leftover tmp files: {leftover:?}");
}
