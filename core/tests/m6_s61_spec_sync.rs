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

/// M6-S61 (1): `docs/spec/decisions.md` and `AGENTS.md` both state the guiding principle:
/// (a) simple for everyday users, (b) nothing hidden for troubleshooting or the shell path,
/// (c) documented shell path instead of exotic GUI options, and ways out of an error are in
/// Kestic, never «restic von Hand ausführen».
#[test]
fn ac_m6_61_1_guiding_principle_in_decisions_and_agents() {
    let decisions = read("docs/spec/decisions.md");
    let agents = read("AGENTS.md");

    for (name, text) in [("docs/spec/decisions.md", decisions), ("AGENTS.md", agents)] {
        assert!(
            text.contains("Alltags-Nutzer"),
            "(a) {name} must state simple for everyday users (Alltags-Nutzer)"
        );
        assert!(
            text.contains("Fehlerbehebung") && text.contains("Shell-Weg"),
            "(b) {name} must mention troubleshooting (Fehlerbehebung) and shell path (Shell-Weg)"
        );
        assert!(
            text.contains("exotischer GUI-Optionen"),
            "(c) {name} must mention documented shell path instead of exotic GUI options"
        );
        assert!(
            text.contains("«restic von Hand ausführen»"),
            "(c) {name} must state ways out are in Kestic, never «restic von Hand ausführen»"
        );
    }
}

/// M6-S61 (2): `docs/spec/milestones/nach-mvp.md` is sorted into «GUI», «Shell-Weg» and
/// «Gestrichen», keeping the deferred AC blocks.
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
    assert!(
        nach_mvp.contains("### M6-S07")
            && nach_mvp.contains("### M6-S13")
            && nach_mvp.contains("### M6-S48"),
        "(e) deferred AC blocks M6-S07, M6-S13, M6-S48 must remain intact"
    );
}

/// M6-S61 (3): `docs/spec/ui/index.md` states the expert-mode rule (additional settings only;
/// snapshot ID, repository ID, the command and every way out are always reachable without expert
/// mode), and screens already compliant (`DestinationDetailPage.qml` for repository ID,
/// `RunDetailPage.qml` for Show Command) do not gate them on `expert_mode`.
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
    let repo_line = dest_detail
        .lines()
        .find(|l| l.contains("currentData.repositoryId"))
        .expect("(c) DestinationDetailPage.qml must display repositoryId");
    assert!(
        !repo_line.contains("expert_mode"),
        "(c) repositoryId visibility must not depend on expert_mode: {repo_line}"
    );

    let run_detail = read("gui/src/run/RunDetailPage.qml");
    assert!(
        run_detail.contains("Show Command is ALWAYS present"),
        "(d) RunDetailPage.qml must keep Show Command reachable regardless of expert_mode"
    );
}

/// M6-S61 (4): `docs/spec/manual-acceptance.md` has unticked entries for
/// «neuer Rechner mit Wiederherstellungs-Kit, echtes Ziel», `AC-M6-36-13`, and `AC-M6-41-11`.
#[test]
fn ac_m6_61_4_manual_acceptance_entries_unticked() {
    let manual = read("docs/spec/manual-acceptance.md");

    let new_pc_line = manual
        .lines()
        .find(|l| l.contains("neuer Rechner mit Wiederherstellungs-Kit, echtes Ziel"))
        .expect("(a) manual-acceptance.md must contain «neuer Rechner mit Wiederherstellungs-Kit, echtes Ziel»");
    assert!(
        new_pc_line.starts_with("- [ ] "),
        "(a) new-computer entry must be unticked: {new_pc_line}"
    );

    let ac_36_13 = manual
        .lines()
        .find(|l| l.contains("**AC-M6-36-13**"))
        .expect("(b) manual-acceptance.md must contain AC-M6-36-13");
    assert!(
        ac_36_13.starts_with("- [ ] "),
        "(b) AC-M6-36-13 must be unticked: {ac_36_13}"
    );

    let ac_41_11 = manual
        .lines()
        .find(|l| l.contains("**AC-M6-41-11**"))
        .expect("(c) manual-acceptance.md must contain AC-M6-41-11");
    assert!(
        ac_41_11.starts_with("- [ ] "),
        "(c) AC-M6-41-11 must be unticked: {ac_41_11}"
    );
}
