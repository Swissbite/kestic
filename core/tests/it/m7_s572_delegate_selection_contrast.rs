// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Regression lint for issue #572: every custom-`contentItem` `Controls.ItemDelegate` across
//! `gui/src/` must switch its labels, icons, and chevrons to `Kirigami.Theme.highlightedTextColor`
//! / `selected` when `highlighted || down`, so light selection backgrounds (such as TUXEDO Dark)
//! never render unreadable white text or icons on light grey.

use std::collections::BTreeSet;

use kestic_test_support::source_texts::qml_files;
use kestic_test_support::workspace::workspace_root;

/// Strips `//` comments and string literal contents so braces and identifiers in comments/strings
/// never confuse the block scanner.
fn strip_comments_and_strings(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(_) if c == '\\' => {
                chars.next();
            }
            Some(q) if c == q => {
                quote = None;
                out.push(c);
            }
            Some(_) => {}
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                out.push(c);
            }
            None if c == '/' && chars.peek() == Some(&'/') => break,
            None => out.push(c),
        }
    }
    out.trim().to_string()
}

fn depth_change(code: &str) -> i32 {
    let opened = i32::try_from(code.matches('{').count()).expect("open braces");
    let closed = i32::try_from(code.matches('}').count()).expect("close braces");
    opened - closed
}

/// Returns the inclusive slice of lines belonging to the `{ ... }` block starting at `start`.
fn block_lines<'a>(lines: &[&'a str], start: usize) -> Vec<(usize, &'a str)> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    for (offset, line) in lines[start..].iter().enumerate() {
        depth += depth_change(&strip_comments_and_strings(line));
        out.push((start + offset, *line));
        if depth <= 0 {
            break;
        }
    }
    out
}

/// Checks whether `code` opens an object of `type_name` (standalone, prefixed, or as a property).
fn opens_type(code: &str, type_name: &str) -> bool {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let opening = format!("{type_name}{{");
    compact.starts_with(&opening)
        || compact.contains(&format!(".{opening}"))
        || compact.contains(&format!(":{opening}"))
}

/// Collects direct property declarations/bindings inside a `{ ... }` block, joining continuation
/// lines that belong to the same binding.
fn direct_statements(block: &[(usize, &str)]) -> Vec<String> {
    let mut depth = 0i32;
    let mut stmts: Vec<String> = Vec::new();
    for (_, line) in block {
        let code = strip_comments_and_strings(line);
        let before = depth;
        depth += depth_change(&code);
        if before != 1 || code.is_empty() || code == "}" {
            continue;
        }
        let starts_continuation = code.starts_with('?')
            || code.starts_with(':')
            || code.starts_with("&&")
            || code.starts_with("||")
            || code.starts_with('+')
            || code.starts_with('.');
        let is_new_stmt = !starts_continuation
            && (code.contains(':')
                || code.starts_with("function ")
                || code.starts_with("signal ")
                || code.starts_with("component "));
        if is_new_stmt || stmts.is_empty() {
            stmts.push(code);
        } else if let Some(last) = stmts.last_mut() {
            last.push(' ');
            last.push_str(&code);
        }
    }
    stmts
}

fn binding_value<'a>(stmts: &'a [String], prop: &str) -> Option<&'a str> {
    let prefix = format!("{prop}:");
    stmts.iter().find_map(|s| {
        s.strip_prefix(&prefix)
            .map(str::trim)
            .filter(|v| !v.starts_with('{'))
    })
}

fn uses_selection_flag(expr: &str, selected_props: &[String]) -> bool {
    (expr.contains("highlighted") && expr.contains("||") && expr.contains("down"))
        || selected_props.iter().any(|p| {
            expr.contains(&format!(".{p}"))
                || expr
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|tok| tok == p)
        })
}

fn uses_highlighted_color(expr: &str, selected_props: &[String], color_props: &[String]) -> bool {
    if expr.contains("Kirigami.Theme.highlightedTextColor")
        && uses_selection_flag(expr, selected_props)
    {
        return true;
    }
    color_props.iter().any(|p| {
        expr.contains(&format!(".{p}"))
            || expr
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|tok| tok == p)
    })
}

/// Inspects direct delegate declarations for `highlighted || down` boolean helpers and
/// `highlightedTextColor`-aware color helpers.
fn delegate_helpers(delegate_block: &[(usize, &str)]) -> (Vec<String>, Vec<String>) {
    let stmts = direct_statements(delegate_block);
    let mut selected_props = Vec::new();
    for stmt in &stmts {
        if let Some(rest) = stmt
            .strip_prefix("readonly property bool ")
            .or_else(|| stmt.strip_prefix("property bool "))
            && let Some((name, expr)) = rest.split_once(':')
            && expr.contains("highlighted")
            && expr.contains("||")
            && expr.contains("down")
        {
            selected_props.push(name.trim().to_string());
        }
    }
    let mut color_props = Vec::new();
    for stmt in &stmts {
        if let Some(rest) = stmt
            .strip_prefix("readonly property color ")
            .or_else(|| stmt.strip_prefix("property color "))
            && let Some((name, expr)) = rest.split_once(':')
            && expr.contains("Kirigami.Theme.highlightedTextColor")
            && uses_selection_flag(expr, &selected_props)
        {
            color_props.push(name.trim().to_string());
        }
    }
    (selected_props, color_props)
}

const SKIPPED_SUBTREES: [&str; 5] = ["ToolTip", "Button", "InlineMessage", "Menu", "CheckBox"];

fn inspect_content_item(
    file: &str,
    lines: &[&str],
    content_start: usize,
    selected_props: &[String],
    color_props: &[String],
    violations: &mut Vec<String>,
) {
    let content_block = block_lines(lines, content_start);
    let mut skip_until: Option<usize> = None;

    for &(line_idx, raw_line) in &content_block {
        if let Some(end_idx) = skip_until {
            if line_idx <= end_idx {
                continue;
            }
            skip_until = None;
        }
        let code = strip_comments_and_strings(raw_line);
        if SKIPPED_SUBTREES.iter().any(|t| opens_type(&code, t)) {
            let sub = block_lines(lines, line_idx);
            skip_until = sub.last().map(|(i, _)| *i);
            continue;
        }

        if opens_type(&code, "Label") || opens_type(&code, "Heading") {
            let stmts = direct_statements(&block_lines(lines, line_idx));
            match binding_value(&stmts, "color") {
                None => violations.push(format!(
                    "{file}:{}: Label/Heading inside ItemDelegate.contentItem missing `color:` binding to Kirigami.Theme.highlightedTextColor",
                    line_idx + 1
                )),
                Some(expr) if !uses_highlighted_color(expr, selected_props, color_props) => {
                    violations.push(format!(
                        "{file}:{}: Label/Heading `color: {expr}` must switch to Kirigami.Theme.highlightedTextColor when highlighted || down",
                        line_idx + 1
                    ));
                }
                Some(_) => {}
            }
        } else if opens_type(&code, "Icon") && code.contains("Kirigami.Icon") {
            let stmts = direct_statements(&block_lines(lines, line_idx));
            match binding_value(&stmts, "selected") {
                None => violations.push(format!(
                    "{file}:{}: Kirigami.Icon inside ItemDelegate.contentItem missing `selected:` binding",
                    line_idx + 1
                )),
                Some(expr) if !uses_selection_flag(expr, selected_props) => {
                    violations.push(format!(
                        "{file}:{}: Kirigami.Icon `selected: {expr}` must react to highlighted || down",
                        line_idx + 1
                    ));
                }
                Some(_) => {}
            }
            if let Some(color_expr) = binding_value(&stmts, "color")
                && !uses_highlighted_color(color_expr, selected_props, color_props)
            {
                violations.push(format!(
                    "{file}:{}: Kirigami.Icon with explicit `color: {color_expr}` must switch to Kirigami.Theme.highlightedTextColor when highlighted || down",
                    line_idx + 1
                ));
            }
        } else if opens_type(&code, "RowIcon") || opens_type(&code, "RowChevron") {
            let stmts = direct_statements(&block_lines(lines, line_idx));
            match binding_value(&stmts, "onSelection") {
                None => violations.push(format!(
                    "{file}:{}: RowIcon/RowChevron inside ItemDelegate.contentItem missing `onSelection:` binding",
                    line_idx + 1
                )),
                Some(expr) if !uses_selection_flag(expr, selected_props) => {
                    violations.push(format!(
                        "{file}:{}: RowIcon/RowChevron `onSelection: {expr}` must react to highlighted || down",
                        line_idx + 1
                    ));
                }
                Some(_) => {}
            }
        }
    }
}

fn check_qml_source(file: &str, text: &str) -> (usize, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut checked_delegates = 0usize;
    let mut violations = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        let code = strip_comments_and_strings(line);
        if !opens_type(&code, "ItemDelegate") {
            continue;
        }
        let delegate_block = block_lines(&lines, i);
        let mut depth = 0i32;
        let mut content_start = None;
        for &(idx, l) in &delegate_block {
            let c = strip_comments_and_strings(l);
            let before = depth;
            depth += depth_change(&c);
            if before == 1 && c.starts_with("contentItem:") && c.contains('{') {
                content_start = Some(idx);
                break;
            }
        }
        let Some(content_idx) = content_start else {
            continue;
        };
        checked_delegates += 1;
        let (selected_props, color_props) = delegate_helpers(&delegate_block);
        inspect_content_item(
            file,
            &lines,
            content_idx,
            &selected_props,
            &color_props,
            &mut violations,
        );
    }

    (checked_delegates, violations)
}

/// Issue #572 (a), (b): every custom-`contentItem` `Controls.ItemDelegate` in `gui/src/`
/// (excluding `BackupSnapshotsPage.qml`, which is removed by #573) switches label colors to
/// `Kirigami.Theme.highlightedTextColor` and icon selection state when `highlighted || down`.
#[test]
fn m7_s572_all_custom_item_delegates_bind_highlighted_text_and_icon_selection() {
    let files = qml_files(&workspace_root());
    assert!(files.len() > 40, "QML files scanned: {}", files.len());

    let mut total_delegates = 0usize;
    let mut checked_files = BTreeSet::new();
    let mut violations = Vec::new();

    for (name, text) in &files {
        if name == "BackupSnapshotsPage.qml" {
            continue;
        }
        let (count, file_violations) = check_qml_source(name, text);
        if count > 0 {
            total_delegates += count;
            checked_files.insert(name.clone());
        }
        violations.extend(file_violations);
    }

    for required in [
        "NewBackupWizard.qml",
        "BackupReassignPage.qml",
        "AdoptBackupsPage.qml",
        "RestoreDialog.qml",
    ] {
        assert!(
            checked_files.contains(required),
            "(a) primary affected file {required} was not scanned"
        );
    }
    assert!(
        total_delegates >= 18,
        "(b) expected at least 18 custom-contentItem ItemDelegates, scanned {total_delegates}"
    );
    assert!(
        violations.is_empty(),
        "(a, b) ItemDelegate selection contrast violations:\n{}",
        violations.join("\n")
    );
}

/// Issue #572 (b): the lint catches a delegate label missing `highlightedTextColor` or reacting
/// only to `highlighted` without `down`.
#[test]
fn m7_s572_checker_rejects_missing_highlighted_text_color() {
    let missing_color = r#"
Controls.ItemDelegate {
    id: row
    highlighted: true
    contentItem: RowLayout {
        Controls.Label {
            text: "Destination"
        }
    }
}
"#;
    let (count, errs) = check_qml_source("Synthetic.qml", missing_color);
    assert_eq!(count, 1);
    assert!(
        errs.iter().any(|e| e.contains("missing `color:`")),
        "expected missing color error, got: {errs:?}"
    );

    let missing_down = r#"
Controls.ItemDelegate {
    id: row
    highlighted: true
    contentItem: RowLayout {
        Controls.Label {
            text: "Destination"
            color: row.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
        }
    }
}
"#;
    let (_, errs) = check_qml_source("Synthetic.qml", missing_down);
    assert!(
        errs.iter().any(|e| e.contains("highlighted || down")),
        "expected highlighted || down error, got: {errs:?}"
    );
}

/// Issue #572 (b): the lint catches a `Kirigami.Icon` missing `selected:` or using an explicit
/// `color:` without switching to `highlightedTextColor`.
#[test]
fn m7_s572_checker_rejects_missing_icon_selected() {
    let missing_selected = r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Kirigami.Icon {
            source: "folder"
        }
    }
}
"#;
    let (_, errs) = check_qml_source("Synthetic.qml", missing_selected);
    assert!(
        errs.iter().any(|e| e.contains("missing `selected:`")),
        "expected missing selected error, got: {errs:?}"
    );

    let static_icon_color = r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Kirigami.Icon {
            source: "emblem-ok-symbolic"
            selected: row.shownSelected
            color: Kirigami.Theme.textColor
        }
    }
}
"#;
    let (_, errs) = check_qml_source("Synthetic.qml", static_icon_color);
    assert!(
        errs.iter().any(|e| e.contains("explicit `color:")),
        "expected explicit icon color error, got: {errs:?}"
    );
}
