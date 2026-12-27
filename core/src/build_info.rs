// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Version and build commit of a Kestic process, as shown in «About Kestic» and the tray.
//!
//! The commit is the label the build script records: a short hash, the hash with `-dirty`, or
//! `unknown`. GUI and background service can run different builds, e.g. after a package update
//! replaced the binary and only the background service restarted into it.

/// Public source repository; commit links point into it.
const REPOSITORY_URL: &str = "https://github.com/Swissbite/kestic";

/// Project homepage.
pub const HOMEPAGE_URL: &str = "https://swissbite.github.io/kestic/";

/// Where users report bugs.
pub const ISSUES_URL: &str = "https://github.com/Swissbite/kestic/issues";

/// Version and build commit of one running Kestic process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildId<'a> {
    pub version: &'a str,
    pub commit: &'a str,
}

impl BuildId<'_> {
    /// The commit as a plain Git hash, or `None` for `unknown`, `-dirty` or an empty label (an
    /// older background service that does not report one).
    fn clean_commit(&self) -> Option<&str> {
        let is_hash = (7..=40).contains(&self.commit.len())
            && self.commit.bytes().all(|b| b.is_ascii_hexdigit());
        is_hash.then_some(self.commit)
    }

    /// The commit as it is shown, clean or `-dirty`; `None` for `unknown` or an empty label.
    pub fn shown_commit(&self) -> Option<&str> {
        let known = !self.commit.is_empty() && self.commit != "unknown";
        known.then_some(self.commit)
    }

    /// Link to the commit in the public repository. Only a clean hash gets one: a `-dirty` build
    /// contains changes that are in no commit, and `unknown` names none.
    pub fn commit_url(&self) -> Option<String> {
        self.clean_commit()
            .map(|hash| format!("{REPOSITORY_URL}/commit/{hash}"))
    }

    /// `0.1.0 · a561018`; only the version when the commit is not known.
    fn line(&self) -> String {
        match self.shown_commit() {
            Some(commit) => format!("{} · {commit}", self.version),
            None => self.version.to_owned(),
        }
    }

    /// The product name in front of `Self::line`: `Kestic 0.1.0 · a561018`. A name and two
    /// identifiers, the same in every language.
    pub fn product_line(&self) -> String {
        format!("Kestic {}", self.line())
    }

    /// Whether `other` is a different build: another version, or another commit when both
    /// name one. An empty version (background service not reachable) never differs, and a
    /// build without a known commit is compared by version only.
    pub fn differs_from(&self, other: &BuildId<'_>) -> bool {
        if self.version.is_empty() || other.version.is_empty() {
            return false;
        }
        if self.version != other.version {
            return true;
        }
        match (self.shown_commit(), other.shown_commit()) {
            (Some(mine), Some(theirs)) => mine != theirs,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
