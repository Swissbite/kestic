// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S11 (`AC-M6-11-1`, `AC-M6-11-3` (d), `AC-M6-11-4` (c)): completeness of the FR-37
//! error-mapping table in `docs/spec/restic-integration.md` and its DE/EN translations in
//! `kestic-i18n`.

use kestic_i18n::codes::{ConnectionTestCode, ErrorKind, RecoveryAction, ResticStatusCode};
use kestic_i18n::messages::{ResticStatusParams, UiText};
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::workspace::workspace_root;
use std::fs;

struct Fr37Row {
    case: String,
    status: String,
    text_de: String,
    text_en: String,
    action: String,
}

fn parse_fr37_rows(markdown: &str) -> Vec<Fr37Row> {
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
        assert_eq!(cols.len(), 5, "FR-37 row must have 5 columns: {trimmed}");
        rows.push(Fr37Row {
            case: cols[0].clone(),
            status: cols[1].clone(),
            text_de: cols[2].clone(),
            text_en: cols[3].clone(),
            action: cols[4].clone(),
        });
    }
    rows
}

/// AC-M6-11-1 (a), (b), AC-M6-11-3 (d), AC-M6-11-4 (c): the FR-37 table in
/// `restic-integration.md` covers all required failure cases, every row has status, DE text, EN
/// text and action column, and `ErrorKind`, `ResticStatusCode`, `ConnectionTestCode::NotResponding`
/// and `RecoveryAction` have matching DE and EN texts.
#[test]
fn ac_m6_11_1_error_table_is_complete_with_de_and_en_texts() {
    let root = workspace_root();
    let md = fs::read_to_string(root.join("docs/spec/restic-integration.md"))
        .expect("read restic-integration.md");
    let rows = parse_fr37_rows(&md);

    let required_cases = [
        ("Exit 0", "exit 0"),
        ("Exit 1 generic", "exit 1 (allgemein)"),
        ("Exit 1 DNS", "exit 1 (dns-fehler)"),
        ("Exit 1 backend auth", "exit 1 (auth-fehler am backend)"),
        ("Exit 1 unreachable", "exit 1 (ziel nicht erreichbar)"),
        ("Timeout", "timeout (`not_responding`)"),
        ("Exit 3", "exit 3"),
        ("Exit 10", "exit 10"),
        ("Exit 11", "exit 11"),
        ("Exit 12", "exit 12"),
        ("unknown exit code", "unbekannter code"),
        ("JSON exit_error", "json `exit_error`"),
        ("SFTP host key", "host key verification failed"),
        ("SFTP key rejected", "permission denied"),
        (
            "restic too old / not found",
            "restic zu alt / nicht gefunden",
        ),
        ("password store locked", "passwortspeicher gesperrt"),
        (
            "certificate untrusted",
            "zertifikat des servers nicht vertrauenswürdig",
        ),
        ("append-only", "append-only"),
    ];

    for (label, needle) in required_cases {
        assert!(
            rows.iter().any(|r| r.case.to_lowercase().contains(needle)),
            "(a) FR-37 table missing case row for {label} ({needle})"
        );
    }

    for row in &rows {
        assert!(!row.case.is_empty(), "(b) empty case cell");
        assert!(
            !row.status.is_empty(),
            "(b) empty status cell for {}",
            row.case
        );
        assert!(
            !row.text_de.is_empty(),
            "(b) empty DE text for {}",
            row.case
        );
        assert!(
            !row.text_en.is_empty(),
            "(b) empty EN text for {}",
            row.case
        );
        assert!(
            !row.action.is_empty(),
            "(b) empty action cell for {}",
            row.case
        );
    }

    // AC-M6-11-3 (d): exact DE/EN text and action «Entsperren…» in FR-37 table.
    let locked_row = rows
        .iter()
        .find(|r| r.case.to_lowercase().contains("passwortspeicher gesperrt"))
        .expect("AC-M6-11-3 (d) locked row");
    assert!(
        locked_row
            .text_de
            .contains("Der Passwortspeicher (KWallet) ist gesperrt. Kestic kann nicht auf die Ziele zugreifen."),
        "AC-M6-11-3 (d) DE text in table"
    );
    assert!(
        locked_row.text_en.contains(
            "The password store (KWallet) is locked. Kestic cannot access the destinations."
        ),
        "AC-M6-11-3 (d) EN text in table"
    );
    assert!(
        locked_row.action.contains("Entsperren…"),
        "AC-M6-11-3 (d) action in table"
    );

    // AC-M6-11-4 (c): exact DE/EN text in FR-37 table.
    let cert_row = rows
        .iter()
        .find(|r| {
            r.case
                .to_lowercase()
                .contains("zertifikat des servers nicht vertrauenswürdig")
        })
        .expect("AC-M6-11-4 (c) certificate row");
    assert!(
        cert_row
            .text_de
            .contains("Dem Zertifikat des Servers wird nicht vertraut. Installieren Sie die Zertifizierungsstelle des Servers im System."),
        "AC-M6-11-4 (c) DE text in table"
    );
    assert!(
        cert_row
            .text_en
            .contains("The server's certificate is not trusted. Install the server's certificate authority in the system."),
        "AC-M6-11-4 (c) EN text in table"
    );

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

    for status in [ResticStatusCode::NotFound, ResticStatusCode::TooOld] {
        let msg = status.message(&ResticStatusParams {
            binary_path: Some("/usr/bin/restic"),
            found_version: Some("0.16.4"),
            detail: Some(""),
            path_problem: None,
            min_version: "0.18.0",
        });
        assert!(!msg.english().trim().is_empty(), "(b) EN for {status:?}");
        assert!(
            de.get(msg.msgid).is_some_and(|t| !t.trim().is_empty()),
            "(b) DE for {status:?}"
        );
    }

    let UiText::Message(timeout_msg) = ConnectionTestCode::NotResponding.text("") else {
        panic!("(b) NotResponding must be a translated message");
    };
    assert!(
        !timeout_msg.english().trim().is_empty(),
        "(b) EN for NotResponding"
    );
    assert!(
        de.get(timeout_msg.msgid)
            .is_some_and(|t| !t.trim().is_empty()),
        "(b) DE for NotResponding"
    );

    for action in RecoveryAction::ALL {
        let msg = action.label_message();
        assert!(!msg.english().trim().is_empty(), "(b) EN for {action:?}");
        assert!(
            de.get(msg.msgid).is_some_and(|t| !t.trim().is_empty()),
            "(b) DE for {action:?}"
        );
    }
}
