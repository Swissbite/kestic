// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Regression lint for issue #572: every custom-`contentItem` `ItemDelegate` / `SubtitleDelegate`
//! across `gui/src/` must switch its labels, icons, and chevrons to
//! `Kirigami.Theme.highlightedTextColor` / `selected` when `highlighted || down`, so light
//! selection backgrounds (such as TUXEDO Dark) never render unreadable white text or icons on
//! light grey.

use std::collections::BTreeSet;

use kestic_test_support::source_texts::qml_files;
use kestic_test_support::workspace::workspace_root;

/// Strips `//` line comments, `/* ... */` block comments (single- and multi-line), and string
/// literal contents from an entire QML source file while preserving exact line breaks so line
/// numbers remain unchanged.
fn strip_qml_comments_and_strings(text: &str) -> Vec<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    let mut in_block_comment = false;
    let mut in_line_comment = false;

    while let Some(c) = chars.next() {
        if in_line_comment {
            if c == '\n' {
                in_line_comment = false;
                out.push('\n');
            }
            continue;
        }
        if in_block_comment {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block_comment = false;
            } else if c == '\n' {
                out.push('\n');
            }
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                if chars.next() == Some('\n') {
                    out.push('\n');
                }
            } else if c == q {
                quote = None;
                out.push(c);
            } else if c == '\n' {
                quote = None;
                out.push('\n');
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                in_line_comment = true;
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                in_block_comment = true;
            }
            _ => out.push(c),
        }
    }

    out.split('\n').map(|l| l.trim().to_string()).collect()
}

fn depth_change(code: &str) -> i32 {
    let opened = i32::try_from(code.matches('{').count()).expect("open braces");
    let closed = i32::try_from(code.matches('}').count()).expect("close braces");
    opened - closed
}

/// Returns the inclusive slice of `(line_index, stripped_line)` belonging to the `{ ... }` block
/// starting at `start` (allowing the opening `{` to appear on a following line).
fn block_lines(lines: &[String], start: usize) -> Vec<(usize, &str)> {
    let mut depth = 0i32;
    let mut opened_any = false;
    let mut out = Vec::new();
    for (offset, line) in lines[start..].iter().enumerate() {
        let delta = depth_change(line);
        if line.contains('{') {
            opened_any = true;
        }
        depth += delta;
        out.push((start + offset, line.as_str()));
        if opened_any && depth <= 0 {
            break;
        }
    }
    out
}

/// Checks whether `code` opens an object of `type_name` (standalone, module-prefixed, or as a
/// property value), allowing `{` to be either on this line or on the next non-empty line.
fn opens_type_at(lines: &[String], idx: usize, type_name: &str) -> bool {
    let line = lines[idx].as_str();
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    let has_brace_here = compact.contains('{');
    let next_opens_brace = !has_brace_here
        && lines[idx + 1..]
            .iter()
            .find(|l| !l.is_empty())
            .is_some_and(|l| l.starts_with('{'));
    if !has_brace_here && !next_opens_brace {
        return false;
    }
    let head = compact.split('{').next().unwrap_or("");
    let candidate = head.rsplit(':').next().unwrap_or(head);
    candidate == type_name || candidate.ends_with(&format!(".{type_name}"))
}

/// Collects direct property declarations/bindings inside a `{ ... }` block, joining continuation
/// lines that belong to the same binding.
fn direct_statements(block: &[(usize, &str)]) -> Vec<String> {
    let mut depth = 0i32;
    let mut stmts: Vec<String> = Vec::new();
    for &(_, code) in block {
        let before = depth;
        depth += depth_change(code);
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
                || code.starts_with("required ")
                || code.starts_with("property ")
                || code.starts_with("readonly ")
                || code.starts_with("function ")
                || code.starts_with("signal ")
                || code.starts_with("component "));
        if is_new_stmt || stmts.is_empty() {
            stmts.push(code.to_string());
        } else if let Some(last) = stmts.last_mut() {
            last.push(' ');
            last.push_str(code);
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

fn strip_outer_parens(mut s: &str) -> &str {
    loop {
        let trimmed = s.trim();
        if let Some(inner) = trimmed.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
            let mut depth = 0i32;
            let mut wraps_whole = true;
            for ch in inner.chars() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth < 0 {
                            wraps_whole = false;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if wraps_whole && depth == 0 {
                s = inner;
                continue;
            }
        }
        return trimmed;
    }
}

/// Checks whether `expr` is strictly `<opt id.>highlighted || <opt id.>down` (in either order,
/// without negation or extra boolean operators).
fn is_highlighted_or_down_expr(expr: &str, delegate_id: Option<&str>) -> bool {
    let inner = strip_outer_parens(expr);
    let parts: Vec<&str> = inner.split("||").map(strip_outer_parens).collect();
    if parts.len() != 2 {
        return false;
    }
    let matches_prop = |part: &str, prop: &str| {
        part == prop || delegate_id.is_some_and(|id| part == format!("{id}.{prop}"))
    };
    (matches_prop(parts[0], "highlighted") && matches_prop(parts[1], "down"))
        || (matches_prop(parts[0], "down") && matches_prop(parts[1], "highlighted"))
}

struct DelegateContext {
    id: Option<String>,
    selected_props: Vec<String>,
    color_props: Vec<String>,
}

/// Checks whether `expr` positively references the delegate's `highlighted || down` state (requiring
/// `<id>.<prop>` qualification when the delegate declares an `id:`).
fn is_positive_selection_expr(expr: &str, ctx: &DelegateContext, require_id: bool) -> bool {
    let expr = strip_outer_parens(expr);
    if expr.starts_with('!') {
        return false;
    }
    if is_highlighted_or_down_expr(expr, ctx.id.as_deref()) {
        if require_id && let Some(id) = ctx.id.as_deref() {
            return expr.contains(&format!("{id}.highlighted"))
                && expr.contains(&format!("{id}.down"));
        }
        return true;
    }
    ctx.selected_props
        .iter()
        .any(|prop| match ctx.id.as_deref() {
            Some(id) if require_id => expr == format!("{id}.{prop}"),
            Some(id) => expr == prop || expr == format!("{id}.{prop}"),
            None => expr == prop,
        })
}

/// Splits a top-level ternary `cond ? then_branch : else_branch`.
fn split_ternary(expr: &str) -> Option<(&str, &str, &str)> {
    let expr = strip_outer_parens(expr);
    let mut paren = 0i32;
    let mut q_pos = None;
    for (i, ch) in expr.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '?' if paren == 0 => {
                q_pos = Some(i);
                break;
            }
            _ => {}
        }
    }
    let q = q_pos?;
    let cond = expr[..q].trim();
    let rest = &expr[q + 1..];
    let mut nested = 0i32;
    paren = 0;
    for (i, ch) in rest.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '?' if paren == 0 => nested += 1,
            ':' if paren == 0 && nested == 0 => {
                return Some((cond, rest[..i].trim(), rest[i + 1..].trim()));
            }
            ':' if paren == 0 => nested -= 1,
            _ => {}
        }
    }
    None
}

fn is_highlighted_color_expr(expr: &str, ctx: &DelegateContext, require_id: bool) -> bool {
    let expr = strip_outer_parens(expr);
    if let Some((cond, then_branch, _)) = split_ternary(expr)
        && is_positive_selection_expr(cond, ctx, require_id)
        && strip_outer_parens(then_branch) == "Kirigami.Theme.highlightedTextColor"
    {
        return true;
    }
    ctx.color_props.iter().any(|prop| match ctx.id.as_deref() {
        Some(id) if require_id => expr == format!("{id}.{prop}"),
        Some(id) => expr == prop || expr == format!("{id}.{prop}"),
        None => expr == prop,
    })
}

fn delegate_context(delegate_block: &[(usize, &str)]) -> DelegateContext {
    let stmts = direct_statements(delegate_block);
    let id = binding_value(&stmts, "id").map(ToOwned::to_owned);
    let mut selected_props = Vec::new();
    for stmt in &stmts {
        if let Some(rest) = stmt
            .strip_prefix("readonly property bool ")
            .or_else(|| stmt.strip_prefix("property bool "))
            && let Some((name, expr)) = rest.split_once(':')
            && is_highlighted_or_down_expr(expr, id.as_deref())
        {
            selected_props.push(name.trim().to_string());
        }
    }
    let mut ctx = DelegateContext {
        id,
        selected_props,
        color_props: Vec::new(),
    };
    for stmt in &stmts {
        if let Some(rest) = stmt
            .strip_prefix("readonly property color ")
            .or_else(|| stmt.strip_prefix("property color "))
            && let Some((name, expr)) = rest.split_once(':')
            && is_highlighted_color_expr(expr, &ctx, false)
        {
            ctx.color_props.push(name.trim().to_string());
        }
    }
    ctx
}

const SKIPPED_SUBTREES: [&str; 5] = ["ToolTip", "Button", "InlineMessage", "Menu", "CheckBox"];
const TEXT_TYPES: [&str; 4] = ["Label", "Heading", "Text", "SelectableLabel"];

fn inspect_content_item(
    file: &str,
    lines: &[String],
    content_start: usize,
    ctx: &DelegateContext,
    violations: &mut Vec<String>,
) {
    let content_block = block_lines(lines, content_start);
    let mut skip_until: Option<usize> = None;

    for &(line_idx, _) in &content_block {
        if let Some(end_idx) = skip_until {
            if line_idx <= end_idx {
                continue;
            }
            skip_until = None;
        }
        if SKIPPED_SUBTREES
            .iter()
            .any(|t| opens_type_at(lines, line_idx, t))
        {
            let sub = block_lines(lines, line_idx);
            skip_until = sub.last().map(|(i, _)| *i);
            continue;
        }

        if TEXT_TYPES.iter().any(|t| opens_type_at(lines, line_idx, t)) {
            let stmts = direct_statements(&block_lines(lines, line_idx));
            match binding_value(&stmts, "color") {
                None => violations.push(format!(
                    "{file}:{}: text item inside ItemDelegate.contentItem missing `color:` binding to Kirigami.Theme.highlightedTextColor",
                    line_idx + 1
                )),
                Some(expr) if !is_highlighted_color_expr(expr, ctx, true) => {
                    violations.push(format!(
                        "{file}:{}: text item `color: {expr}` must switch to Kirigami.Theme.highlightedTextColor when highlighted || down",
                        line_idx + 1
                    ));
                }
                Some(_) => {}
            }
        } else if opens_type_at(lines, line_idx, "Icon") {
            let stmts = direct_statements(&block_lines(lines, line_idx));
            match binding_value(&stmts, "selected") {
                None => violations.push(format!(
                    "{file}:{}: Icon inside ItemDelegate.contentItem missing `selected:` binding",
                    line_idx + 1
                )),
                Some(expr) if !is_positive_selection_expr(expr, ctx, true) => {
                    violations.push(format!(
                        "{file}:{}: Icon `selected: {expr}` must react to highlighted || down",
                        line_idx + 1
                    ));
                }
                Some(_) => {}
            }
            if let Some(color_expr) = binding_value(&stmts, "color")
                && !is_highlighted_color_expr(color_expr, ctx, true)
            {
                violations.push(format!(
                    "{file}:{}: Icon with explicit `color: {color_expr}` must switch to Kirigami.Theme.highlightedTextColor when highlighted || down",
                    line_idx + 1
                ));
            }
        } else if opens_type_at(lines, line_idx, "RowIcon")
            || opens_type_at(lines, line_idx, "RowChevron")
        {
            let stmts = direct_statements(&block_lines(lines, line_idx));
            match binding_value(&stmts, "onSelection") {
                None => violations.push(format!(
                    "{file}:{}: RowIcon/RowChevron inside ItemDelegate.contentItem missing `onSelection:` binding",
                    line_idx + 1
                )),
                Some(expr) if !is_positive_selection_expr(expr, ctx, true) => {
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

fn find_direct_content_item(lines: &[String], delegate_block: &[(usize, &str)]) -> Option<usize> {
    let mut depth = 0i32;
    let mut pending_content_item = false;
    for &(idx, code) in delegate_block {
        let before = depth;
        depth += depth_change(code);
        if pending_content_item && !code.is_empty() {
            if code.contains('{')
                || lines[idx + 1..]
                    .iter()
                    .find(|l| !l.is_empty())
                    .is_some_and(|l| l.starts_with('{'))
            {
                return Some(idx);
            }
            pending_content_item = false;
        }
        if before == 1
            && let Some(rhs) = code.strip_prefix("contentItem:")
        {
            let rhs = rhs.trim();
            if rhs.contains('{') {
                return Some(idx);
            }
            if rhs.is_empty() {
                pending_content_item = true;
            } else if lines[idx + 1..]
                .iter()
                .find(|l| !l.is_empty())
                .is_some_and(|l| l.starts_with('{'))
            {
                return Some(idx);
            }
        }
    }
    None
}

fn check_qml_source(file: &str, text: &str) -> (usize, Vec<String>) {
    let lines = strip_qml_comments_and_strings(text);
    let mut checked_delegates = 0usize;
    let mut violations = Vec::new();

    for i in 0..lines.len() {
        if !opens_type_at(&lines, i, "ItemDelegate")
            && !opens_type_at(&lines, i, "SubtitleDelegate")
        {
            continue;
        }
        let delegate_block = block_lines(&lines, i);
        let Some(content_idx) = find_direct_content_item(&lines, &delegate_block) else {
            continue;
        };
        checked_delegates += 1;
        let ctx = delegate_context(&delegate_block);
        inspect_content_item(file, &lines, content_idx, &ctx, &mut violations);
    }

    (checked_delegates, violations)
}

/// Issue #572 (a), (b): every custom-`contentItem` `ItemDelegate` and `SubtitleDelegate` in
/// `gui/src/` (excluding `BackupSnapshotsPage.qml`, which is removed by #573) switches text colors
/// to `Kirigami.Theme.highlightedTextColor` and icon selection state when `highlighted || down`.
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
        "TitleSubtitleDelegate.qml",
    ] {
        assert!(
            checked_files.contains(required),
            "(a) required delegate file {required} was not scanned"
        );
    }
    assert!(
        total_delegates >= 19,
        "(b) expected at least 19 custom-contentItem delegates, scanned {total_delegates}"
    );
    assert!(
        violations.is_empty(),
        "(a, b) ItemDelegate selection contrast violations:\n{}",
        violations.join("\n")
    );
}

/// Issue #572 (b): the lint rejects missing `color:`, `highlighted`-only bindings, inverted
/// ternaries, negated flags, broken boolean helpers, and unqualified id references.
#[test]
fn m7_s572_checker_rejects_broken_label_color_bindings() {
    let cases = [
        (
            "missing color",
            r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Controls.Label { text: "Destination" }
    }
}
"#,
            "missing `color:`",
        ),
        (
            "highlighted without down",
            r#"
Controls.ItemDelegate {
    id: row
    contentItem: RowLayout {
        Controls.Label {
            color: row.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
        }
    }
}
"#,
            "highlighted || down",
        ),
        (
            "inverted ternary",
            r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Controls.Label {
            color: row.shownSelected ? Kirigami.Theme.textColor : Kirigami.Theme.highlightedTextColor
        }
    }
}
"#,
            "highlighted || down",
        ),
        (
            "negated flag",
            r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Controls.Label {
            color: !row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
        }
    }
}
"#,
            "highlighted || down",
        ),
        (
            "broken boolean helper",
            r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: !highlighted || !down
    contentItem: RowLayout {
        Controls.Label {
            color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
        }
    }
}
"#,
            "highlighted || down",
        ),
        (
            "unqualified property reference",
            r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Controls.Label {
            color: shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
        }
    }
}
"#,
            "highlighted || down",
        ),
    ];

    for (label, src, expected) in cases {
        let (count, errs) = check_qml_source("Synthetic.qml", src);
        assert_eq!(count, 1, "{label}: expected 1 delegate scanned");
        assert!(
            errs.iter().any(|e| e.contains(expected)),
            "{label}: expected error containing `{expected}`, got: {errs:?}"
        );
    }
}

/// Issue #572 (b): the lint strips `/* ... */` block comments, handles multiline `contentItem:`,
/// and checks icons (under any alias) and `Text` items.
#[test]
fn m7_s572_checker_handles_block_comments_multiline_content_and_icons() {
    let block_comment = r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Controls.Label {
            color: Kirigami.Theme.textColor /* row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor */
        }
    }
}
"#;
    let (_, errs) = check_qml_source("Synthetic.qml", block_comment);
    assert!(
        errs.iter().any(|e| e.contains("highlighted || down")),
        "block comment must not satisfy color check, got: {errs:?}"
    );

    let multiline_content = r#"
Controls.ItemDelegate {
    id: row
    contentItem:
        RowLayout {
            Text { text: "Plain" }
        }
}
"#;
    let (count, errs) = check_qml_source("Synthetic.qml", multiline_content);
    assert_eq!(count, 1, "multiline contentItem must be scanned");
    assert!(
        errs.iter().any(|e| e.contains("missing `color:`")),
        "multiline contentItem missing color must fail, got: {errs:?}"
    );

    let missing_icon_selected = r#"
Controls.ItemDelegate {
    id: row
    readonly property bool shownSelected: highlighted || down
    contentItem: RowLayout {
        Icon { source: "folder" }
        Kirigami.Icon {
            source: "emblem-ok-symbolic"
            selected: row.shownSelected
            color: Kirigami.Theme.textColor
        }
    }
}
"#;
    let (_, errs) = check_qml_source("Synthetic.qml", missing_icon_selected);
    assert!(
        errs.iter().any(|e| e.contains("missing `selected:`")),
        "Icon without Kirigami prefix must require selected:, got: {errs:?}"
    );
    assert!(
        errs.iter().any(|e| e.contains("explicit `color:")),
        "Icon with static color must fail, got: {errs:?}"
    );
}
