// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S11 (`AC-M6-11-1`, `AC-M6-11-3` (d), `AC-M6-11-4` (c)): completeness of the FR-37
//! error-mapping table in `docs/spec/restic-integration.md` and its DE/EN translations in
//! `kestic-i18n`.

use kestic_i18n::codes::{ConnectionTestCode, ErrorKind, RecoveryAction, ResticStatusCode};
use kestic_i18n::messages::{Message, ResticStatusParams, UiText, dns_failed_message};
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::workspace::workspace_root;
use std::collections::HashMap;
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
        .split("## Error Mapping (FR-37)")
        .nth(1)
        .expect("FR-37 section in restic-integration.md");
    let mut rows = Vec::new();
    let mut in_table = false;
    for line in section.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("| Case |") {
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

/// Extracts all `«…»` quoted spans in order from a Markdown table cell.
fn quoted_spans(cell: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let mut rest = cell;
    while let Some((_, after_open)) = rest.split_once('«') {
        let (inside, after_close) = after_open
            .split_once('»')
            .unwrap_or_else(|| panic!("unclosed « in FR-37 cell: {cell}"));
        spans.push(inside);
        rest = after_close;
    }
    spans
}

fn restic_status_msg(code: ResticStatusCode) -> Message {
    code.message(&ResticStatusParams {
        binary_path: Some("/usr/bin/restic"),
        found_version: Some("0.16.4"),
        detail: Some(""),
        path_problem: None,
        min_version: "0.18.0",
    })
}

fn connection_msg(code: ConnectionTestCode) -> Message {
    let UiText::Message(msg) = code.text("") else {
        panic!("{code:?} must map to a translated message");
    };
    msg
}

enum ExpectedAction {
    None,
    Exact(&'static str),
    ContainsAll(&'static [&'static str]),
    RecoveryLabelAndCode(RecoveryAction, bool),
    RecoveryCodeOnly(RecoveryAction),
    TranslatedLabel(&'static str),
}

struct ExpectedRow {
    needle: &'static str,
    messages: Vec<Message>,
    raw_en: Option<&'static str>,
    raw_de: Option<&'static str>,
    action: ExpectedAction,
}

fn expected_fr37_rows() -> Vec<ExpectedRow> {
    vec![
        ExpectedRow {
            needle: "exit 0",
            messages: vec![],
            raw_en: Some("–"),
            raw_de: Some("–"),
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "exit 1 (generic)",
            messages: vec![ErrorKind::Unknown.message(Some(1), false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "exit 1 (dns error)",
            messages: vec![dns_failed_message()],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "exit 1 (backend auth error)",
            messages: vec![ErrorKind::AuthFailed.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "exit 1 (destination unreachable)",
            messages: vec![ErrorKind::DestinationUnreachable.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "timeout (`not_responding`)",
            messages: vec![connection_msg(ConnectionTestCode::NotResponding)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "exit 3",
            messages: vec![ErrorKind::IncompleteSnapshot.message(None, true)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::RecoveryLabelAndCode(RecoveryAction::AddToExcludes, false),
        },
        ExpectedRow {
            needle: "exit 10",
            messages: vec![ErrorKind::RepoMissing.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::ContainsAll(&["Edit connection"]),
        },
        ExpectedRow {
            needle: "exit 11",
            messages: vec![ErrorKind::Locked.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::RecoveryLabelAndCode(RecoveryAction::UnlockRepository, true),
        },
        ExpectedRow {
            needle: "exit 12",
            messages: vec![ErrorKind::WrongPassword.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::RecoveryLabelAndCode(
                RecoveryAction::UpdateStoredPassword,
                false,
            ),
        },
        ExpectedRow {
            needle: "unknown code",
            messages: vec![ErrorKind::Unknown.message(Some(42), false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "json `exit_error`",
            messages: vec![],
            raw_en: Some("exit_error"),
            raw_de: Some("exit_error"),
            action: ExpectedAction::Exact("per case"),
        },
        ExpectedRow {
            needle: "host key verification failed",
            messages: vec![
                ErrorKind::HostKeyUnknown.message(None, false),
                ErrorKind::HostKeyChanged.message(None, false),
            ],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::TranslatedLabel("Confirm Key Again…"),
        },
        ExpectedRow {
            needle: "permission denied",
            messages: vec![connection_msg(ConnectionTestCode::SshKeyRejected)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::ContainsAll(&["ssh-copy-id"]),
        },
        ExpectedRow {
            needle: "restic too old / not found",
            messages: vec![
                restic_status_msg(ResticStatusCode::TooOld),
                restic_status_msg(ResticStatusCode::NotFound),
            ],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::RecoveryCodeOnly(RecoveryAction::CheckResticSource),
        },
        ExpectedRow {
            needle: "password store locked",
            messages: vec![ErrorKind::SecretStoreLocked.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::TranslatedLabel("Unlock…"),
        },
        ExpectedRow {
            needle: "server certificate untrusted",
            messages: vec![ErrorKind::CertificateUntrusted.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::ContainsAll(&["Help"]),
        },
        ExpectedRow {
            needle: "append-only",
            messages: vec![ErrorKind::AppendOnly.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
        ExpectedRow {
            needle: "snapshot missing at destination",
            messages: vec![ErrorKind::SnapshotMissing.message(None, false)],
            raw_en: None,
            raw_de: None,
            action: ExpectedAction::None,
        },
    ]
}

fn verify_row(row: &Fr37Row, exp: &ExpectedRow, de: &HashMap<String, String>) {
    assert!(!row.status.is_empty(), "(b) empty status for {}", row.case);
    if !exp.messages.is_empty() {
        let expected_en: Vec<&str> = exp.messages.iter().map(|m| m.msgid).collect();
        let expected_de: Vec<&str> = exp
            .messages
            .iter()
            .map(|m| {
                de.get(m.msgid)
                    .map(String::as_str)
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| panic!("missing DE translation for {:?}", m.msgid))
            })
            .collect();
        assert_eq!(
            quoted_spans(&row.text_en),
            expected_en,
            "(b) EN «…» spans mismatch for {}",
            row.case
        );
        assert_eq!(
            quoted_spans(&row.text_de),
            expected_de,
            "(b) DE «…» spans mismatch for {}",
            row.case
        );
    }
    if let Some(raw_en) = exp.raw_en {
        assert!(
            row.text_en.contains(raw_en),
            "(b) EN cell for {} must contain {raw_en:?}, got {:?}",
            row.case,
            row.text_en
        );
    }
    if let Some(raw_de) = exp.raw_de {
        assert!(
            row.text_de.contains(raw_de),
            "(b) DE cell for {} must contain {raw_de:?}, got {:?}",
            row.case,
            row.text_de
        );
    }
    match exp.action {
        ExpectedAction::None => assert_eq!(row.action, "–", "(b) action for {}", row.case),
        ExpectedAction::Exact(val) => assert_eq!(row.action, val, "(b) action for {}", row.case),
        ExpectedAction::ContainsAll(needles) => {
            for needle in needles {
                assert!(
                    row.action.contains(needle),
                    "(b) action for {} must contain {needle:?}, got {:?}",
                    row.case,
                    row.action
                );
            }
        }
        ExpectedAction::RecoveryLabelAndCode(action, check_code) => {
            let label = action.label_message().english();
            assert!(
                row.action.to_lowercase().contains(&label.to_lowercase()),
                "(b) action for {} must match {label:?}, got {:?}",
                row.case,
                row.action
            );
            if check_code {
                assert!(
                    row.action.contains(action.as_str()),
                    "(b) action for {} must contain code {:?}, got {:?}",
                    row.case,
                    action.as_str(),
                    row.action
                );
            }
        }
        ExpectedAction::RecoveryCodeOnly(action) => {
            assert!(
                row.action.contains(action.as_str()),
                "(b) action for {} must contain code {:?}, got {:?}",
                row.case,
                action.as_str(),
                row.action
            );
        }
        ExpectedAction::TranslatedLabel(label) => {
            assert!(
                row.action.contains(label),
                "(b) action for {} must contain {label:?}, got {:?}",
                row.case,
                row.action
            );
            assert!(
                de.get(label).is_some_and(|t| !t.trim().is_empty()),
                "(b) missing DE translation for action {label:?}"
            );
        }
    }
}

/// AC-M6-11-1 (a), (b), AC-M6-11-3 (d), AC-M6-11-4 (c): every FR-37 row in
/// `restic-integration.md` matches `kestic_i18n::messages` EN `msgid`, `po/de/kestic.po` DE
/// translation (exact `«…»` span equality), and expected action label/code.
#[test]
fn ac_m6_11_1_error_table_is_complete_with_de_and_en_texts() {
    let root = workspace_root();
    let md = fs::read_to_string(root.join("docs/spec/restic-integration.md"))
        .expect("read restic-integration.md");
    let rows = parse_fr37_rows(&md);
    let expected = expected_fr37_rows();
    let de = translations(&catalog(&root));

    assert_eq!(
        rows.len(),
        expected.len(),
        "(a) FR-37 table row count changed; update expected_fr37_rows()"
    );
    for exp in &expected {
        let row = rows
            .iter()
            .find(|r| r.case.to_lowercase().contains(exp.needle))
            .unwrap_or_else(|| panic!("(a) FR-37 table missing row for {:?}", exp.needle));
        verify_row(row, exp, &de);
    }

    for kind in ErrorKind::ALL {
        let msg = kind.message(Some(42), false);
        assert!(!msg.english().trim().is_empty(), "(b) EN for {kind:?}");
        assert!(
            de.get(msg.msgid).is_some_and(|t| !t.trim().is_empty()),
            "(b) DE for {kind:?} ({:?})",
            msg.msgid
        );
    }
    for status in [ResticStatusCode::NotFound, ResticStatusCode::TooOld] {
        let msg = restic_status_msg(status);
        assert!(!msg.english().trim().is_empty(), "(b) EN for {status:?}");
        assert!(
            de.get(msg.msgid).is_some_and(|t| !t.trim().is_empty()),
            "(b) DE for {status:?}"
        );
    }
    let timeout_msg = connection_msg(ConnectionTestCode::NotResponding);
    assert!(!timeout_msg.english().trim().is_empty(), "(b) EN timeout");
    assert!(
        de.get(timeout_msg.msgid)
            .is_some_and(|t| !t.trim().is_empty()),
        "(b) DE timeout"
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
