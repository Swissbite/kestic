// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Copy style, terminology, and simple-language rules over `po/de/kestic.po`:
//! - M6-S30 / M9-216: typographic quotes in English and German catalogs
//! - M6-S44: restore texts reserve «Ziel» for backup destinations, never restore target folders
//! - Simple language: short sentences, no jargon, and catalog review list generation

use crate::common;

use common::language;
use kestic_test_support::po::{PoEntry, catalog};
use kestic_test_support::source_texts::{ascii_quoted, msgid_literals, production_source};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// M6-S30 / M9-216: Typographic quotes
// ---------------------------------------------------------------------------

/// Returns whether a whitespace-delimited token looks like a shell command, file path, or CLI flag
/// where a literal ASCII apostrophe or quote may appear.
fn is_code_or_path_token(token: &str) -> bool {
    token.starts_with('/')
        || token.starts_with("./")
        || token.starts_with("~/")
        || token.starts_with("--")
        || token.contains("://")
}

/// Non-typographic quote or apostrophe findings in an English catalog string (`AC-M6-40-8`).
///
/// Allows `' › '` (the UI breadcrumb separator) and ASCII apostrophes inside explicit code/path
/// tokens, while rejecting `‹`, standalone `›`, `«`, `»`, ASCII `"`, and any other ASCII `'`.
fn non_typographic_findings(text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for ch in ['‹', '«', '»', '"'] {
        if text.contains(ch) {
            findings.push(format!("forbidden quote character {ch:?}"));
        }
    }
    // Check `›` after stripping the breadcrumb separator ` › `.
    let without_breadcrumb = text.replace(" › ", " ");
    if without_breadcrumb.contains('›') {
        findings.push("forbidden quote character '›' outside breadcrumb".to_string());
    }
    for token in text.split_whitespace() {
        if !is_code_or_path_token(token) && token.contains('\'') {
            findings.push(format!("ASCII apostrophe/quote in token {token:?}"));
        }
    }
    findings
}

/// AC-M6-30-3 (a) and AC-M6-40-8: no English text (msgid or plural of `po/de/kestic.po`, which the
/// i18n check keeps equal to the texts in the sources) uses ASCII quotes/apostrophes or guillemets
/// instead of typographic quotation marks and apostrophes.
#[test]
fn ac_m6_30_3_english_texts_quote_typographically() {
    // The search finds what it forbids and leaves typographic quotes/apostrophes and breadcrumbs alone.
    assert_eq!(
        ascii_quoted("This destination needs the program 'rclone'."),
        ["'rclone'"]
    );
    assert_eq!(ascii_quoted("'%1': %2"), ["'%1'"]);
    assert_eq!(
        ascii_quoted("Install it with 'sudo apt install %1' and test again."),
        ["'sudo apt install %1'"]
    );
    assert_eq!(ascii_quoted("only '.', '_' and '-'"), ["'.'", "'_'", "'-'"]);
    assert_eq!(ascii_quoted("The 'NAS's path"), ["'NAS'"]);
    assert!(
        !non_typographic_findings("Compare the server's key with restic's releases.").is_empty()
    );
    assert!(!non_typographic_findings("Search for ‹%1›").is_empty());
    assert!(!non_typographic_findings("After «Close», do this.").is_empty());
    assert!(!non_typographic_findings("Say \"hello\"").is_empty());
    assert!(
        non_typographic_findings("Compare the server’s key with restic’s releases.").is_empty()
    );
    assert!(non_typographic_findings("needs the program ‘rclone’").is_empty());
    assert!(non_typographic_findings("searchable under ‘Restore › Orphaned’.").is_empty());
    assert!(non_typographic_findings("After “Close”, do this.").is_empty());

    let entries = catalog(&workspace_root());
    assert!(
        entries.len() > 500,
        "expected the full catalog, got {}",
        entries.len()
    );
    let quoted: Vec<(String, Vec<String>)> = entries
        .iter()
        .flat_map(|e| e.english().iter())
        .map(|text| (text.clone(), ascii_quoted(text)))
        .filter(|(_, spans)| !spans.is_empty())
        .collect();
    // (a)
    assert!(
        quoted.is_empty(),
        "English texts with ASCII quotes instead of ‘…’: {quoted:#?}"
    );

    let ac_40_8_violations: Vec<(String, Vec<String>)> = entries
        .iter()
        .flat_map(|e| e.english().iter())
        .map(|text| (text.clone(), non_typographic_findings(text)))
        .filter(|(_, issues)| !issues.is_empty())
        .collect();
    assert!(
        ac_40_8_violations.is_empty(),
        "AC-M6-40-8: English texts with non-typographic quotes or apostrophes: {ac_40_8_violations:#?}"
    );
}

/// Non-typographic quote or apostrophe findings in a German catalog string (`AC-M9-216-1`).
///
/// Allows `' › '` (the UI breadcrumb separator) and ASCII apostrophes inside explicit code/path
/// tokens, while rejecting Swiss guillemets (`«`, `»`, `‹`, standalone `›`), English curly quotes
/// (`”`, `‘`), unpaired German `„`/`“`, ASCII `"`, and any other ASCII `'`.
fn non_german_typographic_findings(text: &str) -> Vec<String> {
    let mut findings = non_typographic_findings(text);
    for ch in ['”', '‘'] {
        if text.contains(ch) {
            findings.push(format!("English quote character {ch:?} in German text"));
        }
    }
    let mut depth: i32 = 0;
    for ch in text.chars() {
        match ch {
            '„' => depth += 1,
            '“' => {
                depth -= 1;
                if depth < 0 {
                    findings.push("unbalanced German quotes „…“".to_string());
                    break;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        findings.push("unbalanced German quotes „…“".to_string());
    }
    findings
}

/// AC-M9-216-1 (a): `po/de/kestic.po` uses German typographic quotes `„…“`, never Swiss guillemets
/// (`«…»`, `‹…›`), English curly quotes (`”`, `‘`), or ASCII quotes/apostrophes outside code or
/// path tokens.
#[test]
fn ac_m9_216_1_german_catalog_uses_german_typographic_quotes() {
    assert!(!non_german_typographic_findings("Nach «Schließen»").is_empty());
    assert!(!non_german_typographic_findings("Suche nach ‹%1›").is_empty());
    assert!(!non_german_typographic_findings("Sag \"hallo\"").is_empty());
    assert!(!non_german_typographic_findings("Nach „Test”").is_empty());
    assert!(!non_german_typographic_findings("Nach ‘Test’").is_empty());
    assert!(!non_german_typographic_findings("Nach “Test”").is_empty());
    assert!(!non_german_typographic_findings("Nach “Test„").is_empty());
    assert!(non_german_typographic_findings("Nach „Schließen“").is_empty());
    assert!(
        non_german_typographic_findings("unter „Snapshots › Verwaist“ durchsuchbar.").is_empty()
    );

    let entries = catalog(&workspace_root());
    assert!(
        entries.len() > 500,
        "expected the full catalog, got {}",
        entries.len()
    );
    let violations: Vec<(String, Vec<String>)> = entries
        .iter()
        .flat_map(|e| e.german().iter())
        .map(|text| (text.clone(), non_german_typographic_findings(text)))
        .filter(|(_, issues)| !issues.is_empty())
        .collect();
    assert!(
        violations.is_empty(),
        "AC-M9-216-1 (a): po/de/kestic.po has non-German or non-typographic quotes: {violations:#?}"
    );
    let has_german_quotes = entries
        .iter()
        .flat_map(|e| e.german().iter())
        .any(|text| text.contains('„') && text.contains('“'));
    assert!(
        has_german_quotes,
        "AC-M9-216-1 (a): expected German „…“ quotes in po/de/kestic.po"
    );
}

// ---------------------------------------------------------------------------
// M6-S44: Restore terminology
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Simple language and review list
// ---------------------------------------------------------------------------

#[test]
fn every_text_has_short_sentences() {
    let entries = catalog(&workspace_root());
    assert!(
        entries.len() > 500,
        "expected the full catalog, got {}",
        entries.len()
    );
    let long: Vec<String> = entries
        .iter()
        .flat_map(|e| e.texts.iter())
        .flat_map(|t| language::long_sentences(t))
        .collect();
    assert!(
        long.is_empty(),
        "sentences longer than {} words: {long:#?}",
        language::MAX_WORDS_PER_SENTENCE
    );
}

#[test]
fn no_text_uses_technical_words() {
    let found: Vec<String> = catalog(&workspace_root())
        .iter()
        .flat_map(|e| e.texts.iter())
        .flat_map(|t| {
            language::jargon(t)
                .into_iter()
                .map(move |w| format!("{w}: {t}"))
        })
        .collect();
    assert!(
        found.is_empty(),
        "technical words in user texts: {found:#?}"
    );
}

/// The checks see a planted long sentence and a planted technical word.
#[test]
fn checks_find_planted_problems() {
    let long = (0..21).map(|_| "word").collect::<Vec<_>>().join(" ");
    assert_eq!(language::long_sentences(&long).len(), 1);
    assert_eq!(
        language::jargon("restic failed with stderr output"),
        vec!["stderr"]
    );
    // AC-M7-528-5 (a): forbidden glossary terms and "stored password" are caught, while the
    // narrow case-folding allowlist passes.
    for (text, expected_word) in [
        ("Neues Profil anlegen", "profil"),
        ("Create a new profile", "profile"),
        ("Manage backup profiles", "profiles"),
        ("Backup job failed", "job"),
        ("Scheduled jobs paused", "jobs"),
        ("Ignore hidden files", "ignore"),
        ("Advanced mode enabled", "advanced"),
        ("Update stored password", "stored password"),
    ] {
        assert!(
            language::jargon(text).contains(&expected_word),
            "AC-M7-528-5 (a): expected '{expected_word}' to be flagged in {text:?}"
        );
    }
    assert!(
        language::jargon("Ignore upper/lower case (--iexclude)").is_empty(),
        "AC-M7-528-5 (a): case-folding label with flag must remain allowed"
    );
    assert!(
        language::jargon("Ignore upper and lower case").is_empty(),
        "AC-M7-528-5 (a): case-folding label must remain allowed"
    );
}

/// Review list of every catalog text (English, German), rebuilt on each run.
#[test]
fn writes_the_review_list_of_all_texts() {
    let entries = catalog(&workspace_root());
    let mut md =
        String::from("# Kestic texts (English / German)\n\n| English | German |\n| --- | --- |\n");
    for e in &entries {
        let cell = |v: &[String]| v.join(" / ").replace('\n', "<br>").replace('|', "\\|");
        writeln!(md, "| {} | {} |", cell(e.english()), cell(e.german())).expect("write row");
    }
    let dir = workspace_root().join("target/smoke-artifacts");
    fs::create_dir_all(&dir).expect("mkdir smoke-artifacts");
    fs::write(dir.join("texts-en-de.md"), md).expect("write review list");
    assert!(entries.iter().all(|e| !e.msgid().is_empty()));
    assert!(entries.iter().all(|e| !e.german().is_empty()));
}
