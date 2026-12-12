// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S61: Spec-sync tests for the guiding principle and expert-mode rule.

use kestic_test_support::workspace::workspace_root;
use std::fs;

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// Extracts a QML block starting at the line matching `marker` and balanced by `{` / `}`.
fn qml_block(text: &str, marker: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.contains(marker))
        .unwrap_or_else(|| panic!("QML marker not found: {marker}"));

    let mut open_idx = start;
    while open_idx > 0 && !lines[open_idx].contains('{') {
        open_idx -= 1;
    }

    let mut depth: i32 = 0;
    let mut block = Vec::new();
    for line in &lines[open_idx..] {
        block.push(*line);
        for ch in line.chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        if depth <= 0 && !block.is_empty() {
            break;
        }
    }
    block.join("\n")
}

/// M6-S61 (1): `docs/spec/decisions.md` and `AGENTS.md` both state the guiding principle:
/// (a) simple for everyday users, (b) hides nothing for troubleshooting or the shell path,
/// (c) documented shell path instead of exotic GUI options, and ways out of an error are in
/// Kestic, never «restic von Hand ausführen».
#[test]
fn ac_m6_61_1_guiding_principle_in_decisions_and_agents() {
    let decisions = read("docs/spec/decisions.md");
    let decisions_line = decisions
        .lines()
        .find(|l| l.starts_with("| Leitprinzip"))
        .expect("(a) docs/spec/decisions.md must have a `Leitprinzip` row");

    let agents = read("AGENTS.md");
    let agents_line = agents
        .lines()
        .find(|l| l.starts_with("**Leitprinzip:**"))
        .expect("(a) AGENTS.md must have a `**Leitprinzip:**` paragraph");

    for (name, line) in [
        ("docs/spec/decisions.md", decisions_line),
        ("AGENTS.md", agents_line),
    ] {
        assert!(
            line.contains("Alltags-Nutzer"),
            "(a) {name} must state simple for everyday users (Alltags-Nutzer)"
        );
        assert!(
            line.contains("versteckt nichts")
                && line.contains("erreichbar")
                && line.contains("Fehlerbehebung")
                && line.contains("Shell-Weg"),
            "(b) {name} must state nothing is hidden and values for troubleshooting/shell path are reachable"
        );
        assert!(
            line.contains("exotischer GUI-Optionen")
                && line.contains("nie «restic von Hand ausführen»"),
            "(c) {name} must state documented shell path instead of exotic GUI options and never «restic von Hand ausführen»"
        );
    }
}

/// M6-S61 (3): `docs/spec/ui/index.md` states the expert-mode rule (additional settings only;
/// snapshot ID, repository ID, the command and every way out are always reachable without expert
/// mode), and compliant QML blocks (`destRepositoryLabel` in `DestinationDetailPage.qml`,
/// `runDetailShowCommandAction` and `commandsTabButton` in `RunDetailPage.qml`) do not gate
/// them on `expert_mode`.
#[test]
fn ac_m6_61_3_expert_mode_rule_in_ui_index_and_non_hidden_checks() {
    let ui_index = read("docs/spec/ui/index.md");
    assert!(
        ui_index.contains("Snapshot-ID")
            && ui_index.contains("Repository-ID")
            && ui_index.contains("Befehl anzeigen"),
        "(a) ui/index.md must name Snapshot-ID, Repository-ID, and Befehl anzeigen in the expert-mode rule"
    );
    assert!(
        ui_index.contains("auch ohne Expertenmodus"),
        "(b) ui/index.md must state those values and ways out are reachable without expert mode"
    );

    let dest_detail = read("gui/src/destination/DestinationDetailPage.qml");
    let repo_block = qml_block(&dest_detail, "objectName: \"destRepositoryLabel\"");
    assert!(
        repo_block.contains("currentData.repositoryId") && !repo_block.contains("expert_mode"),
        "(c) destRepositoryLabel must show repositoryId without expert_mode:\n{repo_block}"
    );

    let run_detail = read("gui/src/run/RunDetailPage.qml");
    let action_block = qml_block(&run_detail, "id: runDetailShowCommandAction");
    assert!(
        action_block.contains("openShowCommandDialog") && !action_block.contains("expert_mode"),
        "(d) runDetailShowCommandAction must not gate Show Command on expert_mode:\n{action_block}"
    );
    let tab_block = qml_block(&run_detail, "id: commandsTabButton");
    assert!(
        tab_block.contains("i18n(\"Commands\")") && !tab_block.contains("expert_mode"),
        "(d) commandsTabButton must not gate Commands tab on expert_mode:\n{tab_block}"
    );
}
