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
fn raw_literal_len(s: &str) -> usize {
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
