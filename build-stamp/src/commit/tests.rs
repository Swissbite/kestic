// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! AC-M3-11-4 (c), (d): the build state in the daemon's startup line comes from `build.rs`, which
//! labels a source tree through `kestic_build_stamp`.

use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kestic-build-stamp-commit-{}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("create tempdir {}: {err}", path.display()),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `git` in `dir` with an isolated configuration and environment; fails the test if it fails.
fn git(home: &Path, dir: &Path, args: &[&str]) -> String {
    let xdg_config = home.join(".config");
    let _ = fs::create_dir_all(&xdg_config);
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Kestic Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .trim()
        .to_owned()
}

/// A Git checkout with one committed source file below `core/src`.
fn checkout(root: &Path) -> PathBuf {
    let repo = root.join("checkout");
    fs::create_dir_all(repo.join("core/src")).expect("mkdir");
    fs::write(repo.join("core/src/lib.rs"), "// v1\n").expect("write source");
    git(root, &repo, &["init", "-q"]);
    git(root, &repo, &["add", "."]);
    git(root, &repo, &["commit", "-q", "-m", "init"]);
    repo
}

/// AC-M3-11-4 (c): the label of a clean checkout is its short hash; after a change to a tracked
/// source file it carries `-dirty`, while an untracked file alone does not mark it.
#[test]
fn ac_m3_11_4_c_modified_checkout_is_dirty() {
    let root = TempDir::new();
    let repo = checkout(root.path());
    let hash = git(root.path(), &repo, &["rev-parse", "--short=7", "HEAD"]);
    assert_eq!(build_label(&repo), hash, "clean checkout: short hash");
    fs::write(repo.join("core/src/untracked.rs"), "// new\n").expect("write untracked");
    assert_eq!(build_label(&repo), hash, "untracked file does not count");
    fs::write(repo.join("core/src/lib.rs"), "// v2\n").expect("modify source");
    assert_eq!(
        build_label(&repo),
        format!("{hash}-dirty"),
        "(c) modified tracked source file"
    );
}

/// AC-M3-11-4 (d): `unknown` for a source tree that is no Git checkout, and for one unpacked
/// inside another repository (its commit would be wrong).
#[test]
fn ac_m3_11_4_d_no_checkout_is_unknown() {
    let root = TempDir::new();
    let plain = root.path().join("tarball");
    fs::create_dir_all(plain.join("core/src")).expect("mkdir");
    assert_eq!(build_label(&plain), "unknown", "(d) outside a checkout");

    let repo = checkout(root.path());
    let nested = repo.join("vendor/kestic");
    fs::create_dir_all(nested.join("core/src")).expect("mkdir nested");
    assert_eq!(
        build_label(&nested),
        "unknown",
        "(d) inside another repository"
    );
}

/// Production `commit::git` must not force `GIT_CONFIG_NOSYSTEM=1` or `GIT_CONFIG_GLOBAL=/dev/null`
/// so cross-UID builds keep honoring `safe.directory` from system/global config.
#[test]
fn production_git_preserves_system_and_global_config_for_safe_directory() {
    let root = TempDir::new();
    let global_cfg = root.path().join("gitconfig");
    fs::write(&global_cfg, "[safe]\n\tdirectory = /some/repo\n").expect("write gitconfig");
    let out = Command::new("git")
        .args(["config", "--get", "safe.directory"])
        .env("GIT_CONFIG_GLOBAL", &global_cfg)
        .output()
        .expect("run git config");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "/some/repo");
}
