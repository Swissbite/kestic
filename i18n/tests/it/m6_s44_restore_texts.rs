// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! The texts of the restore area call the folder that files are restored into a folder, never
//! «Ziel» or «Zielordner»: the glossary gives «Ziel» to the destination of a backup. Reads the
//! restore sources and the German catalog only.

use kestic_test_support::po::{PoEntry, catalog};
use kestic_test_support::source_texts::{msgid_literals, production_source};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// German texts of the restore area that say «Ziel» and mean the destination of a backup.
const DESTINATION_TEXTS: &[&str] = &[
    "Restoring to %1 would write into the repository of a destination",
    "Check destinations for other snapshots",
];

/// The production files of the restore area: its pages, models, back end and daemon services.
/// Their shared texts (`kestic-i18n`, `gui/src/ui_texts.rs`) are added by [`restore_msgids`].
fn restore_files() -> Vec<PathBuf> {
    let root = workspace_root();
    let mut files: Vec<PathBuf> = files_with_ext(&root.join("gui/src"), "qml")
        .into_iter()
        .chain(files_with_ext(&root.join("gui/src"), "rs"))
        .chain(files_with_ext(&root.join("daemon/src"), "rs"))
        .filter(|f| {
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let in_restore_area = f.parent().is_some_and(|dir| dir.ends_with("restore"));
            let unit_tests = name == "tests.rs" || name.ends_with("_tests.rs");
            (name.to_lowercase().starts_with("restore") || in_restore_area) && !unit_tests
        })
        .collect();
    files.sort();
    files.dedup();
    files
}

/// The restore texts of `kestic-i18n`: the messages of a restore's outcomes, notes, target
/// checks and result, plus recovery kit texts.
fn shared_restore_source() -> String {
    let src = fs::read_to_string(workspace_root().join("i18n/src/messages/restore_and_kit.rs"))
        .expect("read i18n/src/messages/restore_and_kit.rs");
    for expected in [
        "impl RestoreOutcome {",
        "impl RestoreNoteCode {",
        "impl RestoreTargetCode {",
        "fn restored_message()",
        "fn nothing_restored_message()",
        "const KIT_TITLE",
    ] {
        assert!(
            src.contains(expected),
            "restore_and_kit.rs missing `{expected}`"
        );
    }
    src
}

/// The text codes and `GuiText` names `src` uses (`Texts.label("code")`,
/// `Texts.labelArgs("code", …)`, `GuiText::Name`).
fn gui_text_keys(src: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for pattern in ["Texts.label(\"", "Texts.labelArgs(\"", "GuiText::"] {
        for (at, _) in src.match_indices(pattern) {
            let rest = &src[at + pattern.len()..];
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            keys.insert(rest[..end].to_string());
        }
    }
    keys
}

/// The msgids of the GUI's shared texts (`gui/src/ui_texts.rs`, lines
/// `Name = "code" => i18n_noop("…")`) whose name or code is in `keys`.
fn gui_texts(keys: &BTreeSet<String>) -> Vec<String> {
    let src = fs::read_to_string(workspace_root().join("gui/src/ui_texts.rs"))
        .expect("read gui/src/ui_texts.rs");
    src.lines()
        .filter_map(|line| {
            let (head, text) = line.trim().split_once(" => ")?;
            let (name, code) = head.split_once(" = ")?;
            let code = code.trim_matches('"');
            (keys.contains(name) || keys.contains(code)).then(|| msgid_literals(text))
        })
        .flatten()
        .collect()
}

fn restore_msgids() -> BTreeSet<String> {
    let sources: Vec<String> = restore_files()
        .iter()
        .map(|f| production_source(f))
        .collect();
    let mut msgids: BTreeSet<String> = sources.iter().flat_map(|s| msgid_literals(s)).collect();
    msgids.extend(msgid_literals(&shared_restore_source()));
    let keys: BTreeSet<String> = sources.iter().flat_map(|s| gui_text_keys(s)).collect();
    msgids.extend(gui_texts(&keys));
    msgids
}

fn says_ziel(german: &str) -> bool {
    german
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .any(|word| {
            word.starts_with("ziel")
                || ["ziel", "ziels", "ziele", "zielen"]
                    .iter()
                    .any(|end| word.ends_with(end))
        })
}

fn german_of<'a>(entries: &'a [PoEntry], msgid: &str) -> Option<&'a PoEntry> {
    entries.iter().find(|e| e.msgid() == msgid)
}

/// AC-M6-44-3 (a): no German text of the restore area calls the folder «Ziel» or
/// «Zielordner»; only the listed texts say «Ziel», and they mean the backup's destination.
#[test]
fn ac_m6_44_3_a_restore_texts_never_call_the_folder_ziel() {
    let files = restore_files();
    assert!(
        files.len() >= 10,
        "expected the restore pages, models and services, got {files:#?}"
    );
    let msgids = restore_msgids();
    assert!(
        msgids.len() > 80,
        "expected the restore texts, got {}",
        msgids.len()
    );
    let entries = catalog(&workspace_root());
    let found: Vec<String> = msgids
        .iter()
        .filter(|m| !DESTINATION_TEXTS.contains(&m.as_str()))
        .filter_map(|m| german_of(&entries, m))
        .flat_map(|e| e.german().iter().filter(|g| says_ziel(g)).cloned())
        .collect();
    assert!(
        found.is_empty(),
        "the restore folder is «Ordner», never «Ziel»: {found:#?}"
    );
}

/// AC-M6-44-3 (b): «Ziel» stays allowed for the backup's destination: each listed text is a
/// restore text and its German still says «Ziel».
#[test]
fn ac_m6_44_3_b_ziel_stays_for_the_destination() {
    let msgids = restore_msgids();
    let entries = catalog(&workspace_root());
    for msgid in DESTINATION_TEXTS {
        assert!(
            msgids.contains(*msgid),
            "(b) {msgid:?} is a text of the restore area"
        );
        let entry = german_of(&entries, msgid)
            .unwrap_or_else(|| panic!("(b) {msgid:?} has a German translation"));
        assert!(
            entry.german().iter().all(|g| says_ziel(g)),
            "(b) the German of {msgid:?} names the destination «Ziel»: {:?}",
            entry.german()
        );
    }
}

/// The check finds «Ziel», «Zielordner» and compounds ending in «ziel» and lets other words,
/// such as «spezielle», through.
#[test]
fn ziel_check_finds_planted_words() {
    assert!(says_ziel("Zielordner wählen"));
    assert!(says_ziel("Vorhandene Ordner am Ziel"));
    assert!(says_ziel("Den Wiederherstellungsziel-Ordner wählen"));
    assert!(!says_ziel("Ordner wählen"));
    assert!(!says_ziel("an diesem Ort"));
    assert!(!says_ziel("spezielle Dateien"));
}
