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
        for (idx, raw) in src.lines().enumerate() {
            let line = raw.trim();
            let Some(expr) = line.strip_prefix("placeholderText:") else {
                continue;
            };
            let expr = expr.trim();
            checked += 1;

            // Check direct string literals (including inside i18n("…"))
            let mut from = 0;
            while let Some(pos) = expr[from..].find('"') {
                let start = from + pos + 1;
                if let Some(lit) = literal_at(expr, start) {
                    if ends_with_ellipsis(&lit) {
                        violations.push(format!(
                            "{rel}:{}: placeholder literal ends with ellipsis: {lit:?}",
                            idx + 1
                        ));
                    }
                    from = start + lit.len() + 1;
                } else {
                    break;
                }
            }

            // Check Texts.label("code") bindings against ui_texts.rs msgids
            let mut pos = 0;
            while let Some(found) = expr[pos..].find("Texts.label(\"") {
                let start = pos + found + "Texts.label(\"".len();
                if let Some(code) = literal_at(expr, start) {
                    if let Some(msgid) = gui_texts.get(&code)
                        && ends_with_ellipsis(msgid)
                    {
                        violations.push(format!(
                            "{rel}:{}: placeholder Texts.label({code:?}) resolves to ellipsis msgid {msgid:?}",
                            idx + 1
                        ));
                    }
                    pos = start + code.len() + 1;
                } else {
                    break;
                }
            }
        }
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
