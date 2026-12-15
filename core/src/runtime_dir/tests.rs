// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{RuntimeDirError, ensure_private_dir, validate_runtime_base};
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

#[test]
fn validate_runtime_base_rejects_missing_relative_symlink_and_open_mode() {
    assert!(matches!(
        validate_runtime_base(None),
        Err(RuntimeDirError::Missing)
    ));
    assert!(matches!(
        validate_runtime_base(Some(Path::new(""))),
        Err(RuntimeDirError::Missing)
    ));
    assert!(matches!(
        validate_runtime_base(Some(Path::new("relative/dir"))),
        Err(RuntimeDirError::Unusable(_))
    ));

    let tmp = tempfile::tempdir().expect("tempdir");
    let target = tmp.path().join("real");
    fs::create_dir(&target).expect("mkdir");
    fs::set_permissions(&target, Permissions::from_mode(0o700)).expect("chmod 0700");

    let link = tmp.path().join("link");
    symlink(&target, &link).expect("symlink");
    assert!(matches!(
        validate_runtime_base(Some(&link)),
        Err(RuntimeDirError::Unusable(_))
    ));
    // Trailing slash on a symlink must still be rejected.
    let link_slash = Path::new(&format!("{}/", link.display())).to_path_buf();
    assert!(matches!(
        validate_runtime_base(Some(&link_slash)),
        Err(RuntimeDirError::Unusable(_))
    ));

    fs::set_permissions(&target, Permissions::from_mode(0o755)).expect("chmod 0755");
    assert!(matches!(
        validate_runtime_base(Some(&target)),
        Err(RuntimeDirError::Unusable(_))
    ));

    fs::set_permissions(&target, Permissions::from_mode(0o700)).expect("chmod 0700");
    let (base, uid) = validate_runtime_base(Some(&target)).expect("valid runtime dir");
    assert_eq!(base, target);

    let sub = base.join("kestic");
    ensure_private_dir(&sub, uid).expect("create private subdir");
    let mode = fs::symlink_metadata(&sub)
        .expect("stat")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);
}
