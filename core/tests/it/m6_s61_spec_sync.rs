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

/// AC-M9-216-5 (Spec): `AGENTS.md`, `docs/spec/requirements.md` (`NFR-06`),
/// `docs/spec/ui/index.md` (`U11`), `docs/spec/ui/stil-und-texte.md`, `docs/spec/decisions.md`,
/// and `docs/spec/verhalten/oberflaeche.md` document standard-German `po/de/kestic.po` (`ß`,
/// `„…“`) and build-generated `de_CH`/`de_LI` (`ss`, `«…»`, `%1%`) while keeping `docs/spec/`
/// itself in Swiss spelling without `ß`.
#[test]
fn ac_m9_216_5_spec_documents_catalog_spelling_and_stays_swiss_german() {
    let agents = read("AGENTS.md");
    assert!(
        agents.contains("po/de/kestic.po")
            && agents.contains("de_CH")
            && agents.contains("msgfilter"),
        "AGENTS.md must document standard-German po/de/kestic.po and build-generated de_CH"
    );

    let reqs = read("docs/spec/requirements.md");
    let nfr06 = reqs
        .lines()
        .find(|l| l.starts_with("| NFR-06 |"))
        .expect("NFR-06 row in docs/spec/requirements.md");
    assert!(
        nfr06.contains("de_CH") && nfr06.contains("po/kestic.pot"),
        "NFR-06 must document generated de_CH and po/kestic.pot"
    );

    let ui_index = read("docs/spec/ui/index.md");
    let u11 = ui_index
        .lines()
        .find(|l| l.starts_with("| U11 |"))
        .expect("U11 row in docs/spec/ui/index.md");
    assert!(
        u11.contains("Standarddeutsch") && u11.contains("de_CH") && u11.contains("de_LI"),
        "U11 must document Standarddeutsch in po/de and generated de_CH/de_LI"
    );

    let stil = read("docs/spec/ui/stil-und-texte.md");
    assert!(
        !stil.contains("folgt der KDE-Übersetzungspraxis (de_DE) **[angenommen]**"),
        "docs/spec/ui/stil-und-texte.md must remove tentative [angenommen] marker on catalog spelling"
    );
    assert!(
        stil.contains("de_CH") && stil.contains("de_LI"),
        "docs/spec/ui/stil-und-texte.md must document generated de_CH and de_LI"
    );

    let decisions = read("docs/spec/decisions.md");
    assert!(
        decisions.contains("Übersetzungskataloge (i18n)"),
        "docs/spec/decisions.md must have an Übersetzungskataloge (i18n) row"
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

    for spec_rel in [
        "docs/spec/requirements.md",
        "docs/spec/ui/index.md",
        "docs/spec/ui/stil-und-texte.md",
        "docs/spec/decisions.md",
        "docs/spec/verhalten/oberflaeche.md",
    ] {
        let content = read(spec_rel);
        assert!(
            !content.contains('ß'),
            "{spec_rel} must stay in Swiss German without `ß`"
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
        "## Showcase-Seite",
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
