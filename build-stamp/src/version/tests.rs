// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for `build-stamp::version`: tag parsing, `dpkg` ordering, and Git tag lookup.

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
                "kestic-build-stamp-version-{}-{id}",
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

fn run_isolated_test(test_name: &str, inner_var: &str, body: impl FnOnce(&Path)) {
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
    let out = Command::new(exe)
        .args(["--exact", test_name, "--nocapture"])
        .env(inner_var, "1")
        .env("HOME", root.path())
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_RUNTIME_DIR", &xdg_runtime)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .expect("spawn isolated test");
    assert!(
        out.status.success(),
        "isolated test {test_name} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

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

fn checkout(root: &Path) -> PathBuf {
    let repo = root.join("checkout");
    fs::create_dir_all(repo.join("core/src")).expect("mkdir");
    fs::write(repo.join("core/src/lib.rs"), "// v1\n").expect("write source");
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    repo
}

/// architecture.md §Release: (a) a release tag, (b) a pre-release tag of an integration
/// branch and (c) a release candidate map to Debian versions.
#[test]
fn release_tags_map_to_debian_versions() {
    assert_eq!(from_tag("v0.4.0").as_deref(), Some("0.4.0"), "(a)");
    assert_eq!(
        from_tag("v0.4.0-m4.3").as_deref(),
        Some("0.4.0~m4.3"),
        "(b)"
    );
    assert_eq!(
        from_tag("v1.0.0-rc.1").as_deref(),
        Some("1.0.0~rc.1"),
        "(c)"
    );
}

/// (a) A tagged commit gets the tag's version; commits after (b) a pre-release tag and (c) a
/// release tag add their number and the commit.
#[test]
fn describe_output_maps_to_debian_versions() {
    assert_eq!(
        from_describe("v0.4.0-m4.3-0-gabc1234").as_deref(),
        Some("0.4.0~m4.3"),
        "(a)"
    );
    assert_eq!(
        from_describe("v0.4.0-m4.3-2-gabc1234").as_deref(),
        Some("0.4.0~m4.3+2.gabc1234"),
        "(b)"
    );
    assert_eq!(
        from_describe("v0.4.0-5-gabc1234").as_deref(),
        Some("0.4.0+5.gabc1234"),
        "(c)"
    );
}

/// Tags that are no version tags give no version, so the build falls back to `0.0.0~dev`.
#[test]
fn other_tags_give_no_version() {
    for tag in [
        "0.4.0",
        "v0.4",
        "v0.4.0.1",
        "v01.4.0",
        "v0.4.x",
        "v0.4.0-",
        "v0.4.0-m4..3",
        "v0.4.0-m4_3",
    ] {
        assert_eq!(from_tag(tag), None, "{tag}");
    }
    assert_eq!(
        from_describe("v0.4.0-m4.3-2-xabc1234"),
        None,
        "hash without g"
    );
    assert_eq!(
        from_describe("v0.4.0-m4.3-two-gabc1234"),
        None,
        "distance not a number"
    );
    assert_eq!(
        from_describe("v0.4.0-m4.3-2-gxyz"),
        None,
        "hash not hexadecimal"
    );
}

/// `KESTIC_VERSION` is taken as it is when it is (a) a release or (b) a pre-release version,
/// and refused (c) with a revision, (d) with the tag's `v` and (e) empty.
#[test]
fn override_must_be_a_debian_version() {
    let root = Path::new("/nonexistent");
    assert_eq!(
        build_version(root, Some("0.4.0")),
        Ok("0.4.0".to_owned()),
        "(a)"
    );
    assert_eq!(
        build_version(root, Some("0.4.0~m4.3")),
        Ok("0.4.0~m4.3".to_owned()),
        "(b)"
    );
    assert!(build_version(root, Some("0.4.0-1")).is_err(), "(c)");
    assert!(build_version(root, Some("v0.4.0")).is_err(), "(d)");
    assert!(build_version(root, Some("")).is_err(), "(e)");
}

/// Without override and outside a Git checkout the version is `0.0.0~dev`.
#[test]
fn no_checkout_is_dev_version() {
    assert_eq!(
        build_version(Path::new("/nonexistent"), None),
        Ok(DEV_VERSION.to_owned())
    );
}

fn dpkg_less_than(a: &str, b: &str) -> bool {
    Command::new("dpkg")
        .args([
            "--compare-versions",
            &format!("{a}-1"),
            "lt",
            &format!("{b}-1"),
        ])
        .status()
        .expect("run dpkg --compare-versions (Debian/Ubuntu tool)")
        .success()
}

/// Packages (with revision `-1`) sort in the order of the builds: a development build before
/// everything, pre-releases of an integration branch by number and with their follow-up
/// commits, a release candidate after them, the release after its pre-releases, and commits
/// after a release before the next pre-release.
#[test]
fn debian_versions_sort_like_releases() {
    let ordered = [
        "0.0.0~dev+gabc1234".to_owned(),
        from_tag("v0.4.0-m4.3").expect("tag"),
        from_describe("v0.4.0-m4.3-2-gabc1234").expect("describe"),
        from_tag("v0.4.0-m4.9").expect("tag"),
        from_tag("v0.4.0-m4.10").expect("tag"),
        from_tag("v0.4.0-rc.1").expect("tag"),
        from_tag("v0.4.0").expect("tag"),
        from_describe("v0.4.0-3-gabc1234").expect("describe"),
        from_tag("v0.5.0-m5.1").expect("tag"),
    ];
    for pair in ordered.windows(2) {
        assert!(
            dpkg_less_than(&pair[0], &pair[1]),
            "{} < {}",
            pair[0],
            pair[1]
        );
    }
}

/// architecture.md §Release: the version of a build comes from the nearest version tag: (a)
/// `0.0.0~dev+g<hash>` without one (another tag such as `m4-start` does not count), (b) the tag's
/// version on the tagged commit, (c) commits after it add their number and the commit, and (d) a
/// source tree outside a checkout is `0.0.0~dev`.
#[test]
fn build_version_follows_version_tags() {
    run_isolated_test(
        "version::tests::build_version_follows_version_tags",
        "KESTIC_BUILD_VERSION_TAGS_INNER",
        |root| {
            let repo = checkout(root);
            git(&repo, &["tag", "m4-start"]);
            let first = git(&repo, &["rev-parse", "--short=7", "HEAD"]);
            assert_eq!(
                build_version(&repo, None),
                Ok(format!("0.0.0~dev+g{first}")),
                "(a) no version tag"
            );

            git(&repo, &["tag", "v0.4.0-m4.3"]);
            assert_eq!(
                build_version(&repo, None),
                Ok("0.4.0~m4.3".to_owned()),
                "(b) tagged commit"
            );

            for n in 1..=2 {
                fs::write(repo.join("core/src/lib.rs"), format!("// after {n}\n")).expect("write");
                git(&repo, &["commit", "-q", "-am", "next"]);
            }
            let head = git(&repo, &["rev-parse", "--short=7", "HEAD"]);
            assert_eq!(
                build_version(&repo, None),
                Ok(format!("0.4.0~m4.3+2.g{head}")),
                "(c) two commits after the tag"
            );

            let plain = root.join("tarball");
            fs::create_dir_all(&plain).expect("mkdir");
            assert_eq!(
                build_version(&plain, None),
                Ok("0.0.0~dev".to_owned()),
                "(d) outside a checkout"
            );
        },
    );
}
