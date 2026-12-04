// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S68: the code structure is an architecture decision, and the part of AC-M4-00-1 (c) that
//! froze the top-level modules of `core` is marked as superseded instead of being rewritten.

use kestic_test_support::workspace::workspace_root;
use std::fs;

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The acceptance criteria of all milestone files: lines that start with `- **AC-`.
fn acceptance_criteria() -> Vec<String> {
    let dir = workspace_root().join("docs/spec/milestones");
    let mut lines = Vec::new();
    for entry in fs::read_dir(&dir).expect("milestones dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_some_and(|ext| ext == "md") {
            let text = fs::read_to_string(&path).expect("milestone file");
            lines.extend(
                text.lines()
                    .filter(|line| line.starts_with("- **AC-"))
                    .map(str::to_owned),
            );
        }
    }
    lines
}

/// AC-M6-68-1 (a) ADR 0011 is accepted, (b) AC-M4-00-1 carries a status note that its part on
/// the `core` API is superseded by ADR 0011, and (c) neither an AC nor architecture.md asks
/// `core` to keep certain module names at the top level.
#[test]
fn ac_m6_68_1_code_structure_adr_supersedes_core_api_freeze() {
    let adr = read("docs/spec/adr/0011-code-nach-fachbereichen.md");
    assert!(
        adr.starts_with("# ADR 0011:") && adr.contains("\n- Status: angenommen\n"),
        "(a) ADR 0011 with status «angenommen»"
    );

    let m4 = read("docs/spec/milestones/m4-restore.md");
    let after_ac = m4
        .split("- **AC-M4-00-1**")
        .nth(1)
        .expect("AC-M4-00-1 in m4-restore.md");
    let status = after_ac.lines().nth(1).expect("line after AC-M4-00-1");
    assert!(
        status.trim_start().starts_with("- *Status:*")
            && status.contains("abgelöst")
            && status.contains("`core`")
            && status.contains("adr/0011-code-nach-fachbereichen.md"),
        "(b) status note under AC-M4-00-1: {status}"
    );

    let freezing: Vec<String> = acceptance_criteria()
        .into_iter()
        .filter(|line| line.contains("exportiert `core` weiter"))
        .collect();
    assert!(
        freezing.is_empty(),
        "(c) an AC still asks core to keep its top-level names: {freezing:?}"
    );
    let architecture = read("docs/spec/architecture.md");
    assert!(
        !architecture.contains("bleiben oberste Module"),
        "(c) architecture.md still keeps names at the top level"
    );
}
