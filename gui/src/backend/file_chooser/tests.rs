// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for the root-scoped 1-level exclude folder picker backend (#549).

use super::{
    ExcludeStatus, FolderPickerEntry, FolderPickerSession, classify_exclude_status,
    classify_exclude_status_with_pending, fetch_picker_dir, is_within_picker_root,
    list_subfolders_one_level, resolve_picker_root, toggle_pending_exclude_rule,
};
use kestic_core::excludes::{has_excluded_descendant, merge_exclude_folders};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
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

/// AC-M8-549-1 (b), AC-M8-549-4: 1-level `read_dir` skips files, symlinks, non-UTF-8 and
/// newline names, does not recurse, and sorts case-insensitively.
#[test]
fn issue_549_one_level_listing_skips_files_and_symlinks() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir(root.join("zebra")).expect("mkdir zebra");
    fs::create_dir(root.join("Alpha")).expect("mkdir Alpha");
    fs::create_dir(root.join(".cache")).expect("mkdir .cache");
    fs::create_dir(root.join("Alpha/nested_only")).expect("mkdir nested");
    fs::create_dir(root.join("bad\ndir")).expect("mkdir newline dir");
    fs::create_dir(root.join(OsString::from_vec(b"bad\xffdir".to_vec())))
        .expect("mkdir non-utf8 dir");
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

/// AC-M8-549-1 (a), (b): root resolution falls back to nearest existing non-root ancestor or
/// `$HOME`, and rejects `..` traversal, outside-root paths, and symlink escapes.
#[test]
fn issue_549_root_containment_rejects_escape_and_resolves_fallback() {
    let dir = tempdir().expect("tempdir");
    let home = dir.path().join("home");
    let source = home.join("Projects");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&source).expect("mkdir source");
    fs::create_dir_all(&outside).expect("mkdir outside");
    symlink(&outside, source.join("escape")).expect("symlink escape");

    assert_eq!(
        resolve_picker_root(&source.to_string_lossy(), Some(&home)),
        source
    );
    assert_eq!(
        resolve_picker_root(&source.join("missing/sub").to_string_lossy(), Some(&home)),
        source
    );
    assert_eq!(
        resolve_picker_root("/nonexistent-top-xyz-549/sub", Some(&home)),
        home
    );
    let spaced_src = home.join("src ");
    fs::create_dir_all(&spaced_src).expect("mkdir spaced_src");
    assert_eq!(
        resolve_picker_root(&spaced_src.to_string_lossy(), Some(&home)),
        spaced_src
    );
    assert_eq!(resolve_picker_root("/", Some(&home)), Path::new("/"));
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
    let sym_err =
        list_subfolders_one_level(&source, &source.join("escape"), Some(&home)).expect_err("sym");
    assert!(!sym_err.is_empty());
}

/// AC-M8-549-1 (c): unreadable directories return a calm error without crashing.
#[test]
fn issue_549_unreadable_dir_returns_calm_error() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    let locked = root.join("locked");
    fs::create_dir(&locked).expect("mkdir locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod 000");

    let result = list_subfolders_one_level(root, &locked, Some(root));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("restore perms");

    let err = result.expect_err("unreadable dir should return calm error");
    assert!(!err.is_empty());
}

/// AC-M8-549-3 (a): classifies `AlreadyExcluded`, `ParentExcluded`, and `Available`, preserving
/// trailing-space folder names as distinct from trimmed rules.
#[test]
fn issue_549_classify_already_and_parent_excluded() {
    let home = PathBuf::from("/home/testuser");
    let existing = vec![
        "$HOME/Projects".to_string(),
        "/var/cache/custom".to_string(),
        "$HOME/foo".to_string(),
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
    assert_eq!(
        classify_exclude_status("$HOME/foo ", &existing, Some(&home)),
        ExcludeStatus::Available
    );
    let spaced_existing = vec!["$HOME/foo ".to_string()];
    assert_eq!(
        classify_exclude_status("$HOME/foo ", &spaced_existing, Some(&home)),
        ExcludeStatus::AlreadyExcluded
    );
    assert_eq!(
        classify_exclude_status("$HOME/foo /bar", &spaced_existing, Some(&home)),
        ExcludeStatus::ParentExcluded
    );
    assert_eq!(
        classify_exclude_status("$HOME/foo", &spaced_existing, Some(&home)),
        ExcludeStatus::Available
    );
    assert_eq!(
        classify_exclude_status("$HOME/foo/bar", &spaced_existing, Some(&home)),
        ExcludeStatus::Available
    );

    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("foo /bar")).expect("mkdir trailing space");
    let entries = list_subfolders_one_level(root, root, Some(root)).expect("list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].rule, "$HOME/foo ");
    let sub_entries =
        list_subfolders_one_level(root, &root.join("foo "), Some(root)).expect("list sub");
    assert_eq!(sub_entries.len(), 1);
    assert_eq!(sub_entries[0].rule, "$HOME/foo /bar");

    fs::create_dir_all(root.join("bad\nroot/sub")).expect("mkdir bad newline root");
    let nl_err =
        list_subfolders_one_level(root, &root.join("bad\nroot"), Some(root)).expect_err("newline");
    assert!(!nl_err.is_empty());
}

/// AC-M8-549-2 (a): RAM session cache serves repeated folder visits without disk I/O and clears
/// on close.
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

    let first = fetch_picker_dir(&session, gen1, root, root, &[], &[], Some(root)).expect("first");
    assert!(!first.from_cache);
    assert_eq!(first.entries.len(), 1);

    // Create a second folder on disk; cache hit must not re-read disk.
    fs::create_dir(root.join("two")).expect("mkdir two");
    let second =
        fetch_picker_dir(&session, gen1, root, root, &[], &[], Some(root)).expect("second");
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
    let third = fetch_picker_dir(&session, gen2, root, root, &[], &[], Some(root)).expect("third");
    assert!(!third.from_cache);
    assert_eq!(third.entries.len(), 2);
}

/// AC-M8-549-2 (b): monotonic generation counter discards stale async replies.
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

    let stale = fetch_picker_dir(&session, stale_gen, root, root, &[], &[], Some(root));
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

/// AC-M8-549-3 (b): `merge_exclude_folders` normalizes with `$HOME`, deduplicates, preserves
/// trailing spaces in folder rules, and rejects invalid/traversal candidates.
#[test]
fn issue_549_merge_exclude_folders_deduplicates_and_normalizes() {
    use kestic_core::excludes::normalize_folder_rule;
    let home = PathBuf::from("/home/testuser");
    assert_eq!(normalize_folder_rule("$HOME/..", Some(&home)), "/home");
    assert_eq!(
        normalize_folder_rule("$HOME/../../etc", Some(&home)),
        "/etc"
    );

    let existing = vec![
        "$HOME/.cache".to_string(),
        "/var/log".to_string(),
        "$HOME/../../etc".to_string(),
    ];
    let candidates = vec![
        "/home/testuser/.cache".to_string(),
        "/home/testuser/Projects".to_string(),
        "$HOME/Projects".to_string(),
        "/var/tmp/".to_string(),
        "/home/testuser/Downloads/../Music".to_string(),
        "/etc".to_string(),
        "$HOME/foo ".to_string(),
        "!negated".to_string(),
        "#comment".to_string(),
        "relative/dir".to_string(),
        "$HOME/..".to_string(),
        "$HOME/../../etc".to_string(),
    ];

    let merged = merge_exclude_folders(&existing, &candidates, Some(&home));
    assert_eq!(
        merged,
        vec![
            "$HOME/.cache",
            "/var/log",
            "$HOME/../../etc",
            "$HOME/Projects",
            "/var/tmp",
            "$HOME/foo ",
        ]
    );
}

/// AC-M8-549-3 (b): selecting a parent folder prunes nested pending child selections while
/// keeping sibling folders, and toggling the same normalized rule again unchecks it.
#[test]
fn issue_549_toggle_pending_prunes_children_and_keeps_siblings() {
    let home = PathBuf::from("/home/testuser");
    let mut pending = vec![
        "$HOME/Projects/Advent-of-code/gradle/wrapper".to_string(),
        "$HOME/Projects/Advent-of-code/build".to_string(),
        "$HOME/Projects/Advent-of-code-2/cache".to_string(),
    ];

    // Inner first, then outer: selecting the parent removes nested children, keeps sibling prefix.
    pending = toggle_pending_exclude_rule(&pending, "$HOME/Projects/Advent-of-code", Some(&home));
    assert_eq!(
        pending,
        vec![
            "$HOME/Projects/Advent-of-code-2/cache",
            "$HOME/Projects/Advent-of-code",
        ]
    );

    // Toggling the same rule again unchecks it cleanly.
    pending = toggle_pending_exclude_rule(
        &pending,
        "/home/testuser/Projects/Advent-of-code",
        Some(&home),
    );
    assert_eq!(pending, vec!["$HOME/Projects/Advent-of-code-2/cache"]);
}

/// AC-M8-549-3 (a): navigating into a folder whose ancestor is pending marks its children as
/// `ParentExcluded` while keeping the pending folder itself `Available` and uncheckable.
#[test]
fn issue_549_classify_pending_parent_excluded() {
    let home = PathBuf::from("/home/testuser");
    let existing = vec!["$HOME/.cache".to_string()];
    let pending = vec!["$HOME/Projects/Advent-of-code".to_string()];

    // Exact pending selection stays Available so the user can uncheck it.
    assert_eq!(
        classify_exclude_status_with_pending(
            "$HOME/Projects/Advent-of-code",
            &existing,
            &pending,
            Some(&home)
        ),
        ExcludeStatus::Available
    );
    // Strict descendant of pending selection is ParentExcluded.
    assert_eq!(
        classify_exclude_status_with_pending(
            "$HOME/Projects/Advent-of-code/gradle/wrapper",
            &existing,
            &pending,
            Some(&home)
        ),
        ExcludeStatus::ParentExcluded
    );
    // Sibling with shared string prefix stays Available.
    assert_eq!(
        classify_exclude_status_with_pending(
            "$HOME/Projects/Advent-of-code-2",
            &existing,
            &pending,
            Some(&home)
        ),
        ExcludeStatus::Available
    );
    // Saved existing rule still takes precedence as AlreadyExcluded.
    assert_eq!(
        classify_exclude_status_with_pending("$HOME/.cache", &existing, &pending, Some(&home)),
        ExcludeStatus::AlreadyExcluded
    );
}

/// AC-M8-549-3 (b): browsing from an ancestor of `$HOME` produces `"$HOME"` as `entry.rule` so
/// toggling it in pending selection matches the UI checkbox state.
#[test]
fn issue_549_ancestor_browse_home_rule_matches_pending_toggle() {
    let dir = tempdir().expect("tempdir");
    let parent = dir.path().join("home");
    let home = parent.join("alice");
    fs::create_dir_all(&home).expect("mkdir home");

    let entries = list_subfolders_one_level(&parent, &parent, Some(&home)).expect("list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].rule, "$HOME");

    let pending = toggle_pending_exclude_rule(&[], &entries[0].rule, Some(&home));
    assert!(pending.contains(&entries[0].rule));
}

/// Issue #610 (2a): `has_excluded_descendant` returns true when a saved or pending rule is a
/// strict descendant of `rule`, and false for exact matches, sibling prefixes, or unrelated paths.
#[test]
fn issue_610_has_excluded_descendant_checks_saved_and_pending() {
    let home = PathBuf::from("/home/testuser");
    let existing = vec![
        "/home/testuser/Projects/Advent-of-code/gradle/wrapper".to_string(),
        "$HOME/Projects/Advent-of-code-2/cache".to_string(),
    ];
    let pending = vec!["$HOME/Documents/Taxes/2025".to_string()];

    // Strict descendant in existing rules (with /home/... vs $HOME normalization).
    assert!(has_excluded_descendant(
        "$HOME/Projects/Advent-of-code",
        &existing,
        &pending,
        Some(&home),
    ));
    // Strict descendant in pending rules.
    assert!(has_excluded_descendant(
        "$HOME/Documents",
        &existing,
        &pending,
        Some(&home),
    ));
    // Exact match is not a strict descendant.
    assert!(!has_excluded_descendant(
        "$HOME/Documents/Taxes/2025",
        &existing,
        &pending,
        Some(&home),
    ));
    // Sibling prefix must not false-positive.
    assert!(!has_excluded_descendant(
        "$HOME/Projects/Advent-of-code-3",
        &existing,
        &pending,
        Some(&home),
    ));
    // Unrelated folder is false.
    assert!(!has_excluded_descendant(
        "$HOME/Music",
        &existing,
        &pending,
        Some(&home),
    ));
}
