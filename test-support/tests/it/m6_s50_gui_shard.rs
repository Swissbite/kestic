// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Guards `.config/nextest.toml` test-group partitioning:
//! - Every GUI smoke test (`_gui_` module or transitive use of `SmokeContext`, `assert_smoke_png`,
//!   `smoke-artifacts`) runs in `gui-smoke` so CI uploads its screenshots.
//! - Every heavy integration test (transitive use of `run_isolated_test`, `ResticRig`,
//!   `RestServerGuard`, `S3Server`, `SftpServer`, `copy_template_repo`, `restic_versions`,
//!   `restic_binaries_`, `latest_restic`, `isolated_restic`) runs in `heavy-integration` or
//!   `gui-smoke` rather than leaking into `unit`.
//! - Duplicate module names that are pure unit tests in one crate and heavy integration tests in
//!   the other stay in `unit` via `package(...)` qualification.
//! - Every `test(/.../)` predicate in every `.config/nextest.toml` override matches at least one
//!   existing test (catching deleted modules, stale regexes, and typoed test-name suffixes).

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

const GUI_MARKERS: &[&str] = &["SmokeContext", "assert_smoke_png", "smoke-artifacts"];

const HEAVY_MARKERS: &[&str] = &[
    "run_isolated_test",
    "ResticRig",
    "RestServerGuard",
    "S3Server",
    "SftpServer",
    "copy_template_repo",
    "copy_big_tree_template_repo",
    "restic_versions",
    "restic_binaries_",
    "latest_restic",
    "isolated_restic",
    "ReleaseMock",
    "DelayedDaemon",
    "HeadlessKeyring",
    "spawn_test_daemon",
    "restic_variants_",
    "latest_variant",
];

const WORKSPACE_TEST_CRATES: &[(&str, &str)] = &[
    ("core", "kestic-core"),
    ("daemon", "kestic-daemon"),
    ("i18n", "kestic-i18n"),
    ("build-stamp", "kestic-build-stamp"),
    ("pdeathsig", "kestic-pdeathsig"),
    ("gui", "kestic-gui"),
    ("test-support", "kestic-test-support"),
];

/// One `[[profile.<name>.overrides]]` section parsed from `.config/nextest.toml`.
#[derive(Debug, Clone, Default)]
struct TomlOverride {
    filter: Option<String>,
    test_group: Option<String>,
}

/// Parsed boolean AST of a nextest filterset expression.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FilterExpr {
    Package(String),
    Binary(String),
    TestRegex(String),
    Group(String),
    Not(Box<FilterExpr>),
    And(Box<FilterExpr>, Box<FilterExpr>),
    Or(Box<FilterExpr>, Box<FilterExpr>),
}

/// One discovered `#[test]` function inside `*/tests/it/<module>.rs`.
#[derive(Debug, Clone)]
struct DiscoveredTest {
    package: String,
    module: String,
    func: String,
    is_gui: bool,
    is_heavy: bool,
}

impl DiscoveredTest {
    fn full_name(&self) -> String {
        format!("{}::{}", self.module, self.func)
    }

    fn display_id(&self) -> String {
        format!("{}::{}::{}", self.package, self.module, self.func)
    }
}

// ---------------------------------------------------------------------------
// Minimal TOML overrides parser (handles "...", '...', """...""", '''...''')
// ---------------------------------------------------------------------------

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_toml_string(rest: &str) -> (String, usize) {
    let trimmed = rest.trim_start();
    let offset = rest.len() - trimmed.len();
    for delim in ["\"\"\"", "'''", "\"", "'"] {
        if let Some(after) = trimmed.strip_prefix(delim) {
            let multiline = delim.len() == 3;
            let raw = if multiline {
                after
                    .strip_prefix("\r\n")
                    .or_else(|| after.strip_prefix('\n'))
                    .unwrap_or(after)
            } else {
                after
            };
            let mut out = String::new();
            let bytes = raw.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if raw[i..].starts_with(delim) {
                    let consumed =
                        offset + delim.len() + (after.len() - raw.len()) + i + delim.len();
                    return (out, consumed);
                }
                let ch = raw[i..].chars().next().expect("valid utf-8");
                if delim.starts_with('"') && ch == '\\' {
                    i += 1;
                    let esc = raw[i..].chars().next().expect("escape char");
                    match esc {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        other => {
                            out.push('\\');
                            out.push(other);
                        }
                    }
                    i += esc.len_utf8();
                } else {
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
            panic!("unterminated TOML string starting with {delim}");
        }
    }
    panic!("expected TOML string literal at: {trimmed}");
}

fn parse_toml_overrides(config: &str) -> Vec<TomlOverride> {
    let mut overrides = Vec::new();
    let mut current: Option<TomlOverride> = None;
    let mut pos = 0;
    while pos < config.len() {
        let rest = &config[pos..];
        let line_len = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let line = &rest[..line_len];
        let trimmed = strip_toml_comment(line).trim();
        if trimmed.starts_with('[') {
            if let Some(ov) = current.take() {
                overrides.push(ov);
            }
            if trimmed.starts_with("[[profile.") && trimmed.ends_with(".overrides]]") {
                current = Some(TomlOverride::default());
            }
            pos += line_len;
            continue;
        }
        if let Some(ov) = current.as_mut() {
            if let Some(rhs_rel) = trimmed.strip_prefix("filter")
                && let Some(after_eq) = rhs_rel.trim_start().strip_prefix('=')
            {
                let eq_pos = line.find('=').expect("=") + 1;
                let (val, consumed) = parse_toml_string(&rest[eq_pos..]);
                ov.filter = Some(val);
                let after = pos + eq_pos + consumed;
                let tail_nl = config[after..]
                    .find('\n')
                    .map_or(config.len() - after, |i| i + 1);
                pos = after + tail_nl;
                let _ = after_eq;
                continue;
            }
            if let Some(rhs_rel) = trimmed.strip_prefix("test-group")
                && rhs_rel.trim_start().starts_with('=')
            {
                let eq_pos = line.find('=').expect("=") + 1;
                let (val, consumed) = parse_toml_string(&rest[eq_pos..]);
                ov.test_group = Some(val);
                let after = pos + eq_pos + consumed;
                let tail_nl = config[after..]
                    .find('\n')
                    .map_or(config.len() - after, |i| i + 1);
                pos = after + tail_nl;
                continue;
            }
        }
        pos += line_len;
    }
    if let Some(ov) = current.take() {
        overrides.push(ov);
    }
    overrides
}

// ---------------------------------------------------------------------------
// Recursive-descent nextest filterset parser & regex matcher
// ---------------------------------------------------------------------------

struct FilterParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> FilterParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn eat(&mut self, tok: &str) -> bool {
        self.skip_ws();
        if self.rest().starts_with(tok) {
            self.pos += tok.len();
            true
        } else {
            false
        }
    }

    fn eat_keyword(&mut self, kw: &str) -> bool {
        self.skip_ws();
        let Some(after) = self.rest().strip_prefix(kw) else {
            return false;
        };
        let boundary = after
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
        if boundary {
            self.pos += kw.len();
            true
        } else {
            false
        }
    }

    fn parse_or(&mut self) -> FilterExpr {
        let mut lhs = self.parse_and();
        while self.eat("|") || self.eat_keyword("or") {
            let rhs = self.parse_and();
            lhs = FilterExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_and(&mut self) -> FilterExpr {
        let mut lhs = self.parse_not();
        while self.eat("&") || self.eat("+") || self.eat_keyword("and") {
            let rhs = self.parse_not();
            lhs = FilterExpr::And(Box::new(lhs), Box::new(rhs));
        }
        lhs
    }

    fn parse_not(&mut self) -> FilterExpr {
        if self.eat("!") || self.eat_keyword("not") {
            FilterExpr::Not(Box::new(self.parse_not()))
        } else {
            self.parse_primary()
        }
    }

    fn parse_paren_arg(&mut self) -> String {
        assert!(self.eat("("), "expected '(' at: {}", self.rest());
        let start = self.pos;
        let mut depth = 1usize;
        let mut in_regex = false;
        let mut escaped = false;
        while self.pos < self.src.len() {
            let ch = self.rest().chars().next().expect("char");
            self.pos += ch.len_utf8();
            if escaped {
                escaped = false;
                continue;
            }
            if in_regex {
                if ch == '\\' {
                    escaped = true;
                } else if ch == '/' {
                    in_regex = false;
                }
                continue;
            }
            match ch {
                '/' => in_regex = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return self.src[start..self.pos - 1].trim().to_string();
                    }
                }
                _ => {}
            }
        }
        panic!("unclosed predicate '(' in filterset: {}", self.src);
    }

    fn parse_primary(&mut self) -> FilterExpr {
        self.skip_ws();
        if self.eat("(") {
            let expr = self.parse_or();
            assert!(self.eat(")"), "expected ')' at: {}", self.rest());
            return expr;
        }
        if self.eat_keyword("package") {
            return FilterExpr::Package(self.parse_paren_arg());
        }
        if self.eat_keyword("binary") {
            return FilterExpr::Binary(self.parse_paren_arg());
        }
        if self.eat_keyword("group") {
            return FilterExpr::Group(self.parse_paren_arg());
        }
        if self.eat_keyword("test") {
            let arg = self.parse_paren_arg();
            let pattern = arg
                .strip_prefix('/')
                .and_then(|s| s.strip_suffix('/'))
                .map_or_else(|| escape_regex(&arg), str::to_string);
            return FilterExpr::TestRegex(pattern);
        }
        panic!("unexpected token in nextest filterset: {}", self.rest());
    }
}

fn escape_regex(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len());
    for ch in literal.chars() {
        if matches!(
            ch,
            '^' | '$' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '|' | '\\'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn parse_filter(src: &str) -> FilterExpr {
    let mut p = FilterParser::new(src);
    let expr = p.parse_or();
    p.skip_ws();
    assert!(
        p.rest().is_empty(),
        "trailing tokens in nextest filterset: {}",
        p.rest()
    );
    expr
}

impl FilterExpr {
    fn matches(&self, pkg: &str, full_test_name: &str) -> bool {
        self.matches_with(pkg, "it", full_test_name, &BTreeMap::new())
    }

    fn matches_with(
        &self,
        pkg: &str,
        binary: &str,
        full_test_name: &str,
        groups: &BTreeMap<String, FilterExpr>,
    ) -> bool {
        match self {
            Self::Package(p) => pkg == p,
            Self::Binary(b) => binary == b,
            Self::TestRegex(pat) => regex_matches(pat, full_test_name),
            Self::Group(g) => groups
                .get(g)
                .is_some_and(|expr| expr.matches_with(pkg, binary, full_test_name, groups)),
            Self::Not(inner) => !inner.matches_with(pkg, binary, full_test_name, groups),
            Self::And(a, b) => {
                a.matches_with(pkg, binary, full_test_name, groups)
                    && b.matches_with(pkg, binary, full_test_name, groups)
            }
            Self::Or(a, b) => {
                a.matches_with(pkg, binary, full_test_name, groups)
                    || b.matches_with(pkg, binary, full_test_name, groups)
            }
        }
    }

    fn contains_group(&self) -> bool {
        match self {
            Self::Group(_) => true,
            Self::Not(inner) => inner.contains_group(),
            Self::And(a, b) | Self::Or(a, b) => a.contains_group() || b.contains_group(),
            Self::Package(_) | Self::Binary(_) | Self::TestRegex(_) => false,
        }
    }

    /// Collects all `test(/.../)` leaves (including negated ones) paired with any positive
    /// `package(...)` and `binary(...)` constraints on their enclosing `And` chain.
    fn collect_test_leaves<'a>(
        &'a self,
        scoped_pkg: Option<&'a str>,
        scoped_bin: Option<&'a str>,
        out: &mut Vec<(Option<&'a str>, Option<&'a str>, &'a str)>,
    ) {
        match self {
            Self::TestRegex(pat) => out.push((scoped_pkg, scoped_bin, pat.as_str())),
            Self::And(a, b) => {
                let pkg = scoped_pkg
                    .or_else(|| direct_package(a))
                    .or_else(|| direct_package(b));
                let bin = scoped_bin
                    .or_else(|| direct_binary(a))
                    .or_else(|| direct_binary(b));
                a.collect_test_leaves(pkg, bin, out);
                b.collect_test_leaves(pkg, bin, out);
            }
            Self::Or(a, b) => {
                a.collect_test_leaves(scoped_pkg, scoped_bin, out);
                b.collect_test_leaves(scoped_pkg, scoped_bin, out);
            }
            Self::Not(inner) => {
                inner.collect_test_leaves(scoped_pkg, scoped_bin, out);
            }
            Self::Package(_) | Self::Binary(_) | Self::Group(_) => {}
        }
    }
}

fn direct_package(expr: &FilterExpr) -> Option<&str> {
    match expr {
        FilterExpr::Package(p) => Some(p.as_str()),
        FilterExpr::And(a, b) => direct_package(a).or_else(|| direct_package(b)),
        _ => None,
    }
}

fn direct_binary(expr: &FilterExpr) -> Option<&str> {
    match expr {
        FilterExpr::Binary(b) => Some(b.as_str()),
        FilterExpr::And(a, b) => direct_binary(a).or_else(|| direct_binary(b)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Minimal regex engine supporting ^, $, ., *, +, ?, [...], [^...], (a|b), \x
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum ReAtom {
    Any,
    Lit(char),
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    Group(Vec<Vec<ReNode>>),
}

#[derive(Debug, Clone)]
struct ReNode {
    atom: ReAtom,
    min: usize,
    max: Option<usize>,
}

fn parse_regex_branches(chars: &[char], pos: &mut usize) -> Vec<Vec<ReNode>> {
    let mut branches = vec![parse_regex_seq(chars, pos)];
    while *pos < chars.len() && chars[*pos] == '|' {
        *pos += 1;
        branches.push(parse_regex_seq(chars, pos));
    }
    branches
}

fn parse_regex_seq(chars: &[char], pos: &mut usize) -> Vec<ReNode> {
    let mut nodes = Vec::new();
    while *pos < chars.len() && !matches!(chars[*pos], ')' | '|') {
        let atom = match chars[*pos] {
            '.' => {
                *pos += 1;
                ReAtom::Any
            }
            '(' => {
                *pos += 1;
                let inner = parse_regex_branches(chars, pos);
                assert!(
                    *pos < chars.len() && chars[*pos] == ')',
                    "unclosed '(' in regex"
                );
                *pos += 1;
                ReAtom::Group(inner)
            }
            '[' => {
                *pos += 1;
                let negated = *pos < chars.len() && chars[*pos] == '^';
                if negated {
                    *pos += 1;
                }
                let mut ranges = Vec::new();
                while *pos < chars.len() && chars[*pos] != ']' {
                    if chars[*pos] == '\\' {
                        *pos += 1;
                    }
                    let lo = chars[*pos];
                    *pos += 1;
                    if *pos + 1 < chars.len() && chars[*pos] == '-' && chars[*pos + 1] != ']' {
                        *pos += 1;
                        let hi = chars[*pos];
                        *pos += 1;
                        ranges.push((lo, hi));
                    } else {
                        ranges.push((lo, lo));
                    }
                }
                assert!(
                    *pos < chars.len() && chars[*pos] == ']',
                    "unclosed '[' in regex"
                );
                *pos += 1;
                ReAtom::Class { negated, ranges }
            }
            '\\' => {
                *pos += 1;
                let ch = chars[*pos];
                *pos += 1;
                ReAtom::Lit(ch)
            }
            ch => {
                *pos += 1;
                ReAtom::Lit(ch)
            }
        };
        let (min, max) = match chars.get(*pos) {
            Some('*') => {
                *pos += 1;
                (0, None)
            }
            Some('+') => {
                *pos += 1;
                (1, None)
            }
            Some('?') => {
                *pos += 1;
                (0, Some(1))
            }
            _ => (1, Some(1)),
        };
        nodes.push(ReNode { atom, min, max });
    }
    nodes
}

fn match_atom(atom: &ReAtom, text: &[char], idx: usize) -> Vec<usize> {
    match atom {
        ReAtom::Any => {
            if idx < text.len() {
                vec![idx + 1]
            } else {
                vec![]
            }
        }
        ReAtom::Lit(c) => {
            if idx < text.len() && text[idx] == *c {
                vec![idx + 1]
            } else {
                vec![]
            }
        }
        ReAtom::Class { negated, ranges } => {
            if idx >= text.len() {
                return vec![];
            }
            let ch = text[idx];
            let hit = ranges.iter().any(|(lo, hi)| *lo <= ch && ch <= *hi);
            if hit != *negated {
                vec![idx + 1]
            } else {
                vec![]
            }
        }
        ReAtom::Group(branches) => {
            let mut ends = Vec::new();
            for seq in branches {
                match_seq(seq, text, idx, &mut ends);
            }
            ends
        }
    }
}

fn match_seq(seq: &[ReNode], text: &[char], idx: usize, out: &mut Vec<usize>) {
    let Some((first, rest)) = seq.split_first() else {
        out.push(idx);
        return;
    };
    let mut positions = BTreeSet::new();
    let mut frontier = vec![idx];
    let mut count = 0usize;
    loop {
        if count >= first.min {
            for &p in &frontier {
                positions.insert(p);
            }
        }
        if first.max.is_some_and(|m| count >= m) || frontier.is_empty() {
            break;
        }
        let mut next = BTreeSet::new();
        for &p in &frontier {
            for np in match_atom(&first.atom, text, p) {
                if np > p {
                    next.insert(np);
                }
            }
        }
        frontier = next.into_iter().collect();
        count += 1;
    }
    for p in positions {
        match_seq(rest, text, p, out);
    }
}

fn regex_matches(pattern: &str, text: &str) -> bool {
    let anchored_start = pattern.starts_with('^');
    let anchored_end = pattern.ends_with('$') && !pattern.ends_with("\\$");
    let body = pattern
        .strip_prefix('^')
        .unwrap_or(pattern)
        .strip_suffix(if anchored_end { "$" } else { "" })
        .unwrap_or(pattern);
    let pat_chars: Vec<char> = body.chars().collect();
    let mut pos = 0;
    let branches = parse_regex_branches(&pat_chars, &mut pos);
    assert_eq!(
        pos,
        pat_chars.len(),
        "incomplete regex parse for: {pattern}"
    );
    let text_chars: Vec<char> = text.chars().collect();
    let starts: Vec<usize> = if anchored_start {
        vec![0]
    } else {
        (0..=text_chars.len()).collect()
    };
    for start in starts {
        for seq in &branches {
            let mut ends = Vec::new();
            match_seq(seq, &text_chars, start, &mut ends);
            if ends.iter().any(|&e| !anchored_end || e == text_chars.len()) {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Rust test-function extractor with transitive file-local marker propagation
// ---------------------------------------------------------------------------

struct ParsedFn {
    name: String,
    is_test: bool,
    body: String,
}

/// Strips line/block comments and string/char literals while preserving newlines and identifiers
/// so brace matching and `fn` scanning never misfire on strings or comments.
fn mask_non_code(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = vec![b' '; bytes.len()];
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        out[i] = b'\n';
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Raw string r#"..."#
        if bytes[i] == b'r' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] == b'#' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                let hashes = j - (i + 1);
                j += 1;
                while j < bytes.len() {
                    if bytes[j] == b'"'
                        && j + hashes < bytes.len()
                        && bytes[j + 1..=j + hashes].iter().all(|&b| b == b'#')
                    {
                        j += 1 + hashes;
                        break;
                    }
                    if bytes[j] == b'\n' {
                        out[j] = b'\n';
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                if bytes[i] == b'\n' {
                    out[i] = b'\n';
                }
                i += 1;
            }
            continue;
        }
        // Character literal `'a'` or `'\n'` (avoid treating lifetimes `'a` as char literals).
        if bytes[i] == b'\'' {
            if i + 2 < bytes.len() && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                i += 3;
                continue;
            }
            if i + 3 < bytes.len() && bytes[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < bytes.len() && j < i + 8 && bytes[j] != b'\'' && bytes[j] != b'\n' {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'\'' {
                    i = j + 1;
                    continue;
                }
            }
        }
        out[i] = bytes[i];
        i += 1;
    }
    String::from_utf8(out).expect("masked ascii")
}

fn parse_top_level_fns(src: &str) -> Vec<ParsedFn> {
    let masked = mask_non_code(src);
    let bytes = masked.as_bytes();
    let mut fns = Vec::new();
    let mut depth = 0usize;
    let mut pending_test = false;
    let mut i = 0;

    while i < bytes.len() {
        if depth == 0 && masked[i..].starts_with("#[") {
            let end = masked[i..].find(']').map_or(bytes.len(), |e| i + e + 1);
            let attr = &masked[i..end];
            if attr.contains("test") && !attr.contains("cfg(test)") {
                pending_test = true;
            }
            i = end;
            continue;
        }
        if depth == 0
            && masked[i..].starts_with("fn ")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let name_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let name = masked[name_start..j].to_string();
            // Find opening `{` of the function body (skipping `;` declarations).
            let mut k = j;
            let mut paren = 0usize;
            while k < bytes.len() {
                match bytes[k] {
                    b'(' => paren += 1,
                    b')' => paren = paren.saturating_sub(1),
                    b';' | b'{' if paren == 0 => break,
                    _ => {}
                }
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'{' {
                let body_start = k;
                let mut fn_depth = 1usize;
                k += 1;
                while k < bytes.len() && fn_depth > 0 {
                    match bytes[k] {
                        b'{' => fn_depth += 1,
                        b'}' => fn_depth -= 1,
                        _ => {}
                    }
                    k += 1;
                }
                fns.push(ParsedFn {
                    name,
                    is_test: pending_test,
                    body: src[body_start..k].to_string(),
                });
                pending_test = false;
                i = k;
                continue;
            }
            pending_test = false;
        }
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => pending_test = false,
            _ => {}
        }
        i += 1;
    }
    fns
}

fn has_any_marker(text: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| text.contains(m))
}

fn body_calls_fn(body: &str, callee: &str) -> bool {
    let mut pos = 0;
    while let Some(rel) = body[pos..].find(callee) {
        let idx = pos + rel;
        let before_ok = idx == 0
            || !body.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && body.as_bytes()[idx - 1] != b'_';
        let after = idx + callee.len();
        let after_ok = body[after..].trim_start().starts_with('(');
        if before_ok && after_ok {
            return true;
        }
        pos = after;
    }
    false
}

fn discover_tests_in_file(pkg: &str, module: &str, src: &str) -> Vec<DiscoveredTest> {
    let fns = parse_top_level_fns(src);
    let mut gui_fns: BTreeSet<String> = fns
        .iter()
        .filter(|f| {
            // Writes the EN/DE catalog review list without launching Qt offscreen.
            let is_catalog_review_list = pkg == "kestic-i18n"
                && module == "copy_style_and_terms"
                && f.name == "writes_the_review_list_of_all_texts";
            !is_catalog_review_list && has_any_marker(&f.body, GUI_MARKERS)
        })
        .map(|f| f.name.clone())
        .collect();
    let mut heavy_fns: BTreeSet<String> = fns
        .iter()
        .filter(|f| has_any_marker(&f.body, HEAVY_MARKERS))
        .map(|f| f.name.clone())
        .collect();

    // Propagate GUI / heavy markers transitively across same-file helper calls.
    loop {
        let mut changed = false;
        for f in &fns {
            if !gui_fns.contains(&f.name)
                && gui_fns.iter().any(|callee| body_calls_fn(&f.body, callee))
            {
                gui_fns.insert(f.name.clone());
                changed = true;
            }
            if !heavy_fns.contains(&f.name)
                && heavy_fns
                    .iter()
                    .any(|callee| body_calls_fn(&f.body, callee))
            {
                heavy_fns.insert(f.name.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let module_is_gui = module.contains("_gui_");
    fns.into_iter()
        .filter(|f| f.is_test)
        .map(|f| DiscoveredTest {
            package: pkg.to_string(),
            module: module.to_string(),
            is_gui: module_is_gui || gui_fns.contains(&f.name),
            is_heavy: heavy_fns.contains(&f.name),
            func: f.name,
        })
        .collect()
}

fn discover_workspace_tests() -> Vec<DiscoveredTest> {
    discover_workspace_tests_in(&workspace_root())
}

fn discover_workspace_tests_in(root: &std::path::Path) -> Vec<DiscoveredTest> {
    let mut tests = Vec::new();
    for &(dir, pkg) in WORKSPACE_TEST_CRATES {
        let it_dir = root.join(dir).join("tests").join("it");
        if !it_dir.is_dir() {
            continue;
        }
        for path in files_with_ext(&it_dir, "rs") {
            let Ok(rel) = path.strip_prefix(&it_dir) else {
                continue;
            };
            let parts: Vec<&str> = rel
                .components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect();
            if parts.is_empty() || parts[0] == "common" || parts[0] == "main.rs" {
                continue;
            }
            // `deb_packaging` and its submodules run in the dedicated `deb-check` CI job.
            if pkg == "kestic-core"
                && (parts[0] == "deb_packaging" || parts[0] == "deb_packaging.rs")
            {
                continue;
            }
            let module = if parts.len() == 1 {
                path.file_stem()
                    .and_then(|n| n.to_str())
                    .expect("file stem")
                    .to_string()
            } else {
                let mut segs: Vec<String> = parts[..parts.len() - 1]
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect();
                let stem = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .expect("file stem");
                if stem != "mod" {
                    segs.push(stem.to_string());
                }
                segs.join("::")
            };
            let src = fs::read_to_string(&path).expect("read integration test file");
            tests.extend(discover_tests_in_file(pkg, &module, &src));
        }
    }
    tests
}

fn group_filter_expr(overrides: &[TomlOverride], group: &str) -> FilterExpr {
    let ov = overrides
        .iter()
        .find(|o| o.test_group.as_deref() == Some(group))
        .unwrap_or_else(|| panic!("an override with test-group = \"{group}\""));
    let raw = ov
        .filter
        .as_deref()
        .unwrap_or_else(|| panic!("override for test-group = \"{group}\" must have a filter"));
    parse_filter(raw)
}

fn read_nextest_config() -> String {
    fs::read_to_string(workspace_root().join(".config").join("nextest.toml"))
        .expect("read .config/nextest.toml")
}

/// Evaluates partitioning invariants against parsed overrides and discovered tests.
fn check_partitioning(
    overrides: &[TomlOverride],
    tests: &[DiscoveredTest],
) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let gui_idx = overrides
        .iter()
        .position(|o| o.test_group.as_deref() == Some("gui-smoke"))
        .expect("gui-smoke override");
    let heavy_idx = overrides
        .iter()
        .position(|o| o.test_group.as_deref() == Some("heavy-integration"))
        .expect("heavy-integration override");
    assert!(
        gui_idx < heavy_idx,
        "gui-smoke override must precede heavy-integration so GUI tests are not routed to heavy-integration"
    );

    let gui_filter = group_filter_expr(overrides, "gui-smoke");
    let heavy_filter = group_filter_expr(overrides, "heavy-integration");
    let groups = BTreeMap::new();

    let missing_gui: Vec<String> = tests
        .iter()
        .filter(|t| t.package != "kestic-test-support" && t.is_gui)
        .filter(|t| !gui_filter.matches_with(&t.package, "it", &t.full_name(), &groups))
        .map(DiscoveredTest::display_id)
        .collect();

    let missing_heavy: Vec<String> = tests
        .iter()
        .filter(|t| t.package != "kestic-test-support" && t.is_heavy && !t.is_gui)
        .filter(|t| {
            !heavy_filter.matches_with(&t.package, "it", &t.full_name(), &groups)
                && !gui_filter.matches_with(&t.package, "it", &t.full_name(), &groups)
        })
        .map(DiscoveredTest::display_id)
        .collect();

    // A pure-unit module (zero GUI and zero heavy tests in its crate) whose name is shared with
    // a heavy module in another crate must not be swept into heavy-integration by an unqualified
    // filter.
    let mut pkgs_by_mod: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut heavy_or_gui_pkg_mods: BTreeSet<(&str, &str)> = BTreeSet::new();
    for t in tests {
        if t.package != "kestic-test-support" {
            pkgs_by_mod
                .entry(t.module.as_str())
                .or_default()
                .insert(t.package.as_str());
            if t.is_gui || t.is_heavy {
                heavy_or_gui_pkg_mods.insert((t.package.as_str(), t.module.as_str()));
            }
        }
    }
    let leaked_unit_duplicates: Vec<String> = tests
        .iter()
        .filter(|t| {
            t.package != "kestic-test-support"
                && !heavy_or_gui_pkg_mods.contains(&(t.package.as_str(), t.module.as_str()))
                && pkgs_by_mod
                    .get(t.module.as_str())
                    .is_some_and(|pkgs| pkgs.len() > 1)
        })
        .filter(|t| heavy_filter.matches_with(&t.package, "it", &t.full_name(), &groups))
        .map(DiscoveredTest::display_id)
        .collect();

    let mut stale = Vec::new();
    for ov in overrides {
        let Some(raw) = ov.filter.as_deref() else {
            continue;
        };
        let expr = parse_filter(raw);
        assert!(
            !expr.contains_group(),
            "nextest forbids group(...) inside override filters: {raw}"
        );
        let mut leaves = Vec::new();
        expr.collect_test_leaves(None, None, &mut leaves);
        for (scoped_pkg, scoped_bin, pat) in leaves {
            let matched = tests.iter().any(|t| {
                scoped_pkg.is_none_or(|p| p == t.package)
                    && scoped_bin.is_none_or(|b| b == "it")
                    && regex_matches(pat, &t.full_name())
            });
            if !matched {
                stale.push(match (scoped_pkg, scoped_bin) {
                    (Some(p), Some(b)) => format!("package({p}) & binary({b}) & test(/{pat}/)"),
                    (Some(p), None) => format!("package({p}) & test(/{pat}/)"),
                    (None, Some(b)) => format!("binary({b}) & test(/{pat}/)"),
                    (None, None) => format!("test(/{pat}/)"),
                });
            }
        }
    }

    (missing_gui, missing_heavy, leaked_unit_duplicates, stale)
}

/// AC-M6-50 & Issue #533 (item 4): every GUI smoke test under `daemon/tests/it/` or
/// `core/tests/it/` (by `_gui_` module name or transitive `SmokeContext`/`assert_smoke_png`/
/// `smoke-artifacts` usage) is matched by the `gui-smoke` filter in `.config/nextest.toml`.
#[test]
fn m6_s50_every_gui_test_binary_is_in_the_gui_shard_filter() {
    let overrides = parse_toml_overrides(&read_nextest_config());
    let tests = discover_workspace_tests();
    let (missing_gui, _, _, _) = check_partitioning(&overrides, &tests);
    assert!(
        tests
            .iter()
            .any(|t| t.module == "overview_gui_smoke" && t.is_gui),
        "discovered tests include overview_gui_smoke"
    );
    assert!(
        tests
            .iter()
            .any(|t| t.package == "kestic-i18n" && t.module == "po_catalog_pipeline"),
        "discovered tests include kestic-i18n::po_catalog_pipeline"
    );
    assert!(
        missing_gui.is_empty(),
        "add matching test(/.../) to gui-smoke in .config/nextest.toml for: {missing_gui:?}"
    );
}

/// Issue #533 (item 4): every heavy integration test is matched by `heavy-integration` or
/// `gui-smoke`, and fast unit tests sharing a module name with a heavy module stay in `unit`.
#[test]
fn nextest_heavy_integration_partitioning_catches_leaks_and_duplicates() {
    let overrides = parse_toml_overrides(&read_nextest_config());
    let tests = discover_workspace_tests();
    let (_, missing_heavy, leaked_unit_duplicates, _) = check_partitioning(&overrides, &tests);
    assert!(
        missing_heavy.is_empty(),
        "add heavy integration tests to heavy-integration in .config/nextest.toml: {missing_heavy:?}"
    );
    assert!(
        leaked_unit_duplicates.is_empty(),
        "qualify duplicate module names in .config/nextest.toml with package(...) so fast unit \
         tests stay in `unit`: {leaked_unit_duplicates:?}"
    );

    let gui_filter = group_filter_expr(&overrides, "gui-smoke");
    let heavy_filter = group_filter_expr(&overrides, "heavy-integration");
    let empty_groups = BTreeMap::new();
    for (pkg, bin, sample) in [
        ("kestic-core", "kestic-core", "m1_s02_config::unit_test"),
        (
            "kestic-daemon",
            "kestic-daemon",
            "service::tests::unit_test",
        ),
        ("kestic-daemon", "kestic-daemon", "m1_gui_smoke::unit_test"),
    ] {
        assert!(
            !gui_filter.matches_with(pkg, bin, sample, &empty_groups),
            "non-it binary {pkg}::{bin} {sample} must not match gui-smoke"
        );
        assert!(
            !heavy_filter.matches_with(pkg, bin, sample, &empty_groups),
            "non-it binary {pkg}::{bin} {sample} must not match heavy-integration"
        );
    }
}

/// Issue #533 (item 4): every `test(/.../)` predicate across all `.config/nextest.toml` overrides
/// must match at least one real integration test (catching deleted modules, stale regexes, and
/// typoed test-name suffixes).
#[test]
fn nextest_filters_contain_no_stale_module_names() {
    let overrides = parse_toml_overrides(&read_nextest_config());
    let tests = discover_workspace_tests();
    let (_, _, _, stale) = check_partitioning(&overrides, &tests);
    assert!(
        stale.is_empty(),
        "remove or update stale filter predicates in .config/nextest.toml: {stale:?}"
    );
}

/// Guard self-test: boolean filterset expressions (grouped `package & (test | test)`, reversed
/// `&`, `not`/`!`, and `not package(...) & test(...)`) evaluate with exact nextest semantics.
#[test]
fn nextest_filter_parser_handles_groups_reversed_and_negations() {
    let grouped = parse_filter(
        "package(kestic-daemon) & (test(/^m5_s03_generic::/) | test(/^m6_s01_onboarding::/))",
    );
    assert!(grouped.matches("kestic-daemon", "m5_s03_generic::a"));
    assert!(grouped.matches("kestic-daemon", "m6_s01_onboarding::b"));
    assert!(!grouped.matches("kestic-core", "m5_s03_generic::a"));
    assert!(!grouped.matches("kestic-core", "m6_s01_onboarding::b"));

    let reversed = parse_filter("test(/^m5_s03_generic::/) & package(kestic-daemon)");
    assert!(reversed.matches("kestic-daemon", "m5_s03_generic::a"));
    assert!(!reversed.matches("kestic-core", "m5_s03_generic::a"));

    let negated = parse_filter("not test(/^m1_gui_smoke::/)");
    assert!(!negated.matches("kestic-core", "m1_gui_smoke::x"));
    assert!(negated.matches("kestic-core", "m2_gui_smoke::x"));

    let neg_pkg = parse_filter("!package(kestic-core) & test(/^m5_s03_generic::/)");
    assert!(neg_pkg.matches("kestic-daemon", "m5_s03_generic::a"));
    assert!(!neg_pkg.matches("kestic-core", "m5_s03_generic::a"));

    let bin_and_group = parse_filter("package(kestic-daemon) & binary(it) & !group(gui-smoke)");
    assert!(bin_and_group.contains_group());
    assert!(!parse_filter("package(kestic-daemon) & binary(it)").contains_group());
    let mut groups = BTreeMap::new();
    groups.insert(
        "gui-smoke".to_string(),
        parse_filter("test(/_gui_smoke::/)"),
    );
    assert!(bin_and_group.matches_with("kestic-daemon", "it", "m1_s05_secrets::a", &groups));
    assert!(!bin_and_group.matches_with(
        "kestic-daemon",
        "kestic-daemon",
        "m1_s05_secrets::a",
        &groups
    ));
    assert!(!bin_and_group.matches_with("kestic-daemon", "it", "m1_gui_smoke::a", &groups));
}

/// Guard self-test: multi-line TOML strings, filterless overrides, hybrid-module leaks, and stale
/// test-name suffixes/regexes (including negated exclusions and `binary(...)`) are all caught.
#[test]
fn nextest_guard_catches_hybrid_leaks_stale_suffixes_and_multiline_toml() {
    let toml = r#"
[[profile.default.overrides]]
priority = 10

[[profile.default.overrides]]
filter = '''
test(/^m1_s16_i18n::nfr_06/) | test(/^m7_s425_diagnostics::ac_m7_425_5_/)
'''
test-group = 'gui-smoke'

[[profile.default.overrides]]
filter = '''
test(/^m7_s425_diagnostics::ac_m7_425_[13]/) |
test(/^m6_s33_gui_events::ac_m6_33_1_typo/) |
test(/^m9_deleted_.*::/) |
(package(kestic-daemon) & binary(it) & test(/^m7_s425_diagnostics::ac_m7_425_1_/) & !test(/^m9_deleted_exclusion::/)) |
(package(kestic-daemon) & binary(wrong) & test(/^m7_s425_diagnostics::ac_m7_425_1_/))
'''
test-group = "heavy-integration"
"#;
    let overrides = parse_toml_overrides(toml);
    assert_eq!(overrides.len(), 3, "parsed all three override blocks");
    assert!(
        overrides[0].filter.is_none(),
        "override without filter must not inherit another override's filter"
    );

    let sample_i18n = r"
fn run_lang_smoke() { let _ = SmokeContext; }
#[test] fn nfr_06_lint() {}
#[test] fn ac_m1_16_1_gui() { run_lang_smoke(); }
";
    let sample_diag = r"
#[test] fn ac_m7_425_1_heavy() { run_isolated_test(); }
#[test] fn ac_m7_425_2_leaked() { run_isolated_test(); }
#[test] fn ac_m7_425_5_gui() { SmokeContext; }
#[test] fn ac_m7_425_6_latest() { let _ = latest_restic(); }
#[test] fn ac_m7_425_7_isolated() { let _ = isolated_restic(); }
#[test] fn ac_m7_425_8_release() { let _ = ReleaseMock::start(); }
";
    let mut tests = discover_tests_in_file("kestic-core", "m1_s16_i18n", sample_i18n);
    tests.extend(discover_tests_in_file(
        "kestic-i18n",
        "m1_s16_i18n",
        "#[test] fn po_catalog_check() {}\n",
    ));
    tests.extend(discover_tests_in_file(
        "kestic-daemon",
        "m7_s425_diagnostics",
        sample_diag,
    ));
    tests.extend(discover_tests_in_file(
        "kestic-daemon",
        "m9_mod::sub",
        "#[test] fn nested_gui() { let _ = SmokeContext; }\n",
    ));

    let (missing_gui, missing_heavy, _, stale) = check_partitioning(&overrides, &tests);
    assert_eq!(
        missing_gui,
        vec![
            "kestic-core::m1_s16_i18n::ac_m1_16_1_gui",
            "kestic-daemon::m9_mod::sub::nested_gui",
        ],
        "hybrid and nested submodule GUI tests not covered by gui-smoke filter are caught"
    );
    assert_eq!(
        missing_heavy,
        vec![
            "kestic-daemon::m7_s425_diagnostics::ac_m7_425_2_leaked",
            "kestic-daemon::m7_s425_diagnostics::ac_m7_425_6_latest",
            "kestic-daemon::m7_s425_diagnostics::ac_m7_425_7_isolated",
            "kestic-daemon::m7_s425_diagnostics::ac_m7_425_8_release",
        ],
        "unmatched heavy tests (including latest_restic, isolated_restic, and ReleaseMock) are caught"
    );
    let dup_overrides = parse_toml_overrides(
        r"
[[profile.default.overrides]]
filter = 'test(/_gui_smoke::/)'
test-group = 'gui-smoke'

[[profile.default.overrides]]
filter = 'test(/^m1_s16_i18n::/)'
test-group = 'heavy-integration'
",
    );
    let dup_tests = [
        discover_tests_in_file(
            "kestic-daemon",
            "m1_s16_i18n",
            "#[test] fn heavy() { run_isolated_test(); }\n",
        ),
        discover_tests_in_file("kestic-i18n", "m1_s16_i18n", "#[test] fn pure_unit() {}\n"),
    ]
    .concat();
    let (_, _, leaked_dups, _) = check_partitioning(&dup_overrides, &dup_tests);
    assert_eq!(
        leaked_dups,
        vec!["kestic-i18n::m1_s16_i18n::pure_unit"],
        "unqualified duplicate module sweeping kestic-i18n unit test into heavy-integration is caught"
    );
    assert!(
        stale.iter().any(|s| s.contains("ac_m6_33_1_typo")),
        "stale test-name suffix is caught: {stale:?}"
    );
    assert!(
        stale.iter().any(|s| s.contains("m9_deleted_.*")),
        "stale regex module pattern is caught: {stale:?}"
    );
    assert!(
        stale.iter().any(|s| s.contains("m9_deleted_exclusion")),
        "stale negated exclusion is caught: {stale:?}"
    );
    assert!(
        stale.iter().any(|s| s.contains("binary(wrong)")),
        "stale binary-scoped predicate is caught: {stale:?}"
    );
}

#[test]
fn nextest_guard_discovers_gui_pdeathsig_spawn_test_daemon_and_skips_deb_packaging() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let write = |rel: &str, body: &str| {
        let p = tmp.path().join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, body).expect("write synthetic test");
    };
    write(
        "gui/tests/it/sample_gui.rs",
        "#[test] fn gui_smoke() { let _ = SmokeContext; }\n",
    );
    write(
        "pdeathsig/tests/it/sample_heavy.rs",
        "#[test] fn heavy_spawn() { let _ = spawn_test_daemon(); }\n",
    );
    write(
        "pdeathsig/tests/it/sample_big_tree.rs",
        "#[test] fn heavy_big_tree() { let _ = copy_big_tree_template_repo(); }\n",
    );
    write(
        "core/tests/it/deb_packaging.rs",
        "#[test] fn top_level_deb() {}\n",
    );
    write(
        "core/tests/it/deb_packaging/sub.rs",
        "#[test] fn sub_deb() {}\n",
    );

    let tests = discover_workspace_tests_in(tmp.path());
    assert!(
        tests
            .iter()
            .any(|t| t.package == "kestic-gui" && t.module == "sample_gui" && t.is_gui),
        "kestic-gui test discovered as GUI: {tests:?}"
    );
    assert!(
        tests
            .iter()
            .any(|t| t.package == "kestic-pdeathsig" && t.module == "sample_heavy" && t.is_heavy),
        "kestic-pdeathsig test calling spawn_test_daemon discovered as heavy: {tests:?}"
    );
    assert!(
        tests.iter().any(|t| t.package == "kestic-pdeathsig"
            && t.module == "sample_big_tree"
            && t.is_heavy),
        "kestic-pdeathsig test calling copy_big_tree_template_repo discovered as heavy: {tests:?}"
    );
    assert!(
        tests.iter().all(|t| !t.module.starts_with("deb_packaging")),
        "deb_packaging.rs and submodules excluded: {tests:?}"
    );

    let overrides = parse_toml_overrides(
        "[[profile.default.overrides]]\nfilter = 'test(/^none::/)'\ntest-group = 'gui-smoke'\n\
         [[profile.default.overrides]]\nfilter = 'test(/^none::/)'\ntest-group = 'heavy-integration'\n",
    );
    let (missing_gui, missing_heavy, _, _) = check_partitioning(&overrides, &tests);
    assert_eq!(missing_gui, vec!["kestic-gui::sample_gui::gui_smoke"]);
    assert_eq!(
        missing_heavy,
        vec![
            "kestic-pdeathsig::sample_big_tree::heavy_big_tree",
            "kestic-pdeathsig::sample_heavy::heavy_spawn",
        ]
    );

    let real = discover_workspace_tests();
    assert!(
        real.iter().all(|t| t.module != "deb_packaging"),
        "real workspace excludes top-level deb_packaging.rs"
    );
}

#[test]
fn heavy_markers_drops_legacy_spawn_m3_daemon_shim() {
    assert!(
        !HEAVY_MARKERS.contains(&"spawn_m3_daemon"),
        "legacy spawn_m3_daemon marker must be removed"
    );
    assert!(
        HEAVY_MARKERS.contains(&"spawn_test_daemon"),
        "canonical spawn_test_daemon marker must remain"
    );
}
