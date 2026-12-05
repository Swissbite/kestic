// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S11 (`AC-M6-11-1`): completeness of the FR-37 error-mapping table in
//! `docs/spec/restic-integration.md` and its DE/EN translations in `kestic-i18n`.

use kestic_i18n::codes::ErrorKind;
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::workspace::workspace_root;
use std::fs;

fn parse_fr37_rows(markdown: &str) -> Vec<(String, String, String, String)> {
    let section = markdown
        .split("## Fehlerabbildung (FR-37)")
        .nth(1)
        .expect("FR-37 section in restic-integration.md");
    let mut rows = Vec::new();
    let mut in_table = false;
    for line in section.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("| Fall |") {
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        if trimmed.starts_with("| ---") {
            continue;
        }
        if !trimmed.starts_with('|') {
            if !rows.is_empty() {
                break;
            }
            continue;
        }
        let cols: Vec<String> = trimmed
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect();
        assert_eq!(cols.len(), 4, "FR-37 row must have 4 columns: {trimmed}");
        rows.push((
            cols[0].clone(),
            cols[1].clone(),
            cols[2].clone(),
            cols[3].clone(),
        ));
    }
    rows
}

/// AC-M6-11-1 (a), (b): the FR-37 table in `restic-integration.md` covers all required failure
/// cases, every row has status, text and action column, and every `ErrorKind` has DE and EN
/// texts.
#[test]
fn ac_m6_11_1_error_table_is_complete_with_de_and_en_texts() {
    let root = workspace_root();
    let md = fs::read_to_string(root.join("docs/spec/restic-integration.md"))
        .expect("read restic-integration.md");
    let rows = parse_fr37_rows(&md);
    let cases: Vec<String> = rows.iter().map(|r| r.0.to_lowercase()).collect();

    let required_cases = [
        ("Exit 0", "exit 0"),
        ("Exit 1", "exit 1"),
        ("Exit 3", "exit 3"),
        ("Exit 10", "exit 10"),
        ("Exit 11", "exit 11"),
        ("Exit 12", "exit 12"),
        ("unknown exit code", "unbekannter code"),
        ("JSON exit_error", "exit_error"),
        ("DNS", "dns"),
        ("backend auth", "auth"),
        ("timeout / unreachable", "nicht erreichbar"),
        ("SFTP host key", "host key verification failed"),
        ("SFTP key rejected", "permission denied"),
        ("restic too old / not found", "restic zu alt"),
        ("password store locked", "passwortspeicher gesperrt"),
        (
            "certificate untrusted",
            "zertifikat des servers nicht vertrauenswürdig",
        ),
        ("append-only", "append-only"),
    ];

    for (label, needle) in required_cases {
        assert!(
            rows.iter()
                .any(|(fall, _, text, _)| fall.to_lowercase().contains(needle)
                    || text.to_lowercase().contains(needle)),
            "(a) FR-37 table missing row for {label} ({needle}); found cases: {cases:?}"
        );
    }

    for (fall, status, text, action) in &rows {
        assert!(!fall.is_empty(), "(b) empty case cell");
        assert!(!status.is_empty(), "(b) empty status cell for {fall}");
        assert!(!text.is_empty(), "(b) empty text cell for {fall}");
        assert!(!action.is_empty(), "(b) empty action cell for {fall}");
    }

    let de = translations(&catalog(&root));
    for kind in ErrorKind::ALL {
        let msg = kind.message(Some(42), false);
        assert!(
            !msg.english().trim().is_empty(),
            "(b) empty EN text for {kind:?}"
        );
        assert!(
            de.get(msg.msgid).is_some_and(|t| !t.trim().is_empty()),
            "(b) missing or empty DE translation for {kind:?} ({:?})",
            msg.msgid
        );
    }
}
