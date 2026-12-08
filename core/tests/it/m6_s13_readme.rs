// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S13: README «Known limitations» (AC-M6-13-9).

use kestic_test_support::workspace::workspace_root;
use std::fs;

/// AC-M6-13-9 (a): `README.md` has a "Known limitations" section naming append-only/immutable
/// destinations (because retention and maintenance run `forget` and `prune`) and the service crash
/// behaviour (#140).
#[test]
fn ac_m6_13_9_readme_known_limitations() {
    let readme = fs::read_to_string(workspace_root().join("README.md")).expect("read README.md");
    let section = readme
        .split("## Known limitations")
        .nth(1)
        .expect("README.md must have a '## Known limitations' section");
    let section = section.split("\n## ").next().unwrap_or(section);
    let lower = section.to_lowercase();

    assert!(
        lower.contains("append-only")
            && lower.contains("immutable")
            && lower.contains("not supported"),
        "(a) must name append-only and immutable destinations as not supported:\n{section}"
    );
    assert!(
        lower.contains("forget") && lower.contains("prune"),
        "(a) must explain that retention and maintenance run forget and prune:\n{section}"
    );
    assert!(
        lower.contains("crash") && lower.contains("restic"),
        "maintainer note: must state that after a service crash a running restic finishes on its own:\n{section}"
    );
}
