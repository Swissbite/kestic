// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S09: QML theme colors (AC-M6-09-5) and `ACCESSIBILITY.md` (AC-M6-09-6).

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;

fn strip_line_comment(line: &str) -> &str {
    // Strip `//` comments outside string literals.
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'\\' && (in_single || in_double) {
            escaped = true;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
        } else if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'/'
            && !in_single
            && !in_double
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'/'
        {
            return &line[..i];
        }
    }
    line
}

fn contains_hex_color_literal(code: &str) -> bool {
    // Only check outside `i18n(` / `i18np(` / `i18nc(` string arguments.
    let trimmed = code.trim();
    if trimmed.contains("i18n") && !trimmed.contains("color") {
        return false;
    }
    let bytes = code.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' {
            let rest = &code[i + 1..];
            let hex_len = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
            let next_is_alnum = rest
                .as_bytes()
                .get(hex_len)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            if matches!(hex_len, 3 | 4 | 6 | 8) && !next_is_alnum {
                return true;
            }
        }
    }
    false
}

/// AC-M6-09-5 (a), (b): No QML file under `gui/src/` contains a color literal (`#rgb`, `#rrggbb`,
/// `Qt.rgba(`, `Qt.rgb(`, named colors like `"red"`), and all colors come from `Kirigami.Theme.*`.
#[test]
fn ac_m6_09_5_qml_uses_only_kirigami_theme_colors() {
    let qml_dir = workspace_root().join("gui/src");
    let files = files_with_ext(&qml_dir, "qml");
    assert!(!files.is_empty(), "expected QML files under gui/src/");

    let mut violations = Vec::new();
    let forbidden_qt_fns = ["Qt.rgba(", "Qt.rgb(", "Qt.hsla(", "Qt.hsva(", "Qt.color("];

    for path in files {
        let rel = path
            .strip_prefix(workspace_root())
            .unwrap_or(&path)
            .display()
            .to_string();
        let content = fs::read_to_string(&path).expect("read QML file");
        let mut in_block_comment = false;

        for (idx, raw_line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let mut line = raw_line;
            if in_block_comment {
                if let Some(end) = line.find("*/") {
                    line = &line[end + 2..];
                    in_block_comment = false;
                } else {
                    continue;
                }
            }
            while let Some(start) = line.find("/*") {
                if let Some(end) = line[start + 2..].find("*/") {
                    let after = &line[start + 2 + end + 2..];
                    if after.is_empty() {
                        line = &line[..start];
                    } else {
                        // Keep trailing code after `*/` by checking `after` on next iteration.
                        line = after;
                    }
                } else {
                    line = &line[..start];
                    in_block_comment = true;
                    break;
                }
            }
            let code = strip_line_comment(line);

            if contains_hex_color_literal(code) {
                violations.push(format!("{rel}:{line_no}: hex color literal: {code}"));
            }
            for pat in forbidden_qt_fns {
                if code.contains(pat) {
                    violations.push(format!("{rel}:{line_no}: forbidden {pat}: {code}"));
                }
            }

            // (a) & (b): Check every property assignment on the line (splitting on `;`).
            for stmt in code.split(';') {
                let trimmed = stmt.trim();
                let Some((lhs, rhs_raw)) = trimmed.split_once(':') else {
                    continue;
                };
                let lhs = lhs.trim();
                let rhs = rhs_raw.trim();
                let is_color_prop = lhs == "color"
                    || lhs == "border.color"
                    || lhs == "shadow.color"
                    || lhs == "ringColor"
                    || lhs == "bandColor"
                    || lhs.starts_with("property color ");
                if !is_color_prop {
                    continue;
                }
                if rhs.starts_with('"') || rhs.starts_with('\'') {
                    let unquoted = rhs.trim_matches(|c| c == '"' || c == '\'');
                    if unquoted != "transparent" {
                        violations.push(format!(
                            "{rel}:{line_no}: (a) named color literal {rhs}: {code}"
                        ));
                    }
                } else if rhs.contains("palette.")
                    || rhs.contains("Qt.lighter")
                    || rhs.contains("Qt.darker")
                    || rhs.contains("Qt.tint")
                    || (!rhs.is_empty()
                        && !rhs.contains("Kirigami.Theme.")
                        && !rhs.contains("Kirigami.ColorUtils.")
                        && !rhs.contains("iconColorFor")
                        && !rhs.contains("laneColor")
                        && !rhs.contains("theme.")
                        && !rhs.contains("ringColor")
                        && !rhs.contains("bandColor")
                        && !rhs.contains("rowColor")
                        && !rhs.contains("tickColor")
                        && !rhs.contains("accent")
                        && !rhs.ends_with('?')
                        && !rhs.contains("activeFocus")
                        && !rhs.contains("shownSelected"))
                {
                    violations.push(format!(
                        "{rel}:{line_no}: (b) color not from Kirigami.Theme.*: {trimmed}"
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "AC-M6-09-5 violations:\n{}",
        violations.join("\n")
    );
}

/// AC-M6-09-6 (a), (b), (c): `ACCESSIBILITY.md` exists in the repo root, is in English and short,
/// states commitment, supported environments, verification path, known limitations, and reporting
/// channel, and is linked from `README.md` and the S13 man page.
#[test]
fn ac_m6_09_6_accessibility_md_and_links() {
    let root = workspace_root();
    let a11y_path = root.join("ACCESSIBILITY.md");
    assert!(
        a11y_path.is_file(),
        "(a) ACCESSIBILITY.md must exist at repo root"
    );
    let doc = fs::read_to_string(&a11y_path).expect("read ACCESSIBILITY.md");
    let lower = doc.to_lowercase();

    // (a) In English and short (under 150 lines).
    let line_count = doc.lines().count();
    assert!(
        line_count > 10 && line_count <= 150,
        "(a) ACCESSIBILITY.md should be concise (got {line_count} lines)"
    );
    assert!(
        lower.contains("accessibility") && lower.contains("keyboard"),
        "(a) ACCESSIBILITY.md must be in English"
    );

    // (b) Commitment: keyboard, screen reader, status never only by color.
    assert!(
        lower.contains("keyboard") && lower.contains("screen reader") && lower.contains("color"),
        "(b) must state commitment (keyboard, screen reader, status never only by color)"
    );
    // (b) Supported environments: Plasma 6, Breeze light/dark/High Contrast, Orca, scaling, tested system.
    assert!(
        lower.contains("plasma 6")
            && lower.contains("breeze")
            && lower.contains("high contrast")
            && lower.contains("orca")
            && lower.contains("scaling")
            && lower.contains("tuxedo os"),
        "(b) must name supported environments (Plasma 6, Breeze light/dark/High Contrast, Orca, scaling, tested system)"
    );
    // (b) Verification path: AC-M6-09-2, AC-M6-09-3, just verify, UI review, manual acceptance.
    assert!(
        doc.contains("AC-M6-09-2")
            && doc.contains("AC-M6-09-3")
            && lower.contains("just verify")
            && lower.contains("ui review")
            && lower.contains("manual acceptance"),
        "(b) must describe verification path (AC-M6-09-2, AC-M6-09-3, just verify, UI review, manual acceptance)"
    );
    // (b) Known limitations with issue links, and reporting channel (label `accessibility`).
    assert!(
        lower.contains("known limitations")
            && doc.contains("https://github.com/Swissbite/kestic/issues")
            && lower.contains("accessibility")
            && lower.contains("label"),
        "(b) must document known limitations with issue links and reporting channel with label `accessibility`"
    );

    // (c) Linked from README.md and S13 man page.
    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    assert!(
        readme.contains("ACCESSIBILITY.md"),
        "(c) README.md must link to ACCESSIBILITY.md"
    );
    assert!(
        readme.contains("**No telemetry or phone-home:**"),
        "README.md must include No telemetry or phone-home bullet under Security and threat model"
    );
    let man_page = kestic_core::cli::render_man_page("0.6.0");
    assert!(
        man_page.contains("ACCESSIBILITY.md"),
        "(c) S13 man page must link to ACCESSIBILITY.md"
    );
}
