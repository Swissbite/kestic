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

/// The acceptance criteria of all behaviour spec files: lines that start with `- **AC-`.
fn acceptance_criteria() -> Vec<String> {
    let dir = workspace_root().join("docs/spec/verhalten");
    let mut lines = Vec::new();
    for entry in fs::read_dir(&dir).expect("verhalten dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_some_and(|ext| ext == "md") {
            let text = fs::read_to_string(&path).expect("verhalten file");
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

    let platform = read("docs/spec/verhalten/plattform-und-qualitaet.md");
    let after_ac = platform
        .split("- **AC-M4-00-1**")
        .nth(1)
        .expect("AC-M4-00-1 in plattform-und-qualitaet.md");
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

fn exists(rel: &str) -> bool {
    workspace_root().join(rel).exists()
}

/// AC-M6-68-2 (a) neither `core/src/` nor `daemon/src/service/` has a top-level module
/// `history`, `run_log`, `scheduler`, `schedule_form` or `backup_progress`, (b) their contents
/// lie in the areas `run`, `schedule` and `backup`, and (c) `state_cache` and `state_summary` of
/// the daemon lie in the area `state` next to its root `state.rs`.
#[test]
fn ac_m6_68_2_modules_grouped_by_glossary_areas() {
    for dir in ["core/src", "daemon/src/service"] {
        for old in [
            "history",
            "run_log",
            "scheduler",
            "schedule_form",
            "backup_progress",
        ] {
            assert!(
                !exists(&format!("{dir}/{old}.rs")) && !exists(&format!("{dir}/{old}")),
                "(a) {dir} still has the top-level module `{old}`"
            );
        }
    }

    let architecture = read("docs/spec/architecture.md");
    for (area, required_modules, files) in [
        (
            "run",
            ["`history`", "`log`"],
            ["core/src/run/history.rs", "core/src/run/log.rs"],
        ),
        (
            "schedule",
            ["`form`", "`scheduler`"],
            [
                "core/src/schedule/form.rs",
                "core/src/schedule/scheduler.rs",
            ],
        ),
    ] {
        let row = architecture
            .lines()
            .find(|line| line.starts_with(&format!("| `{area}` |")))
            .unwrap_or_else(|| panic!("(b) architecture.md has no core area row `{area}`"));
        for module in required_modules {
            assert!(
                row.contains(module),
                "(b) architecture.md core area row `{area}` does not list {module}: {row}"
            );
        }
        for file in files {
            assert!(exists(file), "(b) {file} is missing");
        }
    }
    let backup_row = architecture
        .lines()
        .find(|line| line.starts_with("| `backup` |"))
        .expect("(b) architecture.md has no core area row `backup`");
    assert!(
        backup_row.contains("`progress`"),
        "(b) architecture.md core area row `backup` does not list `progress`: {backup_row}"
    );
    assert!(
        exists("core/src/backup/progress.rs"),
        "(b) core/src/backup/progress.rs is missing"
    );
    assert!(
        exists("daemon/src/service/schedule.rs"),
        "(b) daemon/src/service/schedule.rs is missing"
    );

    let state_row = architecture
        .lines()
        .find(|line| line.starts_with("| `state` |"))
        .expect("(c) architecture.md has no daemon area row `state`");
    for module in ["`cache`", "`summary`"] {
        assert!(
            state_row.contains(module),
            "(c) architecture.md daemon area row `state` does not list {module}: {state_row}"
        );
    }
    for file in [
        "daemon/src/service/state.rs",
        "daemon/src/service/state/cache.rs",
        "daemon/src/service/state/summary.rs",
    ] {
        assert!(exists(file), "(c) {file} is missing");
    }
    for old in ["state_cache", "state_summary"] {
        assert!(
            !exists(&format!("daemon/src/service/{old}.rs")),
            "(c) daemon/src/service/{old}.rs is still at the top level"
        );
    }
}
