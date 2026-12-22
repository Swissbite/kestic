// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! AC-M6-40-4 (b) over every QML file: the buttons of a message stand in its `actions`, not as
//! a button next to it.

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;

/// Buttons after a message that are not its buttons, by the end of their object name:
/// «Check Again» below the drive rows (`DrivesCheckAgainButton`, `RemovableMediaRefreshButton`)
/// shows only while the message without a drive is hidden, and «Add as New Destination…» stays
/// below the result of the connection test, where its long label leaves the message's text room.
const EXEMPT: &[&str] = &[
    "DrivesCheckAgainButton\"",
    "RemovableMediaRefreshButton\"",
    "AddAsNewButton\"",
];

fn is_inline_message_open(line: &str) -> bool {
    matches!(line.trim(), "Kirigami.InlineMessage {" | "LiteralMessage {")
}

/// The buttons that directly follow a `Kirigami.InlineMessage` or `LiteralMessage` in the same
/// parent, as «file:line».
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
            if !EXEMPT.iter().any(|e| name.ends_with(e)) {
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
    for path in files_with_ext(&workspace_root().join("gui/src"), "qml") {
        let src = fs::read_to_string(&path).expect("read qml");
        let name = path
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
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

/// The scan itself: a button after a message is found, an action inside it is not.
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
