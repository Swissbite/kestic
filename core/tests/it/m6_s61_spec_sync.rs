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
/// Kestic, never "run restic by hand".
#[test]
fn ac_m6_61_1_guiding_principle_in_decisions_and_agents() {
    let decisions = read("docs/spec/decisions.md");
    let decisions_line = decisions
        .lines()
        .find(|l| l.starts_with("| Guiding principle"))
        .expect("(a) docs/spec/decisions.md must have a `Guiding principle` row");

    let agents = read("AGENTS.md");
    let agents_line = agents
        .lines()
        .find(|l| l.starts_with("**Guiding principle:**"))
        .expect("(a) AGENTS.md must have a `**Guiding principle:**` paragraph");

    for (name, line) in [
        ("docs/spec/decisions.md", decisions_line),
        ("AGENTS.md", agents_line),
    ] {
        assert!(
            line.contains("everyday users"),
            "(a) {name} must state simple for everyday users"
        );
        assert!(
            line.contains("hides nothing")
                && line.contains("reachable")
                && line.contains("troubleshooting")
                && line.contains("shell path"),
            "(b) {name} must state nothing is hidden and values for troubleshooting/shell path are reachable"
        );
        assert!(
            line.contains("exotic GUI options") && line.contains("never \"run restic by hand\""),
            "(c) {name} must state documented shell path instead of exotic GUI options and never \"run restic by hand\""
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
    let k2 = ui_index
        .lines()
        .find(|l| l.starts_with("| **K2** |"))
        .expect("K2 row in docs/spec/ui/index.md");
    assert!(
        k2.contains("Snapshot ID") && k2.contains("Repository ID") && k2.contains("Show Command"),
        "(a) ui/index.md K2 row must name Snapshot ID, Repository ID, and Show Command in the expert-mode rule"
    );
    assert!(
        k2.contains("always reachable")
            && k2.contains("way out of an error")
            && k2.contains("without expert mode"),
        "(b) ui/index.md K2 row must state those values and ways out are always reachable without expert mode"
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

/// AC-M9-216-5 (Spec): `AGENTS.md`, `docs/spec/requirements.md` (`NFR-06`),
/// `docs/spec/ui/index.md` (`U11`), `docs/spec/ui/stil-und-texte.md`, `docs/spec/decisions.md`,
/// and `docs/spec/verhalten/oberflaeche.md` document English as the specification language,
/// Standard German `po/de/kestic.po` (`ß`, `„…“`), and build-generated `de_CH`/`de_LI` (`ss`,
/// `«…»`, `%1%`).
#[test]
fn ac_m9_216_5_spec_documents_catalog_spelling() {
    let agents = read("AGENTS.md");
    assert!(
        agents.contains("Specification language: English")
            && agents.contains("po/de/kestic.po")
            && agents.contains("Standard German")
            && agents.contains("de_CH")
            && agents.contains("de_LI")
            && agents.contains("msgfilter"),
        "AGENTS.md must document English spec language, Standard German po/de/kestic.po, and build-generated de_CH/de_LI via msgfilter"
    );

    let reqs = read("docs/spec/requirements.md");
    let nfr06 = reqs
        .lines()
        .find(|l| l.starts_with("| NFR-06 |"))
        .expect("NFR-06 row in docs/spec/requirements.md");
    assert!(
        nfr06.contains("Standard German")
            && nfr06.contains("msgfilter")
            && nfr06.contains("de_CH")
            && nfr06.contains("de_LI")
            && nfr06.contains("po/kestic.pot"),
        "NFR-06 must document Standard German, msgfilter, generated de_CH/de_LI, and po/kestic.pot"
    );

    let ui_index = read("docs/spec/ui/index.md");
    let u11 = ui_index
        .lines()
        .find(|l| l.starts_with("| U11 |"))
        .expect("U11 row in docs/spec/ui/index.md");
    assert!(
        u11.contains("Standard German") && u11.contains("de_CH") && u11.contains("de_LI"),
        "U11 must document Standard German in po/de and generated de_CH/de_LI"
    );

    let stil = read("docs/spec/ui/stil-und-texte.md");
    assert!(
        !stil.contains("[angenommen]") && !stil.contains("[assumed]"),
        "docs/spec/ui/stil-und-texte.md must not carry a tentative [assumed] marker on catalog spelling"
    );
    assert!(
        stil.contains("Standard German")
            && stil.contains("msgfilter")
            && stil.contains("de_CH")
            && stil.contains("de_LI"),
        "docs/spec/ui/stil-und-texte.md must document Standard German and generated de_CH and de_LI via msgfilter"
    );

    let decisions = read("docs/spec/decisions.md");
    let i18n_row = decisions
        .lines()
        .find(|l| l.starts_with("| Translation catalogs (i18n)"))
        .expect("docs/spec/decisions.md must have a Translation catalogs (i18n) row");
    assert!(
        i18n_row.contains("Standard German")
            && i18n_row.contains("msgfilter")
            && i18n_row.contains("de_CH")
            && i18n_row.contains("de_LI"),
        "docs/spec/decisions.md Translation catalogs row must document Standard German and msgfilter-generated de_CH/de_LI"
    );

    let oberflaeche = read("docs/spec/verhalten/oberflaeche.md");
    for id in [
        "AC-M9-216-1",
        "AC-M9-216-2",
        "AC-M9-216-3",
        "AC-M9-216-4",
        "AC-M9-216-5",
    ] {
        assert!(
            oberflaeche.contains(id),
            "docs/spec/verhalten/oberflaeche.md missing {id}"
        );
    }
}

/// AC-M9-217-5 (a): `decisions.md` and `architecture.md` document the multilingual showcase routes,
/// `hreflang`, language detection via `navigator.languages`, and `kestic-lang` persistence.
#[test]
fn ac_m9_217_5_a_spec_documents_multilingual_showcase() {
    let decisions = read("docs/spec/decisions.md");
    let architecture = read("docs/spec/architecture.md");

    for required in [
        "/kestic/",
        "/kestic/de/",
        "/kestic/de-ch/",
        "navigator.languages",
        "kestic-lang",
        "hreflang",
        "x-default",
    ] {
        assert!(
            decisions.contains(required),
            "docs/spec/decisions.md must document `{required}` for AC-M9-217-5 (a)"
        );
    }

    for required in [
        "## Showcase Site",
        "/de/",
        "/de-ch/",
        "hreflang",
        "kestic-lang",
        "navigator.languages",
        "site/src/integrations/site-i18n-verify.ts",
    ] {
        assert!(
            architecture.contains(required),
            "docs/spec/architecture.md must document `{required}` for AC-M9-217-5 (a)"
        );
    }
}
