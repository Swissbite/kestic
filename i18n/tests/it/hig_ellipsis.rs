// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! KDE HIG ellipsis hygiene (#781):
//! - Placeholder texts never carry a trailing ellipsis (`…` or `...`).
//! - Immediate inline actions (`Test Path`) and read-only previews (`Preview`) do not carry a
//!   trailing ellipsis in source or in `po/de/kestic.po`.

use kestic_test_support::source_texts::{literal_at, raw_literal_len};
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

/// Strips a trailing `//` comment outside single- or double-quoted string literals.
fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

/// Net `(` minus `)` delta outside string literals (caller must pass comment-stripped code).
fn paren_depth_delta(code: &str) -> i32 {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut delta = 0i32;
    for c in code.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '(' => delta += 1,
                ')' => delta -= 1,
                _ => {}
            }
        }
    }
    delta
}

fn starts_with_continuation_op(trimmed: &str) -> bool {
    trimmed.starts_with('?')
        || trimmed.starts_with(':')
        || trimmed.starts_with('+')
        || trimmed.starts_with("&&")
        || trimmed.starts_with("||")
}

fn ends_with_continuation_op(trimmed: &str) -> bool {
    trimmed.ends_with('?')
        || trimmed.ends_with(':')
        || trimmed.ends_with('+')
        || trimmed.ends_with(',')
        || trimmed.ends_with("&&")
        || trimmed.ends_with("||")
}

fn next_code_line<'a>(lines: &[&'a str], from: usize) -> Option<&'a str> {
    lines[from..]
        .iter()
        .map(|l| strip_line_comment(l).trim())
        .find(|s| !s.is_empty())
}

/// Extracts all single- and double-quoted string literals from a QML expression, returning
/// `(quote_start_byte, unescaped_value)` pairs.
fn string_literals_in_expr(expr: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            i += 1;
            continue;
        }
        let start = i + 1;
        if q == b'"' {
            let raw_len = raw_literal_len(&expr[start..]);
            if let Some(lit) = literal_at(expr, start) {
                out.push((i, lit));
                i = (start + raw_len + 1).min(bytes.len());
                continue;
            }
            break;
        }
        let mut lit = String::new();
        let mut chars = expr[start..].char_indices();
        let mut closed = None;
        while let Some((off, c)) = chars.next() {
            match c {
                '\'' => {
                    closed = Some(start + off + 1);
                    break;
                }
                '\\' => {
                    if let Some((_, esc)) = chars.next() {
                        lit.push(esc);
                    } else {
                        break;
                    }
                }
                other => lit.push(other),
            }
        }
        let Some(end) = closed else { break };
        out.push((i, lit));
        i = end;
    }
    out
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
        let code_line = strip_line_comment(lines[idx]).trim();
        let Some(first_expr) = code_line.strip_prefix("placeholderText:") else {
            idx += 1;
            continue;
        };
        let start_line = idx + 1;
        let mut expr = first_expr.trim().to_string();
        let mut paren_depth = paren_depth_delta(&expr);

        while idx + 1 < lines.len() {
            let need_more = expr.is_empty()
                || paren_depth > 0
                || ends_with_continuation_op(&expr)
                || next_code_line(&lines, idx + 1).is_some_and(starts_with_continuation_op);
            if !need_more {
                break;
            }
            idx += 1;
            let next = strip_line_comment(lines[idx]).trim();
            if next.is_empty() {
                continue;
            }
            if !expr.is_empty() {
                expr.push(' ');
            }
            expr.push_str(next);
            paren_depth += paren_depth_delta(next);
        }
        checked += 1;

        for (quote_pos, lit) in string_literals_in_expr(&expr) {
            if ends_with_ellipsis(&lit) {
                violations.push(format!(
                    "{rel}:{start_line}: placeholder literal ends with ellipsis: {lit:?}"
                ));
            }
            let prefix = expr[..quote_pos].trim_end();
            if prefix.ends_with("Texts.label(")
                && let Some(msgid) = gui_texts.get(&lit)
                && ends_with_ellipsis(msgid)
            {
                violations.push(format!(
                    "{rel}:{start_line}: placeholder Texts.label({lit:?}) resolves to ellipsis msgid {msgid:?}"
                ));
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
fn placeholder_scanner_handles_escaped_quotes_utf8_comments_and_multiline_bindings() {
    let gui_texts = BTreeMap::from([(String::from("bad_label"), String::from("Search…"))]);
    let sample = r#"
        TextField {
            placeholderText: i18n("foo \"bar\"") + "…"
        }
        TextField {
            placeholderText: i18n("a\"b\"é")
        }
        TextField {
            placeholderText: cond
                ? i18n("Search…")
                : i18n("Filter")
        }
        TextField {
            placeholderText: i18n("Search")
                + "…"
        }
        TextField {
            placeholderText: // note
                i18n("Search…")
        }
        TextField {
            placeholderText: foo("a)",
                i18n("Search…"))
        }
        TextField {
            placeholderText: i18n("Filter (e.g. *.log") // (note
            text: i18n("Browse…")
        }
        TextField {
            placeholderText:
                Texts.label(
                    "bad_label"
                )
        }
        TextField {
            placeholderText: '"' + "Search…"
        }
        TextField {
            placeholderText: 'Search…'
        }
    "#;
    let (checked, violations) = scan_qml_placeholders("sample.qml", sample, &gui_texts);
    assert_eq!(checked, 10, "expected 10 placeholderText bindings");
    assert_eq!(
        violations.len(),
        8,
        "expected 8 violations (and 0 false positives on Browse… or a\"b\"é), got: {violations:#?}"
    );
    assert!(
        violations.iter().all(|v| !v.contains("Browse…")),
        "must not leak into following text: binding: {violations:#?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("Texts.label(\"bad_label\")")),
        "must catch multiline Texts.label(...): {violations:#?}"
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
