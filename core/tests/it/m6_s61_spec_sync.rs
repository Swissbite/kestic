// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S61: Spec-sync tests for the guiding principle, sorted post-MVP list, expert-mode rule,
//! and manual-acceptance entries.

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

fn section_between<'a>(text: &'a str, heading: &str, next_heading: &str) -> &'a str {
    let start = text
        .find(heading)
        .unwrap_or_else(|| panic!("missing heading {heading}"));
    let rest = &text[start + heading.len()..];
    let end = rest
        .find(next_heading)
        .unwrap_or_else(|| panic!("missing heading {next_heading}"));
    &rest[..end]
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

/// M6-S61 (2): `docs/spec/milestones/nach-mvp.md` is sorted into «GUI», «Shell-Weg» and
/// «Gestrichen», replaces the old unsorted milestone headings, and keeps all deferred ACs.
#[test]
fn ac_m6_61_2_nach_mvp_sorted_into_three_sections() {
    let nach_mvp = read("docs/spec/milestones/nach-mvp.md");

    let gui_pos = nach_mvp
        .find("\n## GUI\n")
        .expect("(a) nach-mvp.md must have section `## GUI`");
    let shell_pos = nach_mvp
        .find("\n## Shell-Weg\n")
        .expect("(b) nach-mvp.md must have section `## Shell-Weg`");
    let dropped_pos = nach_mvp
        .find("\n## Gestrichen\n")
        .expect("(c) nach-mvp.md must have section `## Gestrichen`");

    assert!(gui_pos < shell_pos, "(d) GUI appears before Shell-Weg");
    assert!(
        shell_pos < dropped_pos,
        "(d) Shell-Weg appears before Gestrichen"
    );

    for old_heading in [
        "## Phase 2 (P2)",
        "## Luxus",
        "## Zuletzt (P3)",
        "## Zurückgestellt aus dem M6-Kickoff",
        "## Zurückgestellt aus dem UX-Review",
        "## Aus M6 verschoben",
    ] {
        assert!(
            !nach_mvp.contains(old_heading),
            "(d) old unsorted heading must be removed: {old_heading}"
        );
    }

    let gui_sec = section_between(&nach_mvp, "\n## GUI\n", "\n## Shell-Weg\n");
    let shell_sec = section_between(&nach_mvp, "\n## Shell-Weg\n", "\n## Gestrichen\n");
    let dropped_sec = section_between(&nach_mvp, "\n## Gestrichen\n", "\n## ");
    for (name, sec) in [
        ("GUI", gui_sec),
        ("Shell-Weg", shell_sec),
        ("Gestrichen", dropped_sec),
    ] {
        let rows = sec
            .lines()
            .filter(|l| l.starts_with("| ") && !l.starts_with("| ID") && !l.starts_with("| ---"))
            .count();
        assert!(rows > 0, "(d) section {name} must contain at least one row");
    }

    for ac in [
        "AC-M6-07-1",
        "AC-M6-07-6",
        "AC-M6-48-1",
        "AC-M6-48-4",
    ] {
        assert!(
            nach_mvp.contains(ac),
            "(e) deferred AC must remain intact: {ac}"
        );
    }

    let platform_spec = read("docs/spec/verhalten/plattform-und-qualitaet.md");
    for ac in [
        "AC-M6-13-1",
        "AC-M6-13-2",
        "AC-M6-13-3",
        "AC-M6-13-5",
        "AC-M6-13-6",
        "AC-M6-13-7",
    ] {
        assert!(
            platform_spec.contains(ac),
            "(e) graduated handbook AC must live in plattform-und-qualitaet.md: {ac}"
        );
    }

    assert!(
        dropped_sec.contains("| FR-46 |"),
        "(f) FR-46 must be in Gestrichen"
    );
    let reqs = read("docs/spec/requirements.md");
    let fr46_line = reqs
        .lines()
        .find(|l| l.starts_with("| FR-46 |"))
        .expect("(f) requirements.md must list FR-46");
    assert!(
        fr46_line.contains("| gestrichen |"),
        "(f) FR-46 must be marked gestrichen in requirements.md: {fr46_line}"
    );
    let nebenseiten = read("docs/spec/ui/nebenseiten.md");
    assert!(
        !nebenseiten.contains("FR-46") && !nebenseiten.contains("Dauerhaft behalten"),
        "(f) ui/nebenseiten.md must not mention FR-46 / Dauerhaft behalten"
    );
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

/// M6-S61 (4): `docs/spec/manual-acceptance.md` has accepted entries for
/// «neuer Rechner mit Wiederherstellungs-Kit, echtes Ziel», `AC-M6-36-13`, and `AC-M6-41-11`.
#[test]
fn ac_m6_61_4_manual_acceptance_entries_accepted() {
    let manual = read("docs/spec/manual-acceptance.md");

    for (label, needle) in [
        (
            "(a)",
            "neuer Rechner mit Wiederherstellungs-Kit, echtes Ziel",
        ),
        ("(b)", "**AC-M6-36-13**"),
        ("(c)", "**AC-M6-41-11**"),
    ] {
        let line = manual
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{label} manual-acceptance.md must contain {needle}"));
        assert!(
            line.starts_with("- [x] "),
            "{label} entry must be an accepted checklist item: {line}"
        );
    }
}
