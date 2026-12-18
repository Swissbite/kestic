// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! English texts use typographic quotation marks (‘…’ / “…”) and apostrophes (’), never
//! guillemets (‹› / «») or ASCII quotes/apostrophes outside code or path tokens.

use kestic_test_support::po::catalog;
use kestic_test_support::source_texts::ascii_quoted;
use kestic_test_support::workspace::workspace_root;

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
