// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

//! Version of a build. It comes from Git tags, never from a file in a commit, and has the form of
//! a Debian version so that packages sort the way releases follow each other:
//!
//! 1. `KESTIC_VERSION`, when set (the release workflow sets it from the tag it releases);
//! 2. else `git describe` of the checkout (nearest tag `v<n>.<n>.<n>…`): `v0.4.0` → `0.4.0`,
//!    `v0.4.0-m4.3` → `0.4.0~m4.3` (`~` sorts a pre-release before its release), two commits
//!    after that tag → `0.4.0~m4.3+2.gabc1234`;
//! 3. else `0.0.0~dev+gabc1234` in a checkout without a version tag, `0.0.0~dev` outside one.

use crate::commit::{git, is_own_checkout};
use std::path::Path;

/// Environment variable that sets the version of a build directly.
pub const OVERRIDE_VAR: &str = "KESTIC_VERSION";

/// Version of a build without a version tag.
pub const DEV_VERSION: &str = "0.0.0~dev";

/// The version a build of `workspace_root` gets, `override_value` being the value of
/// [`OVERRIDE_VAR`]. Fails only for an override that is no valid Debian upstream version.
pub fn build_version(
    workspace_root: &Path,
    override_value: Option<&str>,
) -> Result<String, String> {
    match override_value {
        Some(value) if is_debian_version(value) => Ok(value.to_owned()),
        Some(value) => Err(format!(
            "{OVERRIDE_VAR}={value:?} is no Debian version: a digit first, then letters, digits, `.`, `+` or `~`"
        )),
        None => Ok(describe_version(workspace_root)),
    }
}

fn describe_version(workspace_root: &Path) -> String {
    if !is_own_checkout(workspace_root) {
        return DEV_VERSION.to_owned();
    }
    let describe = git(
        workspace_root,
        &[
            "describe",
            "--tags",
            "--long",
            "--abbrev=7",
            "--match",
            "v[0-9]*.[0-9]*.[0-9]*",
            "HEAD",
        ],
    );
    if let Some(version) = describe.as_deref().and_then(from_describe) {
        return version;
    }
    match git(workspace_root, &["rev-parse", "--short=7", "HEAD"]) {
        Some(hash) => format!("{DEV_VERSION}+g{hash}"),
        None => DEV_VERSION.to_owned(),
    }
}

/// Debian version for the output of `git describe --long`: `<tag>-<commits since>-g<hash>`.
/// `None` when the tag is no version tag.
pub fn from_describe(describe: &str) -> Option<String> {
    let mut parts = describe.rsplitn(3, '-');
    let hash = parts.next()?.strip_prefix('g')?;
    let distance: u32 = parts.next()?.parse().ok()?;
    let version = from_tag(parts.next()?)?;
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(if distance == 0 {
        version
    } else {
        format!("{version}+{distance}.g{hash}")
    })
}

/// Debian version for a tag `v<major>.<minor>.<patch>[-<pre-release>]`, the pre-release made of
/// dot-separated letters and digits. `None` for any other tag.
pub fn from_tag(tag: &str) -> Option<String> {
    let rest = tag.strip_prefix('v')?;
    let (release, pre_release) = match rest.split_once('-') {
        Some((release, pre_release)) => (release, Some(pre_release)),
        None => (rest, None),
    };
    let numbers: Vec<&str> = release.split('.').collect();
    if numbers.len() != 3 || !numbers.iter().all(|n| is_number(n)) {
        return None;
    }
    match pre_release {
        None => Some(release.to_owned()),
        Some(pre) if pre.split('.').all(is_identifier) => Some(format!("{release}~{pre}")),
        Some(_) => None,
    }
}

/// A number without leading zeros, as in semantic versions.
fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
}

fn is_identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A Debian upstream version without epoch and revision, as `cargo deb` gets it before `-1`.
fn is_debian_version(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'~'))
}

#[cfg(test)]
mod tests;
