// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn kio_scheme_is_found_only_for_network_addresses() {
    assert_eq!(kio_address_scheme("smb://nas/share"), Some("smb"));
    assert_eq!(kio_address_scheme("sftp://host/x"), Some("sftp"));
    assert_eq!(kio_address_scheme("remote:/"), Some("remote"));
    assert_eq!(kio_address_scheme("/mnt/backup"), None);
    assert_eq!(kio_address_scheme("/mnt/a:b"), None);
    assert_eq!(kio_address_scheme("file:///mnt/backup"), None);
    assert_eq!(kio_address_scheme("backups"), None);
}

#[test]
fn display_drops_user_and_password() {
    assert_eq!(
        address_for_display("smb://user:secret@nas/share"),
        "smb://nas/share"
    );
    assert_eq!(address_for_display("smb://nas/share"), "smb://nas/share");
    assert_eq!(address_for_display("smb://nas/a@b"), "smb://nas/a@b");
    assert_eq!(address_for_display("smb://user:pa/ss@nas/x"), "smb://nas/x");
}

#[test]
fn file_urls_are_decoded() {
    assert_eq!(
        local_path_from_dialog_url("file:///media/user/My%20Disk/b%C3%BCro"),
        Ok(PathBuf::from("/media/user/My Disk/büro"))
    );
    assert_eq!(
        local_path_from_dialog_url("file://localhost/mnt/x"),
        Ok(PathBuf::from("/mnt/x"))
    );
    assert_eq!(
        local_path_from_dialog_url("/mnt/100%"),
        Ok(PathBuf::from("/mnt/100%"))
    );
    assert_eq!(
        local_path_from_dialog_url("file:///a/%+1"),
        Ok(PathBuf::from("/a/%+1"))
    );
    assert_eq!(
        local_path_from_dialog_url("file://nas/share"),
        Err(NotALocalPath("file://nas/share".to_string()))
    );
}

/// AC-M7-496-1 (a): encodes special path characters into RFC 3986 `file://` URLs.
#[test]
fn file_url_encodes_special_characters() {
    assert_eq!(
        file_url(Path::new("/home/user/Restored/My Folder #1/äöü?100%")),
        "file:///home/user/Restored/My%20Folder%20%231/%C3%A4%C3%B6%C3%BC%3F100%25"
    );
}

#[test]
fn unwritable_local_repo_is_detected_for_dir_and_locks() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    let locks = repo.join("locks");
    std::fs::create_dir_all(&locks).expect("mkdir");
    let dest =
        Destination::new("Local", DestinationKind::Local { path: repo.clone() }).expect("dest");
    assert!(!is_local_repo_unwritable(&dest));

    std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let locked_unwritable = is_local_repo_unwritable(&dest);
    std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o755)).ok();
    assert!(locked_unwritable);

    std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let dir_unwritable = is_local_repo_unwritable(&dest);
    std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o755)).ok();
    assert!(dir_unwritable);
}
