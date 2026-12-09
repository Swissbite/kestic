// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The restic binaries an integration test runs against.
//!
//! A test runs against the current restic only ([`latest`]), unless Kestic sees behaviour that
//! differs between the minimum version 0.18.0 and the current one; then it runs against both
//! ([`all`]) and names the reason as a [`VersionDependent`]. A test that touches one of the
//! behaviours listed there belongs to [`all`]. With `KESTIC_TEST_ALL_RESTIC_VERSIONS=1`, every
//! test runs against both versions.

use std::env;
use std::path::PathBuf;

use crate::tools::{dev_tools_bin_dir, find_in_path};

/// Why a test runs against restic 0.18.0 and the current version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionDependent {
    /// `prune` writes text up to 0.19 and JSON with `--json` from 0.20.
    Prune,
    /// `forget` with a snapshot ID that no longer exists, or with filters next to IDs (0.18
    /// ignores them and ends with exit code 0, 0.20 aborts with exit code 1 and removes nothing),
    /// and the reasons of its JSON plan that Kestic reads.
    Forget,
    /// `tag` with a snapshot ID that no longer exists: 0.18 skips it, 0.20 aborts.
    Tag,
    /// Exit codes and the `exit_error` JSON of a failing restic call.
    ExitCodes,
    /// Error text of restic or its backend that Kestic classifies (wrong login, missing SFTP
    /// subsystem, no write permission).
    ErrorText,
    /// The progress lines of `backup --json` (0.18 sends many more with `seconds_remaining`).
    BackupProgress,
    /// `key list` and its marker of the key in use.
    KeyList,
    /// The version check (`version --json`) and what Kestic shows for each version.
    VersionDetection,
    /// The repository format each version creates (repository version, key files, templates).
    RepositoryFormat,
    /// The acceptance criterion names both versions in its test column; the string is its ID.
    AcceptanceCriterion(&'static str),
}

/// Overrides the selection: every test runs against both versions when set to `1`.
const ALL_VERSIONS_VAR: &str = "KESTIC_TEST_ALL_RESTIC_VERSIONS";

/// Label of the minimum version in test messages.
const LABEL_0_18: &str = "restic-0.18.0";

/// Label of the current version in test messages.
pub const LABEL_LATEST: &str = "restic-latest";

/// `(label, path)` of the current restic only, or of both versions when
/// `KESTIC_TEST_ALL_RESTIC_VERSIONS` is `1`.
pub fn latest() -> Vec<(&'static str, PathBuf)> {
    if all_versions_requested() {
        both()
    } else {
        vec![(LABEL_LATEST, resolve_latest())]
    }
}

/// `(label, path)` of restic 0.18.0 and of the current restic, in this order, for a test whose
/// behaviour differs between them. `reason` documents the call site; the selection does not
/// depend on it.
pub fn all(_reason: VersionDependent) -> Vec<(&'static str, PathBuf)> {
    both()
}

/// The variables that make a child test process resolve the same binaries as this one
/// (`KESTIC_RESTIC_0_18`, `KESTIC_RESTIC_LATEST`) with their values. Which of them a test runs
/// against is still decided by [`latest`] or [`all`] in the child.
pub fn child_process_env() -> [(&'static str, PathBuf); 2] {
    [
        ("KESTIC_RESTIC_0_18", resolve_0_18()),
        ("KESTIC_RESTIC_LATEST", resolve_latest()),
    ]
}

fn both() -> Vec<(&'static str, PathBuf)> {
    vec![
        (LABEL_0_18, resolve_0_18()),
        (LABEL_LATEST, resolve_latest()),
    ]
}

fn all_versions_requested() -> bool {
    env::var_os(ALL_VERSIONS_VAR).is_some_and(|v| v == "1")
}

/// restic 0.18.0: `KESTIC_RESTIC_0_18`, else `restic-0.18.0` in the dev-tools directory.
fn resolve_0_18() -> PathBuf {
    let path = env::var_os("KESTIC_RESTIC_0_18")
        .filter(|v| !v.is_empty())
        .map_or_else(|| dev_tools_bin_dir().join("restic-0.18.0"), PathBuf::from);
    assert!(
        path.is_file(),
        "restic-0.18.0 missing at {} (run scripts/bootstrap.sh)",
        path.display()
    );
    path
}

/// The current restic: `KESTIC_RESTIC_LATEST`, the dev-tools directory (`restic-latest`,
/// `restic-0.20.0`), `/usr/local/bin/restic`, then `$PATH`.
fn resolve_latest() -> PathBuf {
    let dir = dev_tools_bin_dir();
    env::var_os("KESTIC_RESTIC_LATEST")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| Some(dir.join("restic-latest")).filter(|p| p.is_file()))
        .or_else(|| Some(dir.join("restic-0.20.0")).filter(|p| p.is_file()))
        .or_else(|| Some(PathBuf::from("/usr/local/bin/restic")).filter(|p| p.is_file()))
        .or_else(|| find_in_path("restic"))
        .expect("latest restic binary (0.20.0 / restic-latest / PATH) must exist")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(binaries: &[(&'static str, PathBuf)]) -> Vec<&'static str> {
        binaries.iter().map(|(label, _)| *label).collect()
    }

    /// Runs `f` in a child process of this test with [`ALL_VERSIONS_VAR`] set to `value` (or
    /// unset), so the process environment of parallel tests stays untouched; returns whether the
    /// child test passed.
    fn in_child_with(test: &str, value: Option<&str>) -> bool {
        let mut cmd = std::process::Command::new(env::current_exe().expect("test binary"));
        cmd.args([test, "--exact", "--nocapture"]);
        cmd.env("KESTIC_RESTIC_VERSIONS_CHILD", "1");
        match value {
            Some(v) => cmd.env(ALL_VERSIONS_VAR, v),
            None => cmd.env_remove(ALL_VERSIONS_VAR),
        };
        cmd.status().expect("run child test").success()
    }

    fn is_child() -> bool {
        env::var_os("KESTIC_RESTIC_VERSIONS_CHILD").is_some()
    }

    #[test]
    fn latest_runs_only_the_current_version_unless_all_versions_are_requested() {
        if is_child() {
            let expected = if all_versions_requested() {
                vec![LABEL_0_18, LABEL_LATEST]
            } else {
                vec![LABEL_LATEST]
            };
            assert_eq!(labels(&latest()), expected);
            return;
        }
        let name = "restic_versions::tests::latest_runs_only_the_current_version_unless_all_versions_are_requested";
        assert!(
            in_child_with(name, None),
            "(a) without the variable: latest only"
        );
        assert!(
            in_child_with(name, Some("0")),
            "(b) variable 0: latest only"
        );
        assert!(
            in_child_with(name, Some("1")),
            "(c) variable 1: both versions"
        );
    }

    #[test]
    fn all_runs_both_versions_minimum_first() {
        let binaries = all(VersionDependent::Forget);
        assert_eq!(labels(&binaries), vec![LABEL_0_18, LABEL_LATEST]);
        assert_ne!(binaries[0].1, binaries[1].1, "two different binaries");
    }
}
