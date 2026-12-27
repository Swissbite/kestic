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
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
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

fn run_isolated_test(
    test_name: &str,
    inner_var: &str,
    extra_env: &[(&str, &str)],
    body: impl FnOnce(&Path),
) {
    if std::env::var_os(inner_var).is_some() {
        let root = PathBuf::from(std::env::var_os("HOME").expect("HOME set in inner"));
        body(&root);
        return;
    }
    let root = TempDir::new();
    let xdg_config = root.path().join("xdg-config");
    let xdg_data = root.path().join("xdg-data");
    let xdg_cache = root.path().join("xdg-cache");
    let xdg_state = root.path().join("xdg-state");
    let xdg_runtime = root.path().join("xdg-runtime");
    for dir in [&xdg_config, &xdg_data, &xdg_cache, &xdg_state, &xdg_runtime] {
        fs::create_dir_all(dir).expect("mkdir isolated xdg dir");
    }
    let exe = std::env::current_exe().expect("current test exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", test_name, "--nocapture"])
        .env(inner_var, "1")
        .env("HOME", root.path())
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_RUNTIME_DIR", &xdg_runtime)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_CONFIG_SYSTEM")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_CONFIG_NOSYSTEM");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn isolated test");
    assert!(
        out.status.success(),
        "isolated test {test_name} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Runs `git` in `dir` with an isolated configuration and environment; fails the test if it fails.
fn git(dir: &Path, args: &[&str]) -> String {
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
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    repo
}

/// AC-M3-11-4 (c): the label of a clean checkout is its short hash; after a change to a tracked
/// source file it carries `-dirty`, while an untracked file alone does not mark it.
#[test]
fn ac_m3_11_4_c_modified_checkout_is_dirty() {
    run_isolated_test(
        "commit::tests::ac_m3_11_4_c_modified_checkout_is_dirty",
        "KESTIC_AC_M3_11_4_C_INNER",
        &[
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ],
        |root| {
            let repo = checkout(root);
            let hash = git(&repo, &["rev-parse", "--short=7", "HEAD"]);
            assert_eq!(build_label(&repo), hash, "clean checkout: short hash");
            fs::write(repo.join("core/src/untracked.rs"), "// new\n").expect("write untracked");
            assert_eq!(build_label(&repo), hash, "untracked file does not count");
            fs::write(repo.join("core/src/lib.rs"), "// v2\n").expect("modify source");
            assert_eq!(
                build_label(&repo),
                format!("{hash}-dirty"),
                "(c) modified tracked source file"
            );
        },
    );
}

/// AC-M3-11-4 (d): `unknown` for a source tree that is no Git checkout, and for one unpacked
/// inside another repository (its commit would be wrong).
#[test]
fn ac_m3_11_4_d_no_checkout_is_unknown() {
    run_isolated_test(
        "commit::tests::ac_m3_11_4_d_no_checkout_is_unknown",
        "KESTIC_AC_M3_11_4_D_INNER",
        &[
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ],
        |root| {
            let plain = root.join("tarball");
            fs::create_dir_all(plain.join("core/src")).expect("mkdir");
            assert_eq!(build_label(&plain), "unknown", "(d) outside a checkout");

            let repo = checkout(root);
            let nested = repo.join("vendor/kestic");
            fs::create_dir_all(nested.join("core/src")).expect("mkdir nested");
            assert_eq!(
                build_label(&nested),
                "unknown",
                "(d) inside another repository"
            );
        },
    );
}

/// Production `commit::git` must not force `GIT_CONFIG_NOSYSTEM=1` or `GIT_CONFIG_GLOBAL=/dev/null`
/// so cross-UID builds keep honoring `safe.directory` from system/global config.
#[test]
fn production_git_preserves_system_and_global_config_for_safe_directory() {
    let cfg_dir = TempDir::new();
    let global_cfg = cfg_dir.path().join("global_gitconfig");
    let system_cfg = cfg_dir.path().join("system_gitconfig");
    fs::write(&global_cfg, "[safe]\n\tdirectory = /some/global/repo\n").expect("write global");
    fs::write(&system_cfg, "[safe]\n\tdirectory = /some/system/repo\n").expect("write system");

    run_isolated_test(
        "commit::tests::production_git_preserves_system_and_global_config_for_safe_directory",
        "KESTIC_COMMIT_GIT_SAFE_DIR_INNER",
        &[
            (
                "GIT_CONFIG_GLOBAL",
                global_cfg.to_str().expect("utf8 global"),
            ),
            (
                "GIT_CONFIG_SYSTEM",
                system_cfg.to_str().expect("utf8 system"),
            ),
        ],
        |root| {
            let out = super::git(root, &["config", "--get-all", "safe.directory"])
                .expect("commit::git reads safe.directory from global/system config");
            let lines: Vec<&str> = out.lines().collect();
            assert!(
                lines.contains(&"/some/system/repo"),
                "system safe.directory missing: {lines:?}"
            );
            assert!(
                lines.contains(&"/some/global/repo"),
                "global safe.directory missing: {lines:?}"
            );
        },
    );
}
