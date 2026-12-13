// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for the root-scoped 1-level exclude folder picker backend (#549).

use super::{
    ExcludeStatus, FolderPickerEntry, FolderPickerSession, classify_exclude_status,
    fetch_picker_dir, is_within_picker_root, list_subfolders_one_level, resolve_picker_root,
};
use kestic_core::excludes::merge_exclude_folders;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn path(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> Result<TempDir, std::io::Error> {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("kestic-fc-test-{}-{seq}", std::process::id()));
    fs::create_dir_all(&path)?;
    Ok(TempDir(path))
}

#[test]
fn issue_549_one_level_listing_skips_files_and_symlinks() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir(root.join("zebra")).expect("mkdir zebra");
    fs::create_dir(root.join("Alpha")).expect("mkdir Alpha");
    fs::create_dir(root.join(".cache")).expect("mkdir .cache");
    fs::create_dir(root.join("Alpha/nested_only")).expect("mkdir nested");
    fs::write(root.join("file.txt"), b"hello").expect("write file");
    symlink(root.join("Alpha"), root.join("link_to_alpha")).expect("symlink");

    let entries = list_subfolders_one_level(root, root, Some(root)).expect("list root");
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec![".cache", "Alpha", "zebra"]);
    assert!(entries[0].is_hidden);
    assert!(!entries[1].is_hidden);
    assert_eq!(entries[1].rule, "$HOME/Alpha");
    assert_eq!(entries[2].rule, "$HOME/zebra");
}

#[test]
fn issue_549_root_containment_rejects_escape_and_resolves_fallback() {
    let dir = tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let source = home.join("Projects");
    fs::create_dir_all(&source).expect("mkdir source");

    assert_eq!(
        resolve_picker_root(&source.to_string_lossy(), Some(&home)),
        source
    );
    assert_eq!(
        resolve_picker_root(&source.join("missing/sub").to_string_lossy(), Some(&home)),
        source
    );
    assert_eq!(resolve_picker_root("", Some(&home)), home);

    assert!(is_within_picker_root(&source, &source));
    assert!(is_within_picker_root(&source, &source.join("sub")));
    assert!(!is_within_picker_root(&source, &home));
    assert!(!is_within_picker_root(
        &source,
        &source.join("..").join("Other")
    ));

    let err = list_subfolders_one_level(&source, &home, Some(&home)).expect_err("outside root");
    assert!(!err.is_empty());
}

#[test]
fn issue_549_unreadable_dir_returns_calm_error() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    let locked = root.join("locked");
    fs::create_dir(&locked).expect("mkdir locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod 000");

    let result = list_subfolders_one_level(root, &locked, Some(root));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("restore perms");

    // When running as non-root, read_dir fails calmly with a non-empty message.
    let err = result.expect_err("unreadable dir should return calm error");
    assert!(!err.is_empty());
}

#[test]
fn issue_549_classify_already_and_parent_excluded() {
    let home = PathBuf::from("/home/testuser");
    let existing = vec![
        "$HOME/Projects".to_string(),
        "/var/cache/custom".to_string(),
    ];

    assert_eq!(
        classify_exclude_status("$HOME/Projects", &existing, Some(&home)),
        ExcludeStatus::AlreadyExcluded
    );
    assert_eq!(
        classify_exclude_status("/home/testuser/Projects", &existing, Some(&home)),
        ExcludeStatus::AlreadyExcluded
    );
    assert_eq!(
        classify_exclude_status("$HOME/Projects/sub", &existing, Some(&home)),
        ExcludeStatus::ParentExcluded
    );
    assert_eq!(
        classify_exclude_status("/var/cache/custom/tmp", &existing, Some(&home)),
        ExcludeStatus::ParentExcluded
    );
    assert_eq!(
        classify_exclude_status("$HOME/Documents", &existing, Some(&home)),
        ExcludeStatus::Available
    );
}

#[test]
fn issue_549_ram_cache_hits_and_clears_on_close() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir(root.join("one")).expect("mkdir one");

    let session = Mutex::new(Some(FolderPickerSession::new()));
    let gen1 = {
        let mut guard = session.lock().expect("lock");
        guard.as_mut().expect("session").reset()
    };

    let first = fetch_picker_dir(&session, gen1, root, root, &[], Some(root)).expect("first");
    assert!(!first.from_cache);
    assert_eq!(first.entries.len(), 1);

    // Create a second folder on disk; cache hit must not re-read disk.
    fs::create_dir(root.join("two")).expect("mkdir two");
    let second = fetch_picker_dir(&session, gen1, root, root, &[], Some(root)).expect("second");
    assert!(second.from_cache);
    assert_eq!(second.entries.len(), 1);

    // Close clears the RAM cache.
    {
        let mut guard = session.lock().expect("lock");
        guard.as_mut().expect("session").close();
    }
    let gen2 = {
        let mut guard = session.lock().expect("lock");
        guard.as_mut().expect("session").reset()
    };
    let third = fetch_picker_dir(&session, gen2, root, root, &[], Some(root)).expect("third");
    assert!(!third.from_cache);
    assert_eq!(third.entries.len(), 2);
}

#[test]
fn issue_549_generation_discards_stale_reply() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir(root.join("sub")).expect("mkdir sub");

    let session = Mutex::new(Some(FolderPickerSession::new()));
    let stale_gen = {
        let mut guard = session.lock().expect("lock");
        guard.as_mut().expect("session").reset()
    };
    let newer_gen = {
        let mut guard = session.lock().expect("lock");
        guard.as_mut().expect("session").next_generation()
    };
    assert!(newer_gen > stale_gen);

    let stale = fetch_picker_dir(&session, stale_gen, root, root, &[], Some(root));
    assert!(stale.is_none());

    let mut s = FolderPickerSession::new();
    let g1 = s.reset();
    let _g2 = s.next_generation();
    let stored = s.store_if_current(
        g1,
        root.to_path_buf(),
        vec![FolderPickerEntry {
            name: "sub".to_string(),
            path: root.join("sub").to_string_lossy().into_owned(),
            rule: "$HOME/sub".to_string(),
            is_hidden: false,
            status: ExcludeStatus::Available,
        }],
    );
    assert!(!stored);
    assert!(s.cached_entries(root).is_none());
}

#[test]
fn issue_549_merge_exclude_folders_deduplicates_and_normalizes() {
    let home = PathBuf::from("/home/testuser");
    let existing = vec!["$HOME/.cache".to_string(), "/var/log".to_string()];
    let candidates = vec![
        "/home/testuser/.cache".to_string(),
        "/home/testuser/Projects".to_string(),
        "$HOME/Projects".to_string(),
        "/var/tmp/".to_string(),
        "/home/testuser/Downloads/../Music".to_string(),
    ];

    let merged = merge_exclude_folders(&existing, &candidates, Some(&home));
    assert_eq!(
        merged,
        vec!["$HOME/.cache", "/var/log", "$HOME/Projects", "/var/tmp",]
    );
}
