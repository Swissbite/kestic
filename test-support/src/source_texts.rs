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

/// If `src[i..]` starts a valid Rust char literal (`'a'`, `'\''`, `'\x41'`, `'\u{0_0_4_1}'`, etc.),
/// returns the byte index right after its closing `'`; otherwise returns `None` (lifetime/label).
pub fn rust_char_literal_end(src: &str, i: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    if bytes.get(i + 1) == Some(&b'\\') {
        match *bytes.get(i + 2)? {
            b'u' => {
                if bytes.get(i + 3) != Some(&b'{') {
                    return None;
                }
                let mut j = i + 4;
                let mut has_hex = false;
                while let Some(&b) = bytes.get(j) {
                    if b.is_ascii_hexdigit() {
                        has_hex = true;
                        j += 1;
                    } else if b == b'_' {
                        j += 1;
                    } else {
                        break;
                    }
                }
                if !has_hex || bytes.get(j) != Some(&b'}') || bytes.get(j + 1) != Some(&b'\'') {
                    return None;
                }
                Some(j + 2)
            }
            b'x' => {
                let h1 = *bytes.get(i + 3)?;
                let h2 = *bytes.get(i + 4)?;
                (h1.is_ascii_hexdigit()
                    && h2.is_ascii_hexdigit()
                    && bytes.get(i + 5) == Some(&b'\''))
                .then_some(i + 6)
            }
            b'n' | b'r' | b't' | b'\\' | b'0' | b'\'' | b'"' => {
                (bytes.get(i + 3) == Some(&b'\'')).then_some(i + 4)
            }
            _ => None,
        }
    } else {
        let ch = src.get(i + 1..)?.chars().next()?;
        if matches!(ch, '\'' | '\n' | '\r') {
            return None;
        }
        let close = i + 1 + ch.len_utf8();
        (bytes.get(close) == Some(&b'\'')).then_some(close + 1)
    }
}

fn is_ident_continue_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn raw_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if bytes[i] != b'r' {
        return None;
    }
    let prev = i.checked_sub(1).map(|p| bytes[p]);
    let ok_prefix = match prev {
        None => true,
        Some(b) if !is_ident_continue_byte(b) && b != b'\'' && b != b'#' => true,
        Some(b'b' | b'c') => i
            .checked_sub(2)
            .map(|p| bytes[p])
            .is_none_or(|b| !is_ident_continue_byte(b) && b != b'\'' && b != b'#'),
        _ => false,
    };
    if !ok_prefix {
        return None;
    }
    let mut j = i + 1;
    while bytes.get(j) == Some(&b'#') {
        j += 1;
    }
    (bytes.get(j) == Some(&b'"')).then_some((j - (i + 1), j))
}

fn blank_non_newlines(out: &mut [u8], from: usize, to: usize) {
    for b in &mut out[from..to] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

/// Replaces Rust comments, string literals, raw strings, and char literals with spaces while
/// preserving line breaks and byte offsets, and returns real `//` line comments per 0-based line.
pub fn mask_rust_and_collect_line_comments(src: &str) -> (String, Vec<String>) {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let line_count = bytes.iter().filter(|&&b| b == b'\n').count() + 1;
    let mut line_comments = vec![String::new(); line_count];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            let line_idx = bytes[..start].iter().filter(|&&b| b == b'\n').count();
            if let Some(slot) = line_comments.get_mut(line_idx) {
                slot.push_str(&src[start..i]);
            }
            blank_non_newlines(&mut out, start, i);
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            let mut depth = 1usize;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            blank_non_newlines(&mut out, start, i.min(bytes.len()));
        } else if let Some((hashes, quote_idx)) = raw_string_start(bytes, i) {
            let mut j = quote_idx + 1;
            while j < bytes.len() {
                if bytes[j] == b'"'
                    && bytes[j + 1..].len() >= hashes
                    && bytes[j + 1..j + 1 + hashes].iter().all(|&b| b == b'#')
                {
                    j += 1 + hashes;
                    break;
                }
                j += 1;
            }
            blank_non_newlines(&mut out, i, j);
            i = j;
        } else if bytes[i] == b'"' {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j = (j + 2).min(bytes.len());
                } else if bytes[j] == b'"' {
                    j += 1;
                    break;
                } else {
                    j += 1;
                }
            }
            blank_non_newlines(&mut out, i, j);
            i = j;
        } else if bytes[i] == b'r'
            && bytes.get(i + 1) == Some(&b'#')
            && i.checked_sub(1)
                .map(|p| bytes[p])
                .is_none_or(|b| !is_ident_continue_byte(b) && b != b'\'' && b != b'#')
            && bytes.get(i + 2).is_some_and(|&b| is_ident_start_byte(b))
        {
            // Skip raw identifier (`r#r`, `r#br`, `r#cr`, ...) without blanking so its tail
            // cannot trigger raw_string_start on an adjacent string literal.
            let mut j = i + 2;
            while bytes.get(j).is_some_and(|&b| is_ident_continue_byte(b)) {
                j += 1;
            }
            i = j;
        } else if bytes[i] == b'\'' {
            if let Some(end) = rust_char_literal_end(src, i) {
                blank_non_newlines(&mut out, i, end);
                i = end;
            } else {
                // Skip full lifetime/label token (`'r`, `'br`, `'cr`, `'r#r`, ...) without
                // blanking so its tail cannot trigger raw_string_start on an adjacent string.
                let mut j = i + 1;
                if bytes.get(j) == Some(&b'r')
                    && bytes.get(j + 1) == Some(&b'#')
                    && bytes.get(j + 2).is_some_and(|&b| is_ident_start_byte(b))
                {
                    j += 2;
                }
                while bytes.get(j).is_some_and(|&b| is_ident_continue_byte(b)) {
                    j += 1;
                }
                i = j.max(i + 1);
            }
        } else {
            i += 1;
        }
    }
    (
        String::from_utf8(out).expect("utf-8 preserved"),
        line_comments,
    )
}

/// Replaces Rust comments, string literals, raw strings, and char literals with spaces while
/// preserving line breaks and byte offsets.
pub fn mask_rust_comments_and_strings(src: &str) -> String {
    mask_rust_and_collect_line_comments(src).0
}
