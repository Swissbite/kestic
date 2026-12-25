// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! KDE HIG ellipsis hygiene (#781):
//! - Placeholder texts never carry a trailing ellipsis (`…` or `...`).
//! - Immediate inline actions (`Test Path`) and read-only previews (`Preview`) do not carry a
//!   trailing ellipsis in source or in `po/de/kestic.po`.

use kestic_test_support::source_texts::literal_at;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeMap;
use std::fs;

fn gui_text_msgids() -> BTreeMap<String, String> {
    let src = fs::read_to_string(workspace_root().join("gui/src/ui_texts.rs"))
        .expect("read gui/src/ui_texts.rs");
    src.lines()
        .filter_map(|line| {
            let (_, rest) = line.trim().split_once(" = \"")?;
            let (code, rhs) = rest.split_once("\" => i18n_noop(")?;
            let start = rhs.find('"')? + 1;
            let msgid = literal_at(rhs, start)?;
            Some((code.to_string(), msgid))
        })
        .collect()
}

fn ends_with_ellipsis(text: &str) -> bool {
    text.ends_with('…') || text.ends_with("...")
}

/// Byte length of the raw string literal content up to (not including) its closing `"`.
fn raw_literal_len(s: &str) -> usize {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return i,
            _ => {}
        }
    }
    s.len()
}

/// Scans `src` for QML `placeholderText:` bindings (single-line and multi-line) and returns
/// `(checked_count, violations)`.
fn scan_qml_placeholders(
    rel: &str,
    src: &str,
    gui_texts: &BTreeMap<String, String>,
) -> (usize, Vec<String>) {
    let lines: Vec<&str> = src.lines().collect();
    let mut checked = 0usize;
    let mut violations = Vec::new();
    let mut idx = 0usize;
    while idx < lines.len() {
        let Some(first_expr) = lines[idx].trim().strip_prefix("placeholderText:") else {
            idx += 1;
            continue;
        };
        let start_line = idx + 1;
        let mut expr = first_expr.trim().to_string();
        let mut paren_depth: i32 = expr
            .chars()
            .map(|c| match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            })
            .sum();

        // Collect continuation lines when the binding starts on the next line or spans
        // unclosed parentheses / trailing operators.
        while (expr.is_empty()
            || paren_depth > 0
            || expr.ends_with('?')
            || expr.ends_with(':')
            || expr.ends_with('+'))
            && idx + 1 < lines.len()
        {
            idx += 1;
            let next = lines[idx].trim();
            if next.is_empty() || next.starts_with("//") {
                continue;
            }
            if !expr.is_empty() {
                expr.push(' ');
            }
            expr.push_str(next);
            paren_depth += next
                .chars()
                .map(|c| match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                })
                .sum::<i32>();
        }
        checked += 1;

        // Check direct string literals (including inside i18n("…"))
        let mut from = 0;
        while let Some(pos) = expr[from..].find('"') {
            let start = from + pos + 1;
            let raw_len = raw_literal_len(&expr[start..]);
            if let Some(lit) = literal_at(&expr, start) {
                if ends_with_ellipsis(&lit) {
                    violations.push(format!(
                        "{rel}:{start_line}: placeholder literal ends with ellipsis: {lit:?}"
                    ));
                }
                from = (start + raw_len + 1).min(expr.len());
            } else {
                break;
            }
        }

        // Check Texts.label("code") bindings against ui_texts.rs msgids
        let mut pos = 0;
        while let Some(found) = expr[pos..].find("Texts.label(\"") {
            let start = pos + found + "Texts.label(\"".len();
            let raw_len = raw_literal_len(&expr[start..]);
            if let Some(code) = literal_at(&expr, start) {
                if let Some(msgid) = gui_texts.get(&code)
                    && ends_with_ellipsis(msgid)
                {
                    violations.push(format!(
                        "{rel}:{start_line}: placeholder Texts.label({code:?}) resolves to ellipsis msgid {msgid:?}"
                    ));
                }
                pos = (start + raw_len + 1).min(expr.len());
            } else {
                break;
            }
        }
        idx += 1;
    }
    (checked, violations)
}

/// Issue #781 (KDE HIG): no `placeholderText` in QML ends with `…` or `...`.
#[test]
fn qml_placeholders_have_no_trailing_ellipsis() {
    let root = workspace_root();
    let gui_texts = gui_text_msgids();
    assert!(!gui_texts.is_empty(), "expected GuiText entries");

    let mut checked = 0usize;
    let mut violations = Vec::new();
    for file in files_with_ext(&root.join("gui/src"), "qml") {
        let rel = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .display()
            .to_string();
        let src = fs::read_to_string(&file).expect("read qml file");
        let (file_checked, file_violations) = scan_qml_placeholders(&rel, &src, &gui_texts);
        checked += file_checked;
        violations.extend(file_violations);
    }

    assert!(
        checked >= 20,
        "expected at least 20 placeholderText bindings, got {checked}"
    );
    assert!(
        violations.is_empty(),
        "KDE HIG forbids trailing ellipsis on placeholders:\n{}",
        violations.join("\n")
    );
}

#[test]
fn placeholder_scanner_handles_escaped_quotes_utf8_and_multiline_bindings() {
    let gui_texts = BTreeMap::from([(String::from("bad_label"), String::from("Search…"))]);
    let sample = r#"
        TextField {
            placeholderText: i18n("foo \"bar\"") + "…"
        }
        TextField {
            placeholderText: i18n("a\"b\"é")
        }
        TextField {
            placeholderText:
                i18n("Search…")
        }
        TextField {
            placeholderText:
                Texts.label("bad_label")
        }
    "#;
    let (checked, violations) = scan_qml_placeholders("sample.qml", sample, &gui_texts);
    assert_eq!(checked, 4);
    assert_eq!(
        violations.len(),
        3,
        "expected 3 violations (escaped-quote trailing ellipsis, multiline i18n, multiline Texts.label), got: {violations:#?}"
    );
}

/// Issue #781 (KDE HIG): `Test Path` and `Preview` carry no trailing ellipsis in source or DE PO.
#[test]
fn preview_and_test_path_have_no_trailing_ellipsis() {
    let root = workspace_root();
    let gui_texts = gui_text_msgids();

    assert!(
        !gui_texts.contains_key("preview_ellipsis"),
        "ui_texts.rs must not define preview_ellipsis"
    );
    assert_eq!(
        gui_texts.get("preview").map(String::as_str),
        Some("Preview"),
        "ui_texts.rs must define preview => \"Preview\" without ellipsis"
    );

    let excludes_qml = fs::read_to_string(root.join("gui/src/backup/BackupExcludesEditPage.qml"))
        .expect("read BackupExcludesEditPage.qml");
    assert!(
        excludes_qml.contains("i18n(\"Test Path\")")
            && !excludes_qml.contains("i18n(\"Test Path…\")"),
        "BackupExcludesEditPage.qml must use i18n(\"Test Path\") without trailing ellipsis"
    );
    assert!(
        excludes_qml.contains("Texts.label(\"preview\")")
            && !excludes_qml.contains("preview_ellipsis"),
        "BackupExcludesEditPage.qml must use Texts.label(\"preview\")"
    );

    let retention_qml = fs::read_to_string(root.join("gui/src/backup/BackupRetentionPage.qml"))
        .expect("read BackupRetentionPage.qml");
    assert!(
        retention_qml.contains("Texts.label(\"preview\")")
            && !retention_qml.contains("preview_ellipsis"),
        "BackupRetentionPage.qml must use Texts.label(\"preview\")"
    );

    let foreign_qml = fs::read_to_string(root.join("gui/src/destination/ForeignCleanupDialog.qml"))
        .expect("read ForeignCleanupDialog.qml");
    assert!(
        foreign_qml.contains("Texts.label(\"preview\")")
            && !foreign_qml.contains("i18n(\"Preview\")"),
        "ForeignCleanupDialog.qml must reuse Texts.label(\"preview\")"
    );

    let po_de = fs::read_to_string(root.join("po/de/kestic.po")).expect("read po/de/kestic.po");
    for forbidden in [
        "msgid \"Preview…\"",
        "msgid \"Test Path…\"",
        "msgid \"Add Wi-Fi name (SSID)…\"",
        "msgid \"Enter relative or absolute path to test…\"",
        "msgid \"Search history…\"",
        "msgid \"Filter log lines…\"",
    ] {
        assert!(
            !po_de.contains(forbidden),
            "po/de/kestic.po still contains removed ellipsis entry: {forbidden}"
        );
    }
    for required in [
        "msgid \"Preview\"\nmsgstr \"Vorschau\"",
        "msgid \"Test Path\"\nmsgstr \"Pfad testen\"",
        "msgid \"Add Wi-Fi name (SSID)\"\nmsgstr \"WLAN-Name (SSID) hinzufügen\"",
        "msgid \"Enter relative or absolute path to test\"\nmsgstr \"Relativen oder absoluten Pfad zum Testen eingeben\"",
        "msgid \"Search history\"\nmsgstr \"Verlauf durchsuchen\"",
        "msgid \"Filter log lines\"\nmsgstr \"Protokollzeilen filtern\"",
    ] {
        assert!(
            po_de.contains(required),
            "po/de/kestic.po missing expected HIG translation:\n{required}"
        );
    }
}
