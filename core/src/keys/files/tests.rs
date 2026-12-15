// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_test_support::password::strong_password;
use std::os::unix::fs::{MetadataExt, symlink};

/// A fresh directory standing in for `$XDG_RUNTIME_DIR` (mode 0700).
fn runtime_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).expect("chmod");
    dir
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).expect("metadata").mode() & 0o777
}

fn secret(s: &str) -> SecretText {
    SecretText::from_string(s.to_owned())
}

/// AC-M6-02-9: an unset, empty, relative, missing, non-directory, symlinked, foreign or open
/// runtime directory is refused; nothing is created there.
#[test]
fn ac_m6_02_9_runtime_dir_matrix_refusals() {
    let base = runtime_dir();
    let file = base.path().join("file");
    fs::write(&file, b"x").expect("file");
    let link = base.path().join("link");
    symlink(base.path(), &link).expect("symlink");
    let open = base.path().join("open");
    fs::create_dir(&open).expect("dir");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("chmod");

    assert_eq!(
        KeyRuntimeDir::open(None).err(),
        Some(KeyFilesError::RuntimeDirMissing),
        "unset"
    );
    assert_eq!(
        KeyRuntimeDir::open(Some(OsStr::new(""))).err(),
        Some(KeyFilesError::RuntimeDirMissing),
        "empty"
    );
    for (what, value) in [
        ("relative", PathBuf::from("run/user")),
        ("missing", base.path().join("missing")),
        ("a file", file),
        ("a symlink", link),
        ("others can enter", open.clone()),
        ("owned by root", PathBuf::from("/")),
    ] {
        assert!(
            matches!(
                KeyRuntimeDir::open(Some(value.as_os_str())),
                Err(KeyFilesError::RuntimeDirUnusable(_))
            ),
            "{what} must be refused"
        );
    }
    assert!(
        !open.join("kestic").exists(),
        "nothing created in a refused directory"
    );
}

/// AC-M6-02-9: `kestic/` or `kestic/pw/` as a symlink is refused; an own `kestic/` with a
/// broader mode is narrowed to 0700.
#[test]
fn ac_m6_02_9_runtime_subdirectories() {
    let base = runtime_dir();
    let elsewhere = runtime_dir();
    symlink(elsewhere.path(), base.path().join("kestic")).expect("symlink kestic");
    assert!(
        KeyRuntimeDir::open(Some(base.path().as_os_str())).is_err(),
        "kestic symlink"
    );

    let base = runtime_dir();
    fs::create_dir(base.path().join("kestic")).expect("kestic");
    symlink(elsewhere.path(), base.path().join("kestic/pw")).expect("symlink pw");
    assert!(
        KeyRuntimeDir::open(Some(base.path().as_os_str())).is_err(),
        "pw symlink"
    );

    let base = runtime_dir();
    let kestic = base.path().join("kestic");
    fs::create_dir(&kestic).expect("kestic");
    fs::set_permissions(&kestic, fs::Permissions::from_mode(0o755)).expect("chmod");
    let dir = KeyRuntimeDir::open(Some(base.path().as_os_str())).expect("own dir narrowed");
    assert_eq!(mode(&kestic), 0o700, "kestic/ narrowed to 0700");
    assert_eq!(mode(dir.password_dir()), 0o700, "pw/ is 0700");
    assert_eq!(mode(&kestic.join("key-flows")), 0o700, "key-flows/ is 0700");
}

/// AC-M6-02-9: callers that open a fresh runtime directory at the same time (for example two
/// connection checks) all succeed and get private subdirectories.
#[test]
fn ac_m6_02_9_concurrent_first_open() {
    for _ in 0..20 {
        let dir = runtime_dir();
        let path = dir.path().to_path_buf();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let opened: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let barrier = std::sync::Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    KeyRuntimeDir::open(Some(path.as_os_str())).map(|_| ())
                })
            })
            .collect();
        for handle in opened {
            assert_eq!(
                handle.join().expect("thread"),
                Ok(()),
                "every caller opens it"
            );
        }
        assert_eq!(mode(&path.join("kestic/pw")), 0o700, "pw/ stays private");
    }
}

/// AC-M6-02-9 (b), (c): the password file is 0600 even under umask 0, holds exactly the bytes
/// without a newline, never replaces an existing file, and is gone when its guard is dropped.
/// The umask belongs to the whole process: the test runs in a child process of its own, so the
/// other tests of this binary never create files or folders under umask 0 or 0277.
#[test]
fn ac_m6_02_9_password_file() {
    kestic_test_support::gui::run_with_temp_home(
        "keys::files::tests::ac_m6_02_9_password_file",
        "KESTIC_CORE_M6_02_9_UMASK_INNER",
        |_| password_file_under_umask(),
    );
}

fn password_file_under_umask() {
    let base = runtime_dir();
    let dir = KeyRuntimeDir::open(Some(base.path().as_os_str())).expect("dir");
    let previous = rustix::process::umask(rustix::fs::Mode::empty());
    let new = strong_password();
    let file = dir.write_password(&secret(&new)).expect("file");
    rustix::process::umask(previous);
    assert_eq!(mode(file.path()), 0o600, "(b) mode 0600");
    assert_eq!(
        fs::read(file.path()).expect("read"),
        new.as_bytes(),
        "(b) exact bytes"
    );
    let name = file
        .path()
        .file_name()
        .and_then(OsStr::to_str)
        .expect("name");
    assert!(
        name.starts_with(&format!("pw-{}-", std::process::id())),
        "{name}"
    );
    assert!(file.path().starts_with(dir.password_dir()), "(b) below pw/");
    let path = file.path().to_path_buf();
    drop(file);
    assert!(!path.exists(), "(c) deleted with its guard");

    let under_umask = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o277));
    let narrow = dir.write_password(&secret(&strong_password()));
    rustix::process::umask(under_umask);
    let narrow = narrow.expect("file under umask 0277");
    assert_eq!(mode(narrow.path()), 0o600, "0600 also under umask 0277");
}

/// AC-M6-02-9: cleanup removes only password files of processes that no longer run; files of
/// this daemon and of other running processes, and other names, stay.
#[test]
fn ac_m6_02_9_cleanup_touches_only_orphaned_files() {
    let base = runtime_dir();
    let dir = KeyRuntimeDir::open(Some(base.path().as_os_str())).expect("dir");
    let own = dir
        .write_password(&secret(&strong_password()))
        .expect("own file");
    let pw = dir.password_dir().to_path_buf();
    let other_running = pw.join("pw-1-AAAAAAAA");
    let orphaned = pw.join("pw-4294967294-BBBBBBBB");
    let unrelated = pw.join("notes");
    for path in [&other_running, &orphaned, &unrelated] {
        fs::write(path, b"x").expect("write");
    }
    assert_eq!(
        dir.remove_orphaned_password_files(),
        1,
        "only the orphaned file"
    );
    assert!(own.path().exists(), "this daemon's file stays");
    assert!(other_running.exists(), "a running process's file stays");
    assert!(!orphaned.exists(), "orphaned file removed");
    assert!(unrelated.exists(), "other names stay");
    assert_eq!(
        dir.remove_own_password_files(),
        1,
        "shutdown removes own files"
    );
    assert!(!own.path().exists());
}

fn record(destination: &str) -> FlowRecord {
    FlowRecord {
        kind: FlowKind::CreateRecoveryKit,
        destination_id: destination.to_owned(),
        before_ids: vec!["a".repeat(64)],
        new_id: None,
        started: "2026-11-27T20:00:00Z".to_owned(),
        pid: std::process::id(),
    }
}

/// AC-M6-02-10: flow records are written atomically with mode 0600, read back per destination,
/// a torn record is reported as unreadable, and removing it leaves the password files alone.
#[test]
fn ac_m6_02_10_flow_records() {
    let base = runtime_dir();
    let dir = KeyRuntimeDir::open(Some(base.path().as_os_str())).expect("dir");
    let destination = DestinationId::parse("abcdefgh").expect("id");
    let file = dir
        .write_password(&secret(&strong_password()))
        .expect("pw file");
    dir.write_record(&record("abcdefgh")).expect("record");
    let path = base.path().join("kestic/key-flows/key-flow-abcdefgh.json");
    assert_eq!(mode(&path), 0o600, "record mode");
    let found = dir.read_records();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].record.as_ref(), Some(&record("abcdefgh")));
    assert!(
        !fs::read_dir(base.path().join("kestic/key-flows"))
            .expect("list")
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(".tmp")),
        "no temp file left"
    );

    fs::write(
        base.path().join("kestic/key-flows/key-flow-zzzzzzzz.json"),
        b"{\"kind\":",
    )
    .expect("torn");
    let found = dir.read_records();
    assert_eq!(found.len(), 2, "torn record still found");
    assert_eq!(found[1].destination.as_str(), "zzzzzzzz");
    assert_eq!(found[1].record, None, "torn record unreadable");

    dir.remove_record(&destination).expect("remove");
    assert!(!path.exists(), "record removed");
    assert!(file.path().exists(), "password file untouched");
    assert!(
        !record("abcdefgh").owner_runs(),
        "own record is no other running owner"
    );
}
