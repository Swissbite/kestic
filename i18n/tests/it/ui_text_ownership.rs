// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! UI text ownership and catalog routing (`docs/spec/dbus-api.md` §Texts and Translations):
//! - QML and Rust pass visible texts only through the translation catalog.
//! - Every `msgid` has a single owner file; QML text codes match `gui/src/ui_texts.rs`.

use kestic_test_support::source_texts::{literal_at, msgid_literals, production_source};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// No raw UI texts
// ---------------------------------------------------------------------------

fn files(dir: &str, ext: &str) -> Vec<PathBuf> {
    files_with_ext(&workspace_root().join(dir), ext)
}

/// A string literal and whether it is an argument of a translating call.
struct Literal {
    text: String,
    translated: bool,
    /// Compared with `===`/`!==`/`==` (a code, not a text).
    compared: bool,
}

const TRANSLATING_CALLS: &[&str] = &[
    "i18n",
    "i18nc",
    "i18np",
    "label",
    "labelArgs",
    "recoveryActionLabel",
];

/// String literals of a single-line expression with their call context.
fn literals(expr: &str) -> Vec<Literal> {
    let chars: Vec<char> = expr.chars().collect();
    let mut out = Vec::new();
    let mut calls: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '(' => {
                let name: String = chars[..i]
                    .iter()
                    .rev()
                    .take_while(|c| c.is_alphanumeric() || **c == '_')
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                calls.push(name);
            }
            ')' => {
                calls.pop();
            }
            '"' => {
                let before: String = chars[..i].iter().collect();
                let compared = before.trim_end().ends_with("==");
                let mut text = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    if i < chars.len() {
                        text.push(chars[i]);
                    }
                    i += 1;
                }
                let translated = calls
                    .iter()
                    .any(|c| TRANSLATING_CALLS.contains(&c.as_str()));
                out.push(Literal {
                    text,
                    translated,
                    compared,
                });
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Text with a word of at least two letters (paths, URLs and patterns aside).
fn has_words(text: &str) -> bool {
    text.split(|c: char| !c.is_alphabetic())
        .any(|w| w.chars().count() >= 2)
}

/// Sample values in placeholders (paths, URLs, patterns), not sentences.
fn is_sample_value(text: &str) -> bool {
    !text.contains(' ') && (text.contains('/') || text.starts_with('.') || text.starts_with('*'))
}

/// QML properties that show text.
const UI_PROPERTIES: &[&str] = &[
    "text",
    "title",
    "placeholderText",
    "tooltip",
    "subtitle",
    "description",
    "explanation",
    "label",
    "Accessible.name",
    "Accessible.description",
    "Kirigami.FormData.label",
    "Controls.ToolTip.text",
    "ToolTip.text",
    "displayText",
];

#[test]
fn qml_shows_texts_only_through_the_catalog() {
    let mut raw = Vec::new();
    let qml = files("gui/src", "qml");
    assert!(qml.len() > 20, "expected the QML pages");
    for file in qml {
        let src = fs::read_to_string(&file).expect("read qml");
        for (n, line) in src.lines().enumerate() {
            let trimmed = line.trim_start();
            let Some(prop) = UI_PROPERTIES
                .iter()
                .find(|p| trimmed.starts_with(&format!("{p}:")))
            else {
                continue;
            };
            let expr = &trimmed[prop.len() + 1..];
            for lit in literals(expr) {
                let allowed = lit.translated
                    || lit.compared
                    || !has_words(&lit.text)
                    || (*prop == "placeholderText" && is_sample_value(&lit.text))
                    || (*prop == "title" && lit.text == "Kestic");
                if !allowed {
                    raw.push(format!("{}:{}: {}", file.display(), n + 1, lit.text));
                }
            }
        }
    }
    assert!(raw.is_empty(), "QML texts without i18n: {raw:#?}");
}

/// Calls and fields whose text reaches the user (tray, notifications, window, system).
const RUST_SINKS: &[&str] = &[
    "send_event_notification(",
    "send_configured_notification(",
    ".send_event(",
    ".send_configured(",
    "acquire_default(",
    "PortalInhibitGuard::acquire(",
    "JobViewHandle::request(",
    "JobViewHandle::request_with_destination(",
    "set_last_action_error(",
    "passive_notification(",
    "label: ",
    "tooltip_description: ",
    "status_line: ",
    "info_message: ",
];

/// Arguments of a call sink up to its closing parenthesis, or the value of a field sink up to
/// the next comma or line end.
fn sink_region(rest: &str, is_call: bool) -> &str {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return &rest[..i],
            ')' | ']' | '}' => depth -= 1,
            ',' | '\n' if depth == 0 && !is_call => return &rest[..i],
            _ => {}
        }
    }
    rest
}

#[test]
fn rust_passes_no_raw_sentence_to_the_user() {
    let mut raw = Vec::new();
    let mut sources = files("daemon/src", "rs");
    sources.extend(files("gui/src", "rs"));
    for file in sources {
        let path = file.to_string_lossy();
        if path.ends_with("_tests.rs") || path.ends_with("/tests.rs") {
            continue;
        }
        let src = fs::read_to_string(&file).expect("read rs");
        // Unit tests at the end of a file are not product code.
        let src = src.split("#[cfg(test)]").next().unwrap_or("");
        for sink in RUST_SINKS {
            for (at, _) in src.match_indices(sink) {
                let rest = &src[at + sink.len()..];
                let args = sink_region(rest, sink.ends_with('(')).replace('\n', " ");
                for lit in literals(&args) {
                    let allowed =
                        lit.translated || !has_words(&lit.text) || !lit.text.contains(' ');
                    if !allowed {
                        raw.push(format!("{}: {sink}{}", file.display(), lit.text));
                    }
                }
            }
        }
    }
    assert!(raw.is_empty(), "raw sentences shown to the user: {raw:#?}");
}

#[test]
fn literal_scanner_sees_translation_context() {
    let lits = literals(r#"x ? i18n("Save") : "Raw text""#);
    assert_eq!(lits.len(), 2);
    assert!(lits[0].translated);
    assert!(!lits[1].translated);
    let cmp = literals(r#"card.errorAction === "update_stored_password""#);
    assert!(cmp[0].compared);
}

// ---------------------------------------------------------------------------
// Single-owner text discipline
// ---------------------------------------------------------------------------

fn relative(file: &Path) -> String {
    let root = workspace_root();
    file.strip_prefix(&root)
        .unwrap_or(file)
        .display()
        .to_string()
}

/// Production files below `dirs` (unit-test files `tests.rs` and `*_tests.rs` left out).
fn production_files(dirs: &[(&str, &str)]) -> Vec<PathBuf> {
    let root = workspace_root();
    let mut files = Vec::new();
    for (dir, ext) in dirs {
        files.extend(files_with_ext(&root.join(dir), ext));
    }
    files.retain(|f| {
        let path = f.to_string_lossy();
        !path.ends_with("_tests.rs") && !path.ends_with("/tests.rs")
    });
    files.sort();
    files.dedup();
    files
}

/// msgid → production files that write it as a literal of a translating call.
fn literals_in(dirs: &[(&str, &str)]) -> BTreeMap<String, BTreeSet<String>> {
    let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in production_files(dirs) {
        for lit in msgid_literals(&production_source(&file)) {
            map.entry(lit).or_default().insert(relative(&file));
        }
    }
    map
}

const ALL_SOURCES: &[(&str, &str)] = &[
    ("daemon/src", "rs"),
    ("gui/src", "rs"),
    ("gui/src", "qml"),
    ("i18n/src", "rs"),
];

fn shared_msgids() -> BTreeSet<String> {
    let root = workspace_root();
    let mut files = vec![root.join("i18n/src/messages.rs")];
    for entry in fs::read_dir(root.join("i18n/src/messages")).expect("read i18n/src/messages") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            files.push(path);
        }
    }
    assert!(
        files.len() >= 7,
        "expected messages.rs plus >= 6 submodules, got {}",
        files.len()
    );
    files
        .iter()
        .flat_map(|f| msgid_literals(&fs::read_to_string(f).expect("read messages source")))
        .collect()
}

/// A text of `kestic-i18n` is never repeated as an `i18n("…")` literal in daemon or GUI.
#[test]
fn shared_texts_are_not_repeated_as_literals() {
    let shared = shared_msgids();
    assert!(
        shared.len() > 50,
        "expected the shared msgids, got {}",
        shared.len()
    );
    let literals = literals_in(&[("daemon/src", "rs"), ("gui/src", "rs"), ("gui/src", "qml")]);
    assert!(
        literals.len() > 100,
        "expected the UI literals, got {}",
        literals.len()
    );
    let repeated: Vec<_> = literals
        .iter()
        .filter(|(msgid, _)| shared.contains(*msgid))
        .collect();
    assert!(
        repeated.is_empty(),
        "use the kestic-i18n function instead of these literals: {repeated:#?}"
    );
}

/// A text that daemon and GUI both need lives in `kestic-i18n`, not as a literal on both sides.
#[test]
fn texts_used_by_daemon_and_gui_live_in_the_shared_crate() {
    let daemon = literals_in(&[("daemon/src", "rs")]);
    let gui = literals_in(&[("gui/src", "rs"), ("gui/src", "qml")]);
    assert!(!daemon.is_empty(), "expected daemon literals");
    assert!(!gui.is_empty(), "expected GUI literals");
    let both: Vec<_> = daemon
        .keys()
        .filter(|msgid| gui.contains_key(*msgid))
        .collect();
    assert!(
        both.is_empty(),
        "move these texts to kestic-i18n (daemon and GUI both use them): {both:#?}"
    );
}

/// No msgid is written in more than one production file (daemon, GUI incl. QML, `kestic-i18n`).
#[test]
fn no_text_is_written_in_more_than_one_file() {
    let literals = literals_in(ALL_SOURCES);
    assert!(
        literals.len() > 500,
        "expected all texts, got {}",
        literals.len()
    );
    let repeated: Vec<_> = literals
        .iter()
        .filter(|(_, files)| files.len() > 1)
        .collect();
    assert!(
        repeated.is_empty(),
        "write each text once (shared GUI texts: gui/src/ui_texts.rs): {repeated:#?}"
    );
}

/// Codes of `gui/src/ui_texts.rs` (`Variant = "code" => i18n_noop("…")`) and their variants.
fn gui_text_codes() -> BTreeMap<String, String> {
    let src = fs::read_to_string(workspace_root().join("gui/src/ui_texts.rs"))
        .expect("read gui/src/ui_texts.rs");
    src.lines()
        .filter_map(|line| {
            let (variant, rest) = line.trim().split_once(" = \"")?;
            let (code, _) = rest.split_once("\" => i18n_noop(")?;
            Some((code.to_string(), variant.to_string()))
        })
        .collect()
}

/// Codes passed to `Texts.label(…)` / `Texts.labelArgs(…)` in a QML source.
fn qml_text_codes(src: &str) -> Vec<String> {
    let mut codes = Vec::new();
    for pattern in ["Texts.label(\"", "Texts.labelArgs(\""] {
        let mut from = 0;
        while let Some(pos) = src[from..].find(pattern) {
            let start = from + pos + pattern.len();
            from = start;
            codes.extend(literal_at(src, start));
        }
    }
    codes
}

/// Every code that QML asks for exists (a GUI text or a label shared with the tray), and every
/// GUI text is used.
#[test]
fn every_text_code_exists_and_is_used() {
    let gui_texts = gui_text_codes();
    assert!(
        gui_texts.len() > 50,
        "expected the GUI texts, got {}",
        gui_texts.len()
    );
    let labels: BTreeSet<String> = kestic_i18n::messages::Label::ALL
        .iter()
        .map(|l| l.as_str().to_string())
        .collect();
    let mut used = BTreeSet::new();
    let mut unknown = Vec::new();
    for file in production_files(&[("gui/src", "qml")]) {
        for code in qml_text_codes(&production_source(&file)) {
            if !gui_texts.contains_key(&code) && !labels.contains(&code) {
                unknown.push(format!("{}: {code}", relative(&file)));
            }
            used.insert(code);
        }
    }
    assert!(unknown.is_empty(), "unknown text codes: {unknown:#?}");
    let rust: String = production_files(&[("gui/src", "rs")])
        .iter()
        .map(|f| production_source(f))
        .collect();
    let unused: Vec<_> = gui_texts
        .iter()
        .filter(|(code, variant)| {
            !used.contains(*code) && !rust.contains(&format!("GuiText::{variant}"))
        })
        .collect();
    assert!(unused.is_empty(), "unused GUI texts: {unused:#?}");
}

/// The scanner finds the msgid of every translating call, also after a context.
#[test]
fn scanner_finds_msgids_of_all_translating_calls() {
    let src = r#"i18n("A") i18nc("ctx", "B") i18np("C", "Cs", n) ki18n("D") i18n_noop("E \"q\"") xi18n("F")"#;
    let found: BTreeSet<String> = msgid_literals(src).into_iter().collect();
    let expected: BTreeSet<String> = ["A", "B", "C", "D", "E \"q\""]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(found, expected);
    assert_eq!(
        qml_text_codes(r#"Texts.label("close") Texts.labelArgs("two_parts", [a, b])"#),
        vec!["close", "two_parts"]
    );
}
