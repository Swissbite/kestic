// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The msgids that source files pass to the translating calls (`i18n("…")` and its kin), read
//! from the source text, for tests that check the texts of a part of the app.

use std::fs;
use std::path::Path;

/// String literal starting at byte `start` (just after the opening quote), unescaped.
pub fn literal_at(src: &str, start: usize) -> Option<String> {
    let mut out = String::new();
    let mut chars = src[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            other => out.push(other),
        }
    }
    None
}

/// Translating calls and the position of their msgid among the string arguments
/// (`i18nc` and `i18ncp` start with a context).
const TRANSLATING_CALLS: &[(&str, usize)] = &[
    ("i18n", 0),
    ("i18np", 0),
    ("i18nc", 1),
    ("i18ncp", 1),
    ("ki18n", 0),
    ("i18n_noop", 0),
    ("i18np_noop", 0),
];

/// The `index`-th string argument of the call whose arguments start at `src[from..]`, if the
/// arguments up to it are string literals.
fn string_argument(src: &str, from: usize, index: usize) -> Option<String> {
    let mut at = from;
    for n in 0..=index {
        let rest = &src[at..];
        let trimmed = rest.trim_start();
        let trimmed = if n > 0 {
            trimmed.strip_prefix(',')?.trim_start()
        } else {
            trimmed
        };
        let stripped = trimmed.strip_prefix('"')?;
        let start = src.len() - stripped.len();
        let lit = literal_at(src, start)?;
        if n == index {
            return Some(lit);
        }
        at = start + raw_literal_len(&src[start..]) + 1;
    }
    None
}

/// Length of the raw literal text up to (not including) its closing quote.
pub fn raw_literal_len(s: &str) -> usize {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return i,
            _ => {}
        }
    }
    s.len()
}

/// Msgids of every translating call in `src`.
pub fn msgid_literals(src: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (function, index) in TRANSLATING_CALLS {
        let pattern = format!("{function}(");
        let mut from = 0;
        while let Some(pos) = src[from..].find(&pattern) {
            let at = from + pos;
            from = at + pattern.len();
            let preceded_by_ident = src[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !preceded_by_ident {
                found.extend(string_argument(src, from, *index));
            }
        }
    }
    found
}

/// Production source of a file: unit tests at the end of a Rust file are left out.
pub fn production_source(file: &Path) -> String {
    let src = fs::read_to_string(file).expect("read source");
    if file.extension().is_some_and(|e| e == "rs") {
        src.split("#[cfg(test)]").next().unwrap_or("").to_string()
    } else {
        src
    }
}

/// Returns spans in `text` quoted with ASCII apostrophes `'...'`: an apostrophe that does not
/// follow a letter or digit opens, the next apostrophe that is not followed by a letter or digit
/// closes.
pub fn ascii_quoted(text: &str) -> Vec<String> {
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

/// Every QML file under `<workspace>/gui/src`, sorted by `(file_name, source)`.
pub fn qml_files(workspace: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> =
        crate::workspace::files_with_ext(&workspace.join("gui/src"), "qml")
            .into_iter()
            .map(|p| {
                (
                    p.file_name()
                        .expect("file name")
                        .to_string_lossy()
                        .into_owned(),
                    fs::read_to_string(&p).expect("read qml"),
                )
            })
            .collect();
    out.sort();
    out
}

/// The lines of the QML block that opens on line `start` (balanced by `{` / `}`).
pub fn qml_block(lines: &[&str], start: usize) -> Vec<String> {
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

/// The lines of a QML `block` at its own brace depth (without nested items).
pub fn qml_own_lines(block: &[String]) -> Vec<String> {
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
