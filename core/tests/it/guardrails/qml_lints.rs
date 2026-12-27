// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Static QML guardrails over every file below `gui/src/`:
//! - AC-M4-01-7 (d): every list is a `KeyboardList` (one Tab stop); no row is its own Tab stop.
//! - AC-M6-40-3 (b): English headings and section titles use Title Case without trailing colons.
//! - AC-M6-40-4 (b): message buttons sit in `actions`, not directly after the message.
//! - AC-M6-40-6 (a), (d): small action/decoration icons are `-symbolic`; secret fields use
//!   `Kirigami.PasswordField`.

use kestic_test_support::source_texts::{
    qml_block as block, qml_files as load_qml_files, qml_own_lines as own_lines,
};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeMap;
use std::fs;

fn qml_files() -> Vec<(String, String)> {
    load_qml_files(&workspace_root())
}

// ---------------------------------------------------------------------------
// AC-M4-01-7 (d): KeyboardList single Tab stop
// ---------------------------------------------------------------------------

/// The code of a QML line: trimmed, its string literals emptied and its `//` comment removed,
/// so braces and property names in texts and comments count for nothing.
fn code_of(line: &str) -> String {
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
    let opened = i32::try_from(code.matches('{').count()).expect("count");
    let closed = i32::try_from(code.matches('}').count()).expect("count");
    opened - closed
}

fn direct_lines(lines: &[&str], start: usize) -> Vec<String> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    for line in &lines[start..] {
        let code = code_of(line);
        let before = depth;
        depth += depth_change(&code);
        if before == 1 {
            out.push(code);
        }
        if depth <= 0 && before > 0 {
            break;
        }
    }
    out
}

fn block_lines<'a>(lines: &[&'a str], start: usize) -> Vec<&'a str> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    for line in &lines[start..] {
        depth += depth_change(&code_of(line));
        out.push(*line);
        if depth <= 0 {
            break;
        }
    }
    out
}

fn opens(code: &str, type_name: &str) -> bool {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let opening = format!("{type_name}{{");
    compact.starts_with(&opening)
        || compact.contains(&format!(".{opening}"))
        || compact.contains(&format!(":{opening}"))
}

const TAB_STOP_CONTROLS: [&str; 12] = [
    "Button{",
    "Delegate{",
    "ListItem{",
    "Field{",
    "Slider{",
    "CheckBox{",
    "Switch{",
    "TextArea{",
    "ComboBox{",
    "SpinBox{",
    "Card{",
    "Chip{",
];

fn opens_tab_stop_control(code: &str) -> bool {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    TAB_STOP_CONTROLS.iter().any(|c| compact.contains(c))
}

fn tab_stops_in(block: &[&str]) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, line) in block.iter().enumerate().skip(1) {
        let code = code_of(line);
        if code.starts_with("activeFocusOnTab: true") {
            out.push(i);
            continue;
        }
        if !opens_tab_stop_control(&code) {
            continue;
        }
        let own = if depth_change(&code) == 0 {
            vec![code]
        } else {
            direct_lines(block, i)
        };
        let click_only = own.iter().any(|l| {
            l.contains("focusPolicy: Qt.NoFocus")
                || l.contains("focusPolicy: Qt.ClickFocus")
                || l.contains("activeFocusOnTab: false")
        });
        if !click_only {
            out.push(i);
        }
    }
    out
}

const REPEATER_EXEMPTIONS: [(&str, &str); 20] = [
    (
        "BackupConditionsEditPage.qml",
        "form rows, one check box per known network.",
    ),
    (
        "BackupExcludesEditPage.qml",
        "form rows, one exclude rule each with its own controls.",
    ),
    (
        "BackupRetentionPage.qml",
        "form rows of the retention table, the switch of each count rule.",
    ),
    (
        "BackupRetentionPage.qml",
        "form rows of the retention table, the number of each count rule.",
    ),
    (
        "BackupRetentionPage.qml",
        "form rows of the retention table, «All» of each count rule.",
    ),
    (
        "BackupRetentionPage.qml",
        "form rows of the retention table, the switch of each time rule.",
    ),
    (
        "BackupRetentionPage.qml",
        "form rows of the retention table, the amount of each time rule.",
    ),
    (
        "BackupRetentionPage.qml",
        "form rows of the retention table, the unit of each time rule.",
    ),
    (
        "BackupScheduleEditPage.qml",
        "a row of buttons, one per weekday.",
    ),
    (
        "DestinationDetailsForm.qml",
        "form rows of the environment variables",
    ),
    (
        "DialogFooter.qml",
        "the buttons of a dialog footer, one per action.",
    ),
    (
        "DestinationTypeChooser.qml",
        "radio choices of the cloud service",
    ),
    (
        "DestinationTypeChooser.qml",
        "the cards of the ready destination types",
    ),
    (
        "DestinationTypeChooser.qml",
        "the cards of the destination types that need a program",
    ),
    (
        "KindChips.qml",
        "the filter chips by kind, a row of buttons.",
    ),
    ("MainHeaderArea.qml", "the breadcrumb, a row of buttons."),
    (
        "OverviewPage.qml",
        "the backup cards, a card grid; each card is a Tab stop of its own.",
    ),
    ("RestoreBrowsePage.qml", "the path row, a row of buttons."),
    (
        "ExcludeFolderPickerDialog.qml",
        "the path row, a row of breadcrumb buttons.",
    ),
    (
        "RunDetailPage.qml",
        "one card per command, each with its text to read and copy.",
    ),
];

fn repeats_tab_stops(lines: &[&str], start: usize) -> bool {
    !tab_stops_in(&block_lines(lines, start)).is_empty()
}

/// AC-M4-01-7 (d): a control on one line, and one with more code after its brace, is a
/// Tab-stop row; one that takes the focus by click only is not.
#[test]
fn ac_m4_01_7_one_line_controls_count_as_tab_stop_rows() {
    let one_line = [
        "Repeater {",
        "    delegate: Controls.Button { text: \"x\" }",
        "}",
    ];
    assert!(repeats_tab_stops(&one_line, 0), "a control on one line");
    let trailing = [
        "Repeater {",
        "    delegate: Controls.CheckBox { // a row",
        "        text: \"x\"",
        "    }",
        "}",
    ];
    assert!(
        repeats_tab_stops(&trailing, 0),
        "a control with a comment after its brace"
    );
    let click_only = [
        "Repeater {",
        "    delegate: Controls.Button { text: \"x\"; focusPolicy: Qt.ClickFocus }",
        "}",
    ];
    assert!(
        !repeats_tab_stops(&click_only, 0),
        "a control that takes the focus by click only"
    );
}

/// AC-M4-01-7 (d): every kind of control that is a Tab stop counts as a Tab-stop row, also
/// after a text or comment with braces; a commented-out focus policy does not hide it.
#[test]
fn ac_m4_01_7_every_tab_stop_control_counts_as_tab_stop_row() {
    for control in [
        "Controls.CheckDelegate",
        "Controls.RadioDelegate",
        "Controls.SwitchDelegate",
        "Controls.SwipeDelegate",
        "Kirigami.SwipeListItem",
        "Kirigami.BasicListItem",
        "Kirigami.SearchField",
        "Kirigami.PasswordField",
        "Controls.Slider",
        "Kirigami.NavigationTabButton",
    ] {
        let delegate = format!("    delegate: {control} {{");
        let rows = ["Repeater {", &delegate, "        text: \"x\"", "    }", "}"];
        assert!(repeats_tab_stops(&rows, 0), "{control}");
    }
    let brace_in_text = [
        "Repeater {",
        "    delegate: RowLayout {",
        "        Controls.Label { text: \"}}\" }",
        "        Controls.Button { text: \"x\" }",
        "    }",
        "}",
    ];
    assert!(repeats_tab_stops(&brace_in_text, 0), "a brace in a text");
    let commented_policy = [
        "Repeater {",
        "    delegate: Controls.Button {",
        "        // focusPolicy: Qt.NoFocus",
        "        text: \"x\"",
        "    }",
        "}",
    ];
    assert!(
        repeats_tab_stops(&commented_policy, 0),
        "a commented-out focus policy"
    );
    let no_space = [
        "Repeater {",
        "    delegate: Controls.CheckBox{",
        "        text: \"x\"",
        "    }",
        "}",
    ];
    assert!(
        repeats_tab_stops(&no_space, 0),
        "a control without a space before its brace"
    );
    assert!(
        opens(&code_of("Repeater{"), "Repeater"),
        "a Repeater without a space"
    );
    assert!(
        opens(&code_of("QtQuick.Repeater {"), "Repeater"),
        "a Repeater with its module"
    );
    assert!(
        !opens(&code_of("// Repeater {"), "Repeater"),
        "a Repeater in a comment"
    );
}

/// AC-M4-01-7 (d): a `Repeater` whose rows are Tab stops must match `REPEATER_EXEMPTIONS`.
#[test]
fn ac_m4_01_7_no_repeater_lists_tab_stop_rows() {
    let mut found: Vec<(String, String)> = Vec::new();
    for (name, text) in qml_files() {
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !opens(&code_of(line), "Repeater") || !repeats_tab_stops(&lines, i) {
                continue;
            }
            let above = i.checked_sub(1).map_or("", |j| lines[j].trim());
            let reason = above.strip_prefix("// Not a list: ");
            assert!(
                reason.is_some(),
                "(d) {name}:{}: a Repeater with Tab-stop rows; a list is a KeyboardList",
                i + 1
            );
            found.push((name.clone(), reason.unwrap_or_default().to_string()));
        }
    }
    found.sort();
    let mut expected: Vec<(String, String)> = REPEATER_EXEMPTIONS
        .iter()
        .map(|(f, r)| ((*f).to_string(), (*r).to_string()))
        .collect();
    expected.sort();
    assert_eq!(
        found, expected,
        "(d) the Repeaters with Tab-stop rows are exactly the exemptions of AC-M4-01-7"
    );
}

/// AC-M4-01-7 (d): a row of `Kirigami.Chip`s is a row of Tab stops.
#[test]
fn ac_m4_01_7_chips_count_as_tab_stop_rows() {
    let (_, text) = qml_files()
        .into_iter()
        .find(|(name, _)| name == "KindChips.qml")
        .expect("KindChips.qml");
    let lines: Vec<&str> = text.lines().collect();
    let repeater = lines
        .iter()
        .position(|l| opens(&code_of(l), "Repeater"))
        .expect("the Repeater of the chips");
    assert!(repeats_tab_stops(&lines, repeater));
}

/// AC-M4-01-7 (d): (a) no plain `ListView`, (b) rows focus on click only, (c) none is a Tab stop.
#[test]
fn ac_m4_01_7_every_list_is_one_tab_stop_in_every_qml_file() {
    let files = qml_files();
    assert!(files.len() > 40, "QML files found: {}", files.len());
    let mut rows = 0;
    for (name, text) in &files {
        if name == "KeyboardList.qml" {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let code = line.trim();
            assert!(
                !(code.starts_with("ListView {") || code.contains(": ListView {")),
                "(a) {name}:{}: a plain ListView",
                i + 1
            );
            if code.starts_with("delegate: Controls.ItemDelegate {") {
                rows += 1;
                let own = direct_lines(&lines, i);
                assert!(
                    own.iter().any(|l| l == "focusPolicy: Qt.ClickFocus"),
                    "(b) {name}:{}: a row that takes the focus by Tab",
                    i + 1
                );
                assert!(
                    !own.iter().any(|l| l.starts_with("activeFocusOnTab: true")),
                    "(c) {name}:{}: a row that is a Tab stop",
                    i + 1
                );
            }
        }
    }
    assert!(rows >= 15, "(b) rows of lists checked: {rows}");
}

/// AC-M4-01-7 (d): in every `KeyboardList`, (a) no row and (b) no control inside a row is a Tab
/// stop of its own; only the list is.
#[test]
fn ac_m4_01_7_no_row_of_a_keyboard_list_is_a_tab_stop() {
    let mut lists = 0;
    let mut rows = 0;
    for (name, text) in qml_files() {
        if name == "KeyboardList.qml" {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !opens(&code_of(line), "KeyboardList") {
                continue;
            }
            lists += 1;
            let block = block_lines(&lines, i);
            rows += block
                .iter()
                .filter(|l| {
                    let code = code_of(l);
                    code.starts_with("delegate:") && opens_tab_stop_control(&code)
                })
                .count();
            for at in tab_stops_in(&block) {
                let code = code_of(block[at]);
                assert!(
                    !code.starts_with("delegate:"),
                    "(a) {name}:{}: a row of a list is a Tab stop",
                    i + at + 1
                );
                assert!(
                    code.starts_with("delegate:"),
                    "(b) {name}:{}: a control in a row of a list is a Tab stop",
                    i + at + 1
                );
            }
        }
    }
    assert!(lists >= 19, "lists checked: {lists}");
    assert!(rows >= 17, "rows of lists checked: {rows}");
}

// ---------------------------------------------------------------------------
// AC-M6-40-3 (b): Headings and section titles in Title Case without colons
// ---------------------------------------------------------------------------

fn gui_texts() -> BTreeMap<String, String> {
    let src = fs::read_to_string(workspace_root().join("gui/src/ui_texts.rs")).expect("ui_texts");
    let mut out = BTreeMap::new();
    for line in src.lines() {
        let Some((left, right)) = line.split_once("=> i18n_noop(\"") else {
            continue;
        };
        let Some(code) = left.split('"').nth(1) else {
            continue;
        };
        let msgid = right.split("\")").next().expect("msgid");
        out.insert(code.to_string(), msgid.to_string());
    }
    out
}

fn literals_after(text: &str, call: &str) -> Vec<String> {
    text.match_indices(call)
        .filter_map(|(at, _)| {
            let rest = &text[at + call.len()..];
            rest.split('"').next().map(str::to_string)
        })
        .collect()
}

fn texts_of(value: &str, labels: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = literals_after(value, "i18n(\"");
    for at in value.match_indices("i18nc(\"").map(|(i, _)| i) {
        let rest = &value[at + "i18nc(\"".len()..];
        if let Some(text) = rest.split('"').nth(2) {
            out.push(text.to_string());
        }
    }
    for code in literals_after(value, "Texts.label(\"") {
        out.push(
            labels
                .get(&code)
                .cloned()
                .unwrap_or_else(|| panic!("unknown text code {code}")),
        );
    }
    out
}

fn property(block: &[String], name: &str) -> Option<String> {
    let prefix = format!("{name}:");
    let at = block
        .iter()
        .position(|l| l.trim_start().starts_with(&prefix))?;
    let mut value = block[at].trim_start()[prefix.len()..].to_string();
    for line in &block[at + 1..] {
        let t = line.trim_start();
        let starts_property = t.split_once(':').is_some_and(|(k, _)| {
            !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '.')
        });
        if starts_property || t.starts_with('}') || t.contains('{') {
            break;
        }
        value.push_str(t);
    }
    Some(value)
}

fn headings() -> Vec<(String, String)> {
    let labels = gui_texts();
    let mut out = Vec::new();
    for (file, src) in qml_files() {
        let lines: Vec<&str> = src.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim();
            if t.starts_with("Kirigami.Heading {") {
                let b = block(&lines, i);
                if let Some(value) = property(&b, "text") {
                    out.extend(
                        texts_of(&value, &labels)
                            .into_iter()
                            .map(|h| (file.clone(), h)),
                    );
                }
            } else if t.ends_with('{') && !t.starts_with("Kirigami.FormData") {
                let b = block(&lines, i);
                let own: Vec<String> = own_lines(&b);
                if own
                    .iter()
                    .any(|l| l.trim() == "Kirigami.FormData.isSection: true")
                    && let Some(value) = property(&own, "Kirigami.FormData.label")
                {
                    out.extend(
                        texts_of(&value, &labels)
                            .into_iter()
                            .map(|h| (file.clone(), h)),
                    );
                }
            }
        }
    }
    out
}

const MINOR: &[&str] = &[
    "a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at", "by", "in", "of",
    "off", "on", "per", "to", "via", "with", "from",
];

const VERBATIM: &[&str] = &["restic", "(prune)", "(check)", "(forget)"];

fn title_case_breaks(title: &str) -> Vec<String> {
    let words: Vec<&str> = title.split_whitespace().collect();
    let last = words.len().saturating_sub(1);
    words
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            if VERBATIM.contains(w) {
                return false;
            }
            let bare = w.trim_start_matches(['(', '‘', '“']);
            let Some(first) = bare.chars().next() else {
                return false;
            };
            if !first.is_alphabetic() {
                return false;
            }
            let minor = MINOR.contains(&bare.to_lowercase().as_str()) && *i != 0 && *i != last;
            !minor && !first.is_uppercase()
        })
        .map(|(_, w)| (*w).to_string())
        .collect()
}

/// AC-M6-40-3 (b): every English heading and section title is in Title Case and has no colon at
/// its end; question headings are exempt from Title Case.
#[test]
fn ac_m6_40_3_heading_msgids() {
    let all = headings();
    assert!(
        all.len() >= 30,
        "the scan found only {} headings, so it misses the QML",
        all.len()
    );
    let lower: Vec<String> = all
        .iter()
        .filter(|(_, h)| !h.ends_with('?'))
        .filter(|(_, h)| !title_case_breaks(h).is_empty())
        .map(|(f, h)| format!("{f}: «{h}»"))
        .collect();
    assert!(
        lower.is_empty(),
        "(b) headings not in Title Case: {lower:#?}"
    );
    let colon: Vec<String> = all
        .iter()
        .filter(|(_, h)| h.trim_end().ends_with(':'))
        .map(|(f, h)| format!("{f}: «{h}»"))
        .collect();
    assert!(
        colon.is_empty(),
        "(b) headings ending with a colon: {colon:#?}"
    );
}

#[test]
fn ac_m6_40_3_title_case_rule() {
    assert!(title_case_breaks("Mount Points Below the Source").is_empty());
    assert_eq!(
        title_case_breaks("Exclude these folders"),
        ["these", "folders"]
    );
    assert_eq!(title_case_breaks("the Source"), ["the"]);
    assert!(title_case_breaks("Clean Up (prune)").is_empty());
}

// ---------------------------------------------------------------------------
// AC-M6-40-4 (b): Message buttons belong in `actions`
// ---------------------------------------------------------------------------

const EXEMPT_MESSAGE_BUTTONS: &[&str] = &[
    "DrivesCheckAgainButton\"",
    "RemovableMediaRefreshButton\"",
    "AddAsNewButton\"",
];

fn is_inline_message_open(line: &str) -> bool {
    matches!(line.trim(), "Kirigami.InlineMessage {" | "LiteralMessage {")
}

fn buttons_after_messages(file: &str, src: &str) -> Vec<String> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !is_inline_message_open(line) {
            continue;
        }
        let (mut opened, mut closed) = (0usize, 0usize);
        let mut end = i;
        for (j, l) in lines.iter().enumerate().skip(i) {
            opened += l.matches('{').count();
            closed += l.matches('}').count();
            if closed >= opened {
                end = j;
                break;
            }
        }
        let next = lines
            .iter()
            .enumerate()
            .skip(end + 1)
            .map(|(j, l)| (j, l.trim()))
            .find(|(_, l)| !l.is_empty() && !l.starts_with("//"));
        if let Some((j, l)) = next
            && l.ends_with("Button {")
        {
            let name = lines
                .iter()
                .skip(j + 1)
                .take_while(|l| !l.trim().starts_with('}'))
                .find_map(|l| l.trim().strip_prefix("objectName:"))
                .unwrap_or("")
                .trim();
            if !EXEMPT_MESSAGE_BUTTONS.iter().any(|e| name.ends_with(e)) {
                out.push(format!("{file}:{}", j + 1));
            }
        }
    }
    out
}

/// AC-M6-40-4 (b): no QML file places a button directly after a message.
#[test]
fn ac_m6_40_4_message_buttons_in_actions() {
    let mut messages = 0;
    let mut loose = Vec::new();
    for (name, src) in qml_files() {
        messages += src.lines().filter(|l| is_inline_message_open(l)).count();
        loose.extend(buttons_after_messages(&name, &src));
    }
    assert!(
        messages >= 20,
        "the scan found only {messages} messages, so it misses the QML"
    );
    assert!(
        loose.is_empty(),
        "(b) buttons next to a message instead of in its actions: {loose:#?}"
    );
}

#[test]
fn ac_m6_40_4_message_button_scan() {
    let loose = "Kirigami.InlineMessage {\n    text: \"x\"\n}\n\nControls.Button {\n}\n";
    let exempt = "Kirigami.InlineMessage {\n}\nControls.Button {\n    objectName: p + \"AddAsNewButton\"\n}\n";
    assert!(buttons_after_messages("c.qml", exempt).is_empty());
    assert_eq!(buttons_after_messages("a.qml", loose), ["a.qml:5"]);
    let inside = "Kirigami.InlineMessage {\n    actions: [\n        Kirigami.Action {\n        }\n    ]\n}\nControls.Label {\n}\n";
    assert!(buttons_after_messages("b.qml", inside).is_empty());
    let literal_loose = "LiteralMessage {\n    plainText: \"x\"\n}\n\nControls.Button {\n}\n";
    assert_eq!(buttons_after_messages("d.qml", literal_loose), ["d.qml:5"]);
    let literal_exempt = "LiteralMessage {\n}\nControls.Button {\n    objectName: p + \"RemovableMediaRefreshButton\"\n}\n";
    assert!(buttons_after_messages("e.qml", literal_exempt).is_empty());
}

// ---------------------------------------------------------------------------
// AC-M6-40-6 (a), (d): `-symbolic` icons and `Kirigami.PasswordField`
// ---------------------------------------------------------------------------

fn sources(dir: &str, ext: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = files_with_ext(&workspace_root().join(dir), ext)
        .into_iter()
        .map(|p| {
            (
                p.file_name().expect("name").to_string_lossy().into_owned(),
                fs::read_to_string(&p).expect("read source"),
            )
        })
        .collect();
    out.sort();
    out
}

fn enclosing_object(lines: &[&str], at: usize) -> Option<usize> {
    let mut unopened = 0usize;
    for i in (0..at).rev() {
        let line = lines[i];
        unopened += line.matches('}').count();
        let opens = line.matches('{').count();
        if opens > unopened {
            if opens_object(line) {
                return Some(i);
            }
            unopened = 0;
        } else {
            unopened -= opens;
        }
    }
    None
}

fn type_name(line: &str) -> String {
    let t = line.trim().trim_end_matches('{').trim();
    let t = t.rsplit_once(": ").map_or(t, |(_, ty)| ty);
    t.split_whitespace().next().unwrap_or_default().to_string()
}

fn opens_object(line: &str) -> bool {
    line.trim().ends_with('{')
        && type_name(line)
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
}

fn value_at(lines: &[&str], at: usize, prefix: &str) -> String {
    let first = lines[at].trim_start()[prefix.len()..].trim().to_string();
    if first.starts_with('{') {
        return block(lines, at).join("\n");
    }
    let mut value = first;
    for line in &lines[at + 1..] {
        let t = line.trim_start();
        let continues = t.starts_with('?')
            || t.starts_with(':')
            || t.starts_with("||")
            || t.starts_with("&&")
            || t.starts_with('"')
            || t.starts_with('(')
            || value.trim_end().ends_with('?')
            || value.trim_end().ends_with(':')
            || value.trim_end().ends_with('(');
        if !continues {
            break;
        }
        value.push(' ');
        value.push_str(t);
    }
    value
}

fn icon_literals(value: &str) -> Vec<String> {
    let parts: Vec<&str> = value.split('"').collect();
    let mut out = Vec::new();
    for i in (1..parts.len()).step_by(2) {
        let lit = parts[i];
        let before = parts[i - 1].trim_end();
        let after = parts.get(i + 1).map_or("", |s| s.trim_start());
        let compared = before.ends_with("===")
            || before.ends_with("!==")
            || before.ends_with("==")
            || before.ends_with("!=")
            || before.ends_with("case")
            || after.starts_with("===")
            || after.starts_with("!==");
        let spelt = !lit.is_empty()
            && lit
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !compared && spelt {
            out.push(lit.to_string());
        }
    }
    out
}

fn function_returns(lines: &[&str], name: &str) -> Vec<String> {
    let opener = format!("function {name}(");
    let Some(at) = lines.iter().position(|l| l.contains(&opener)) else {
        return Vec::new();
    };
    block(lines, at)
        .iter()
        .filter_map(|l| l.split_once("return ").map(|(_, r)| r.to_string()))
        .flat_map(|r| icon_literals(&r))
        .collect()
}

fn called_functions(lines: &[&str], value: &str) -> Vec<String> {
    lines
        .iter()
        .filter_map(|l| {
            let rest = l.trim_start().strip_prefix("function ")?;
            Some(rest.split('(').next()?.to_string())
        })
        .filter(|f| value.contains(&format!(".{f}(")) || value.contains(&format!(" {f}(")))
        .collect()
}

fn shows_large(ty: &str, own: &[String]) -> bool {
    if ty == "Kirigami.PlaceholderMessage" {
        return true;
    }
    if ty == "TitleSubtitleDelegate" {
        return own.iter().any(|l| l.trim_start().starts_with("subtitle:"));
    }
    own.iter().any(|l| {
        let t = l.trim();
        let sizing = ["Width", "Height", "iconSize", "width:", "height:"]
            .iter()
            .any(|k| t.contains(k));
        let large_unit = [
            "iconSizes.medium",
            "iconSizes.large",
            "iconSizes.huge",
            "iconSizes.enormous",
            "gridUnit",
        ]
        .iter()
        .any(|k| t.contains(k));
        let large_number = t
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse::<u32>().ok())
            .any(|n| n >= 32);
        sizing && (large_unit || large_number)
    })
}

struct IconUse {
    place: String,
    name: String,
    large: bool,
    shows_state: bool,
}

const ICON_PROPERTIES: &[&str] = &["icon.name:", "icon.source:", "iconName:", "iconSource:"];
const ICON_TYPES: &[&str] = &["Kirigami.Icon", "RowIcon"];

fn qml_icon_uses() -> Vec<IconUse> {
    let mut out = Vec::new();
    for (file, src) in qml_files() {
        let lines: Vec<&str> = src.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            let Some(object) = enclosing_object(&lines, i) else {
                continue;
            };
            let ty = type_name(lines[object]);
            let prefix = ICON_PROPERTIES
                .iter()
                .find(|p| t.starts_with(**p))
                .copied()
                .or_else(|| {
                    (t.starts_with("source:") && ICON_TYPES.contains(&ty.as_str()))
                        .then_some("source:")
                });
            let Some(prefix) = prefix else {
                continue;
            };
            let value = value_at(&lines, i, prefix);
            let large = shows_large(&ty, &own_lines(&block(&lines, object)));
            let mut names = icon_literals(&value);
            for f in called_functions(&lines, &value) {
                names.extend(function_returns(&lines, &f));
            }
            for name in names {
                out.push(IconUse {
                    place: format!("{file}:{}", i + 1),
                    name,
                    large,
                    shows_state: prefix == "source:" || ty.ends_with("Message"),
                });
            }
        }
    }
    out
}

fn model_icon_uses() -> Vec<IconUse> {
    let mut out = Vec::new();
    for (file, src) in sources("gui/src", "rs") {
        let lines: Vec<&str> = src.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            let t = line.trim_start();
            let is_icon_fn = (t.starts_with("fn ")
                || t.starts_with("pub(crate) fn ")
                || t.starts_with("pub fn "))
                && (t.contains("fn icon_name(") || t.contains("fn change_icon("));
            if !is_icon_fn {
                continue;
            }
            for (j, l) in block(&lines, i).iter().enumerate() {
                if let Some((_, right)) = l.split_once("=>") {
                    for name in icon_literals(right) {
                        out.push(IconUse {
                            place: format!("{file}:{}", i + j + 1),
                            name,
                            large: false,
                            shows_state: false,
                        });
                    }
                }
            }
        }
    }
    out
}

const STATUS_ICONS: &[&str] = &[
    "state-ok",
    "state-warning",
    "state-error",
    "state-pause",
    "state-sync",
    "state-offline",
    "state-information",
    "chronometer",
    "alarm-symbolic",
    "network-connect",
    "network-disconnect",
    "object-locked",
    "process-stop",
    "drive-removable-media",
    "security-high",
];

/// AC-M6-40-6 (a): every action and decoration icon up to 22 px in the QML, and every row icon of
/// the restore models, is a `-symbolic` name; status icons in state displays and large icons keep
/// their names.
#[test]
fn ac_m6_40_6_a_symbolic_icons() {
    let qml = qml_icon_uses();
    assert!(
        qml.len() >= 150,
        "the scan found only {} icon names in the QML, so it misses some",
        qml.len()
    );
    assert!(
        qml.iter().any(|u| u.large) && qml.iter().any(|u| !u.large),
        "the scan tells no large icon from a small one"
    );
    let models = model_icon_uses();
    assert!(
        models.len() >= 10,
        "the scan found only {} row icons in the models",
        models.len()
    );
    let not_symbolic: Vec<String> = qml
        .iter()
        .chain(models.iter())
        .filter(|u| !u.large)
        .filter(|u| !u.name.ends_with("-symbolic"))
        .filter(|u| !(u.shows_state && STATUS_ICONS.contains(&u.name.as_str())))
        .map(|u| format!("{}: {}", u.place, u.name))
        .collect();
    assert!(
        not_symbolic.is_empty(),
        "(a) small action or decoration icons without -symbolic: {not_symbolic:#?}"
    );
}

fn objects(lines: &[&str]) -> Vec<(usize, String, Vec<String>)> {
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| opens_object(l))
        .map(|(i, l)| (i, type_name(l), own_lines(&block(lines, i))))
        .collect()
}

fn asks_for_secret(own: &[String]) -> bool {
    own.iter().any(|l| {
        let t = l.trim_start();
        let named = t.starts_with("Kirigami.FormData.label:") || t.starts_with("Accessible.name:");
        let lower = t.to_lowercase();
        named
            && ["password", "secret", "passphrase", "token"]
                .iter()
                .any(|word| lower.contains(word))
    })
}

/// AC-M6-40-6 (d): every field for a secret is a `Kirigami.PasswordField`; no other field hides
/// its text with `TextInput.Password`.
#[test]
fn ac_m6_40_6_d_password_fields() {
    let mut masked_field_count = 0;
    let mut hidden_elsewhere = Vec::new();
    let mut plain_fields_for_hidden_text = Vec::new();
    for (file, src) in qml_files() {
        let lines: Vec<&str> = src.lines().collect();
        for (at, ty, own) in objects(&lines) {
            let place = format!("{file}:{}", at + 1);
            if ty == "Kirigami.PasswordField" {
                masked_field_count += 1;
                continue;
            }
            if own.iter().any(|l| l.contains("TextInput.Password")) {
                hidden_elsewhere.push(format!("{place}: {ty}"));
            }
            if ty.ends_with("TextField") && asks_for_secret(&own) {
                plain_fields_for_hidden_text.push(format!("{place}: {ty}"));
            }
        }
    }
    assert!(
        masked_field_count >= 7,
        "(d) only {masked_field_count} Kirigami.PasswordField in the QML"
    );
    assert!(
        hidden_elsewhere.is_empty(),
        "(d) fields that hide their text without being a Kirigami.PasswordField: {hidden_elsewhere:#?}"
    );
    assert!(
        plain_fields_for_hidden_text.is_empty(),
        "(d) text fields for a password or secret key that are no Kirigami.PasswordField: {plain_fields_for_hidden_text:#?}"
    );
}
