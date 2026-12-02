// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! AC-M6-40-3 (b) over every QML file: the English headings (`Kirigami.Heading`) and section
//! titles (`Kirigami.FormData.label` of an `isSection` item) are in Title Case and end without a
//! colon. Headings that ask a question stay in sentence case.

use kestic_test_support::workspace::workspace_root;
use std::collections::BTreeMap;
use std::fs;

/// The QML files of the GUI with their names.
fn qml_files() -> Vec<(String, String)> {
    let root = workspace_root().join("gui/src/qml");
    let mut out: Vec<(String, String)> = fs::read_dir(&root)
        .expect("read gui/src/qml")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "qml"))
        .map(|p| {
            (
                p.file_name().expect("name").to_string_lossy().into_owned(),
                fs::read_to_string(&p).expect("read qml"),
            )
        })
        .collect();
    out.sort();
    out
}

/// The msgids of `Texts.label(code)`, from `gui/src/ui_texts.rs`.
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

/// The string literals that follow `call(` in `text`, e.g. every `i18n("…")`.
fn literals_after(text: &str, call: &str) -> Vec<String> {
    text.match_indices(call)
        .filter_map(|(at, _)| {
            let rest = &text[at + call.len()..];
            rest.split('"').next().map(str::to_string)
        })
        .collect()
}

/// The texts of a property value: `i18n("…")`, `i18nc("ctx", "…")` and `Texts.label("…")`.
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

/// The lines of the QML block that opens on line `start`.
fn block(lines: &[&str], start: usize) -> Vec<String> {
    let (mut opened, mut closed) = (0usize, 0usize);
    let mut out = Vec::new();
    for line in &lines[start..] {
        opened += line.matches('{').count();
        closed += line.matches('}').count();
        out.push((*line).to_string());
        if closed >= opened {
            break;
        }
    }
    out
}

/// The value of property `name` in `block`, with its continuation lines (until the next
/// property or the end of the block).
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

/// Every heading and section title of the GUI as (file, text).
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
                // Only the item's own properties: those one level below its opening line.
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

/// The lines of `block` at its own depth (without nested items).
fn own_lines(block: &[String]) -> Vec<String> {
    let (mut opened, mut closed) = (0usize, 0usize);
    let mut out = Vec::new();
    for line in block {
        if opened == closed + 1 {
            out.push(line.clone());
        }
        opened += line.matches('{').count();
        closed += line.matches('}').count();
    }
    out
}

/// Words that Title Case keeps in lower case inside a title.
const MINOR: &[&str] = &[
    "a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at", "by", "in", "of",
    "off", "on", "per", "to", "via", "with", "from",
];

/// Words that keep their spelling: the product name and restic commands named in parentheses.
const VERBATIM: &[&str] = &["restic", "(prune)", "(check)", "(forget)"];

/// The words of `title` that break Title Case.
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

/// The Title Case rule itself: minor words inside, capitals elsewhere.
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
