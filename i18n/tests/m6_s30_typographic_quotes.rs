// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! English texts quote names with the typographic ‘…’, never with ASCII apostrophes.

use kestic_test_support::po::catalog;
use kestic_test_support::workspace::workspace_root;

/// The spans of `text` quoted with ASCII apostrophes: an apostrophe that does not follow a letter
/// or digit opens, the next apostrophe that is not followed by a letter or digit closes. An
/// apostrophe inside a word («server's») opens nothing.
fn ascii_quoted(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let opens = chars[i] == '\''
            && (i == 0 || !chars[i - 1].is_alphanumeric())
            && chars.get(i + 1).is_some_and(|c| !c.is_whitespace());
        if opens {
            let close = (i + 1..chars.len()).find(|&j| {
                chars[j] == '\''
                    && (chars.get(j + 1).is_none_or(|c| !c.is_alphanumeric())
                        || (chars.get(j + 1) == Some(&'s')
                            && chars.get(j + 2).is_none_or(|c| !c.is_alphanumeric())))
            });
            if let Some(j) = close {
                found.push(chars[i..=j].iter().collect());
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    found
}

/// AC-M6-30-3 (a): no English text (msgid or plural of `po/de/kestic.po`, which the i18n check
/// keeps equal to the texts in the sources) quotes a name with ASCII apostrophes.
#[test]
fn ac_m6_30_3_english_texts_quote_typographically() {
    // The search finds what it forbids and leaves apostrophes inside words alone.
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
    assert!(ascii_quoted("Compare the server's key with restic's releases.").is_empty());
    assert!(ascii_quoted("needs the program ‘rclone’").is_empty());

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
}
