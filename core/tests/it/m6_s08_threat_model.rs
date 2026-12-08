// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Unit tests for M6-S08: text checks of the section «Bedrohungsmodell» in architecture.md. The
//! content itself is reviewed by a human; these tests guard what a later edit could drop.

use kestic_test_support::workspace::workspace_root;
use std::fs;

/// The section «## Bedrohungsmodell» of architecture.md, up to the next `## ` heading.
fn threat_model_section() -> String {
    let path = workspace_root().join("docs/spec/architecture.md");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let start = text
        .find("\n## Bedrohungsmodell")
        .expect("architecture.md has a section «## Bedrohungsmodell»")
        + 1;
    let rest = &text[start..];
    let end = rest[3..].find("\n## ").map_or(rest.len(), |i| i + 3);
    rest[..end].to_string()
}

/// The body of the subsection `heading` in `section`, up to the next `### ` heading.
fn subsection<'a>(section: &'a str, heading: &str) -> &'a str {
    let start = section
        .find(heading)
        .unwrap_or_else(|| panic!("subsection {heading:?}"));
    let rest = &section[start..];
    let end = rest[4..].find("\n### ").map_or(rest.len(), |i| i + 4);
    &rest[..end]
}

/// The table rows (`| … |`) of the risk table: every row after the header and separator lines
/// that follow the subheading «### Risiken».
fn risk_rows(section: &str) -> Vec<Vec<String>> {
    let start = section
        .find("### Risiken")
        .expect("subsection «### Risiken»");
    let rows: Vec<&str> = section[start..]
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .collect();
    assert!(
        rows.len() > 2,
        "risk table has a header, a separator and rows"
    );
    rows[2..]
        .iter()
        .map(|row| {
            row.trim_matches('|')
                .split(" | ")
                .map(|c| c.trim().to_string())
                .collect()
        })
        .collect()
}

/// AC-M6-08-1 (a) the section accepts that processes of the same user read secrets (Secret
/// Service, `kestic secret get`, `/proc/<pid>/environ`); (b) it lists the kit file (F8) and the
/// export script without secrets (F16) as risks with a countermeasure. Content review: manual.
#[test]
fn ac_m6_08_1_accepted_and_risks() {
    let section = threat_model_section();

    let accepted = section
        .lines()
        .find(|l| l.contains("**Explizit akzeptiert:**"))
        .expect("(a) a line «Explizit akzeptiert»");
    for needle in [
        "Prozesse desselben Benutzers",
        "Secret Service",
        "`kestic secret get`",
        "`/proc/<pid>/environ`",
    ] {
        assert!(accepted.contains(needle), "(a) {needle:?} in: {accepted}");
    }

    let rows = risk_rows(&section);
    let kit = rows
        .iter()
        .find(|r| r[0].contains("Kit-Datei") && r[0].contains("F8"))
        .expect("(b) risk row for the kit file (F8)");
    assert!(
        kit[4].contains("Hinweistext")
            && kit[4].contains("Warnung beim Speichern in eine Quelle eines Backups")
            && kit[4].contains("Kopie danach löschen"),
        "(b) kit file countermeasure: {}",
        kit[4]
    );
    let drive = rows
        .iter()
        .find(|r| r[0].contains("Backup-Datenträger") && r[4].contains("F8"))
        .expect("(b) risk row for a lost or stolen backup drive (F8)");
    assert!(
        drive[4].contains("Warnung beim Speichern")
            && drive[4].contains("Quelle eines Backups")
            && drive[4].contains("Kopie danach löschen"),
        "(b) backup drive countermeasure: {}",
        drive[4]
    );
    assert!(
        !section.contains("nicht erlaubt") && !section.contains("darf nicht in eine Quelle"),
        "(b) outdated F8 prohibition wording still present"
    );
    let export = rows
        .iter()
        .find(|r| r[0].contains("Export-Script") && r[0].contains("F16"))
        .expect("(b) risk row for the export script (F16)");
    assert!(
        export[4].contains("keine Secrets"),
        "(b) export script countermeasure: {}",
        export[4]
    );
}

/// AC-M6-08-2 (a) attacker model with the four groups; (b) limits root and physical access to an
/// unlocked computer; (c) every risk rated with likelihood, damage, countermeasure and residual
/// risk; (d) the five rules of the key write path (AC-M6-02-10 to -14) as countermeasure against
/// loss of access; (e) no sentence «Offen (M6-S08)» left. (d) and (e) are the automated parts;
/// (a) to (c) are reviewed by a human, the checks here only guard their structure.
#[test]
fn ac_m6_08_2_threat_model_section() {
    let section = threat_model_section();

    let attackers = subsection(&section, "### Angreifermodell");
    for group in [
        "Andere Benutzer des Rechners",
        "Prozesse desselben Benutzers",
        "Betreiber oder Mitleser des Ziels",
        "Finder oder Besitzer eines Backup-Datenträgers",
    ] {
        assert!(attackers.contains(group), "(a) attacker group {group:?}");
    }

    let limits = subsection(&section, "### Grenzen").to_lowercase();
    assert!(
        limits.contains("root auf dem rechner"),
        "(b) limit: root on the computer"
    );
    assert!(
        limits.contains("physischer zugriff auf einen entsperrten rechner"),
        "(b) limit: physical access to an unlocked computer"
    );

    let header_start = section.find("### Risiken").expect("(c) risk subsection");
    let header = section[header_start..]
        .lines()
        .find(|l| l.starts_with('|'))
        .expect("(c) risk table header");
    for column in [
        "Eintrittswahrscheinlichkeit",
        "Schaden",
        "Gegenmassnahme",
        "Restrisiko",
    ] {
        assert!(header.contains(column), "(c) column {column:?} in {header}");
    }
    let rows = risk_rows(&section);
    for row in &rows {
        assert_eq!(row.len(), 6, "(c) six cells in risk row {row:?}");
        assert!(
            row[2..].iter().all(|c| !c.is_empty() && c != "–"),
            "(c) every rating cell filled in risk row {row:?}"
        );
    }

    let access = rows
        .iter()
        .find(|r| r[0].contains("Zugangsverlust"))
        .expect("(d) risk row for loss of access");
    for rule in [
        "Erst hinzufügen, dann entfernen",
        "Neuen Key prüfen",
        "Neues Passwort gesichert",
        "Key-ID vor `key remove` prüfen",
        "Letzter funktionierender Key",
        "AC-M6-02-10 bis -14",
    ] {
        assert!(access[4].contains(rule), "(d) {rule:?} in: {}", access[4]);
    }

    assert!(
        !section.contains("Offen (M6-S08)"),
        "(e) the section still contains «Offen (M6-S08)»"
    );
}
