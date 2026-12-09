// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! URL password, option secret, shell-quoted credential, and secret-keyword redaction helpers.

use crate::destination::generic::secret_by_default;

/// Shown instead of the password of an address with a login.
pub(crate) const PASSWORD_PLACEHOLDER: &str = "<password>";

/// Whether the value of a backend variable counts as a secret and stays out of a shown text.
///
/// Credentials Kestic keeps in the password store never reach the text as a value; they are read
/// through `kestic secret get` when the shell runs it. A value from the configuration counts as a
/// secret when the name of its variable holds `KEY`, `SECRET`, `TOKEN`, `PASS`, `SAS` or
/// `CREDENTIAL`, like a variable an older configuration saved with «Geheim» switched off.
pub fn counts_as_secret(name: &str) -> bool {
    secret_by_default(name)
}

/// `text` with the password of every `scheme://user:password@host` replaced.
pub fn redact_url_passwords(text: &str) -> String {
    redact_url_passwords_with(text, PASSWORD_PLACEHOLDER)
}

/// `text` with the password of every `scheme://user:password@host` replaced by `placeholder`.
///
/// Stops URL scanning at whitespace, quotes, or angle brackets so a passwordless URL followed by
/// an email address (`https://host user@example.org`) is not misparsed, while failing closed when a
/// `:` appears before `/` and a valid `@host` follows later on the line.
pub(crate) fn redact_url_passwords_with(text: &str, placeholder: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let url_end = tail
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '"' | '<' | '>' | '«' | '»' | '“' | '”' | '„' | '‹' | '›')
            })
            .unwrap_or(tail.len());
        let url_part = &tail[..url_end];
        let auth_end = url_part.find(['/', '?', '#']).unwrap_or(url_part.len());
        let authority = &url_part[..auth_end];
        let line_end = tail.find(['\n', '\r']).unwrap_or(tail.len());
        let is_ipv6_host = authority.starts_with('[') && host_len_at(authority) == authority.len();
        if !is_ipv6_host
            && let Some((userinfo, host_part)) = authority.rsplit_once('@')
            && is_valid_url_host_or_rclone_path(host_part, userinfo)
        {
            let has_later_host_on_line =
                find_valid_host_at_in_slice(&tail[auth_end..line_end]).is_some();
            if !authority.contains(':') || !has_later_host_on_line {
                let at_idx = userinfo.len();
                append_redacted_userinfo(&mut out, userinfo, placeholder);
                out.push('@');
                rest = &tail[at_idx + 1..];
                continue;
            }
        }
        if !is_ipv6_host
            && let Some((user, _after_colon)) = authority.split_once(':')
            && let Some(rel) = find_valid_host_at_in_slice(&tail[user.len() + 1..line_end])
        {
            let at_idx = user.len() + 1 + rel;
            out.push_str(user);
            out.push(':');
            out.push_str(placeholder);
            out.push('@');
            rest = &tail[at_idx + 1..];
            continue;
        }
        if auth_end == 0 {
            out.push_str(url_part);
            rest = &tail[url_end..];
        } else {
            out.push_str(&tail[..auth_end]);
            rest = &tail[auth_end..];
        }
    }
    out.push_str(rest);
    out
}

fn is_valid_url_host_or_rclone_path(host_part: &str, userinfo: &str) -> bool {
    if is_valid_url_host_port(host_part) {
        return true;
    }
    if !userinfo.contains(':') {
        return false;
    }
    if host_part
        .strip_suffix(':')
        .is_some_and(is_valid_url_host_port)
    {
        return true;
    }
    if host_part.starts_with('[') {
        return host_part
            .split_once("]:")
            .is_some_and(|(h, p)| !p.is_empty() && is_valid_url_host_port(&format!("{h}]")));
    }
    host_part
        .split_once(':')
        .is_some_and(|(h, p)| !h.is_empty() && !p.is_empty() && is_valid_url_host_port(h))
}

fn find_valid_host_at_in_slice(slice: &str) -> Option<usize> {
    let mut best = None;
    for (rel, ch) in slice.char_indices() {
        if ch != '@' {
            continue;
        }
        let after = &slice[rel + 1..];
        let host_len = host_len_at(after);
        if host_len == 0 {
            continue;
        }
        let host = &after[..host_len];
        if !is_valid_url_host_port(host) {
            continue;
        }
        let next_char = after[host_len..].chars().next();
        if next_char.is_none_or(|c| !c.is_alphanumeric() && c != '@') {
            best = Some(rel);
        }
    }
    best
}

fn is_valid_url_host_port(host_part: &str) -> bool {
    if host_part.is_empty() {
        return false;
    }
    if host_part.starts_with('[') {
        return host_len_at(host_part) == host_part.len();
    }
    if let Some((host, port)) = host_part.split_once(':') {
        !host.is_empty()
            && host_len_at(host) == host.len()
            && host.chars().any(char::is_alphanumeric)
            && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
    } else {
        host_len_at(host_part) == host_part.len()
            && (host_part.chars().any(char::is_alphabetic) || host_part.contains('.'))
    }
}

fn port_suffix_len(rest: &str) -> usize {
    let Some(digits) = rest.strip_prefix(':') else {
        return 0;
    };
    let dlen = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let valid_port_end = digits[dlen..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_alphanumeric() && !matches!(c, '_' | '-'));
    if dlen > 0 && valid_port_end {
        1 + dlen
    } else {
        0
    }
}

fn host_len_at(after: &str) -> usize {
    if after.starts_with('[')
        && let Some(close) = after.find(']')
    {
        let inner = &after[1..close];
        let (addr, zone) = match inner.split_once('%') {
            Some((a, z)) => (a, Some(z)),
            None => (inner, None),
        };
        let addr_ok = !addr.is_empty()
            && addr
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'));
        let zone_ok = zone.is_none_or(|z| {
            !z.is_empty()
                && z.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '~' | '%'))
        });
        if addr_ok && zone_ok {
            return close + 1 + port_suffix_len(&after[close + 1..]);
        }
    }
    let base_len = after
        .find(|c: char| !c.is_alphanumeric() && !matches!(c, '.' | '-' | '_'))
        .unwrap_or(after.len());
    if base_len == 0 {
        return 0;
    }
    base_len + port_suffix_len(&after[base_len..])
}

fn append_redacted_userinfo(out: &mut String, userinfo: &str, placeholder: &str) {
    out.push_str(userinfo.split_once(':').map_or(userinfo, |(user, _)| user));
    if userinfo.contains(':') {
        out.push(':');
        out.push_str(placeholder);
    }
}

/// Long unambiguous substrings matching secret option or assignment names anywhere.
const UNAMBIGUOUS_SECRET_SUBSTRINGS: [&str; 9] = [
    "password",
    "passphrase",
    "passwd",
    "secret",
    "token",
    "bearer",
    "credential",
    "signature",
    "authorization",
];

/// Short option/assignment words matched only on token/camelCase boundaries so prose words such
/// as `design`, `author`, or `kansas` stay intact.
const SECRET_WORD_TOKENS: [&str; 17] = [
    "pass",
    "pwd",
    "pw",
    "psk",
    "secret",
    "token",
    "bearer",
    "cookie",
    "key",
    "sig",
    "sas",
    "auth",
    "authorization",
    "credential",
    "password",
    "passwd",
    "passphrase",
];

/// Safe suffixes naming references, flags, or counters rather than secret values.
const SAFE_OPTION_SUFFIXES: [&str; 8] = [
    "_file", "_ref", "_refs", "_via_env", "_path", "_count", "_status", "_kind",
];

/// Exact option/config key names referring to public restic key identifiers rather than secrets.
const SAFE_KEY_ID_NAMES: [&str; 8] = [
    "key_id",
    "key_ids",
    "recovery_kit_key_id",
    "recovery_key_id",
    "daily_key_id",
    "old_daily_key_id",
    "new_daily_key_id",
    "current_key_id",
];

/// `address` with the value of every secret `name=value` option replaced by `<password>`.
pub(crate) fn redact_option_secrets(address: &str) -> String {
    redact_option_secrets_with(address, PASSWORD_PLACEHOLDER)
}

/// `text` with the value of every `name=value` option whose name looks secret replaced by
/// `placeholder`. Recognizes comma/semicolon/query/whitespace-delimited options and JSON `\"`
/// quoted values without swallowing trailing prose.
pub(crate) fn redact_option_secrets_with(text: &str, placeholder: &str) -> String {
    const STARTS: [char; 8] = [',', '?', '&', ';', ' ', '\t', '\n', '\r'];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut at_start = true;
    while !rest.is_empty() {
        let (tail, query) = if at_start {
            at_start = false;
            if let Some(pos) = rest.find(STARTS)
                && pos > 0
                && looks_like_option_prefix(&rest[..pos])
            {
                (rest, false)
            } else if let Some(pos) = rest.find(STARTS) {
                let (head, after) = rest.split_at(pos + 1);
                out.push_str(head);
                let q = matches!(head.chars().last(), Some('?' | '&'));
                (after, q)
            } else if looks_like_option_prefix(rest) {
                (rest, false)
            } else {
                out.push_str(rest);
                break;
            }
        } else if let Some(pos) = rest.find(STARTS) {
            let (head, after) = rest.split_at(pos + 1);
            out.push_str(head);
            let q = matches!(head.chars().last(), Some('?' | '&'));
            (after, q)
        } else {
            out.push_str(rest);
            break;
        };
        let end = option_end(
            tail,
            query,
            is_inside_json_string(&text[..text.len() - tail.len()]),
        );
        let (option, after) = tail.split_at(end);
        match option.split_once('=') {
            Some((name, _)) if is_secret_option(name) => {
                out.push_str(name);
                out.push('=');
                out.push_str(placeholder);
            }
            _ => out.push_str(option),
        }
        rest = after;
    }
    out
}

fn looks_like_option_prefix(segment: &str) -> bool {
    let token = segment
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '?' | '&' | ';'))
        .next()
        .unwrap_or("");
    token
        .split_once('=')
        .is_some_and(|(name, _)| is_secret_option(name))
}

/// Where the option at the start of `tail` ends: see `redact_option_secrets_with`.
fn option_end(tail: &str, query: bool, in_json: bool) -> usize {
    let Some(eq) = tail.find('=') else {
        return 0;
    };
    let name = &tail[..eq];
    if name.chars().any(char::is_whitespace)
        || (query
            && name
                .chars()
                .any(|c| matches!(c, '&' | '#' | '"' | '\'' | '\\')))
        || !is_secret_option(name)
    {
        return 0;
    }
    let value_start = eq + 1;
    let Some(value) = tail.get(value_start..) else {
        return tail.len();
    };
    if value.chars().next().is_some_and(char::is_whitespace) {
        return 0;
    }
    if let Some(rel) = quoted_value_end_with_context(value, in_json) {
        return value_start + rel;
    }
    if !query && value.starts_with('[') {
        let mut depth = 0usize;
        let mut i = 0;
        while i < value.len() {
            let slice = &value[i..];
            if let Some(qlen) = quoted_value_end_with_context(slice, in_json) {
                i += qlen;
                continue;
            }
            let Some(ch) = slice.chars().next() else {
                break;
            };
            if matches!(ch, '\n' | '\r') {
                return 0;
            }
            i += ch.len_utf8();
            if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth -= 1;
                if depth == 0 {
                    return value_start + i;
                }
            }
        }
        return 0;
    }
    for (i, ch) in value.char_indices() {
        if ch.is_whitespace() || ch == '&' {
            return value_start + i;
        }
        if query && ch == '#' {
            return value_start + i;
        }
        if !query && matches!(ch, ',' | ';' | ':' | '?') {
            return value_start + i;
        }
        if matches!(ch, '"' | '\'') && value[i + 1..].chars().next().is_none_or(is_quote_boundary) {
            return value_start + i;
        }
        if query
            && ch == '\\'
            && value[i..].starts_with("\\\"")
            && value[i + 2..]
                .chars()
                .next()
                .is_none_or(|n| n == '"' || is_quote_boundary(n))
        {
            return value_start + i;
        }
    }
    tail.len()
}

fn is_quote_boundary(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ',' | ';' | '}' | ']' | ')' | ':' | '&' | '#' | '|')
}

fn count_unescaped_quotes(s: &str) -> usize {
    let mut count = 0usize;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == '"' {
            count += 1;
        }
    }
    count
}

const SINGLE_QUOTE_ESCAPES: [&str; 4] = ["'\"'\"'", "'\\''", "'\\\"'\\\"'", "'\\\\''"];

fn count_single_quotes(s: &str) -> usize {
    let mut count = 0usize;
    let mut i = 0;
    while i < s.len() {
        let tail = &s[i..];
        if let Some(esc) = SINGLE_QUOTE_ESCAPES
            .iter()
            .find(|pat| tail.starts_with(**pat))
        {
            i += esc.len();
            continue;
        }
        let Some(ch) = tail.chars().next() else {
            break;
        };
        if ch == '\'' {
            count += 1;
        }
        i += ch.len_utf8();
    }
    count
}

fn is_json_colon_value(after_colon: &str) -> bool {
    if after_colon
        .starts_with(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '{' | '[' | '\\'))
    {
        return true;
    }
    for kw in ["true", "false", "null"] {
        if let Some(rest) = after_colon.strip_prefix(kw) {
            return rest
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || matches!(c, ',' | '}' | ']'));
        }
    }
    let num_tail = after_colon.strip_prefix('-').unwrap_or(after_colon);
    let num_len = num_tail
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(num_tail.len());
    num_len > 0
        && num_tail[num_len..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || matches!(c, ',' | '}' | ']'))
}

fn has_non_key_quoted_tail(tail: &str, q: char) -> bool {
    if !tail.starts_with([' ', '\t', ',', ';']) {
        return false;
    }
    let after_delim = tail.trim_start_matches([' ', '\t', ',', ';']);
    let seg = after_delim
        .split([',', ';', '}', ']'])
        .next()
        .unwrap_or(after_delim);
    let has_quote = if q == '\'' {
        count_non_word_single_quotes(seg) > 0
    } else {
        seg.contains(q)
    };
    has_quote && !starts_with_field_assignment(after_delim)
}

pub(crate) fn starts_with_field_assignment(s: &str) -> bool {
    let trimmed = s.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(after_q) = trimmed
        .strip_prefix('"')
        .or_else(|| trimmed.strip_prefix('\''))
    {
        let q = trimmed.chars().next().unwrap_or('"');
        if let Some(end) = after_q.find(q) {
            let after_key = after_q[end + 1..].trim_start();
            return (after_key.starts_with(':') && is_json_colon_value(&after_key[1..]))
                || after_key.starts_with('=');
        }
        return false;
    }
    let ident_len = trimmed
        .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.'))
        .unwrap_or(trimmed.len());
    ident_len > 0 && trimmed[ident_len..].trim_start().starts_with('=')
}

#[derive(Clone, Copy)]
enum ShellQuoteMode {
    Double,
    Single,
    JsonEscapedDouble,
}

fn outer_single_quote_closes(after_q: &str) -> bool {
    after_q
        .chars()
        .next()
        .is_none_or(|c| matches!(c, ' ' | '\t' | ',' | ';' | '}' | ']' | ')' | '&' | '|'))
        && count_single_quotes(after_q).is_multiple_of(2)
        && count_unescaped_quotes(after_q).is_multiple_of(2)
        && !has_non_key_quoted_tail(after_q, '\'')
}

fn outer_double_quote_closes(after_q: &str) -> bool {
    let unclosed_single_tail =
        !after_q.contains('"') && !count_single_quotes(after_q).is_multiple_of(2);
    after_q.chars().next().is_none_or(is_quote_boundary)
        && !unclosed_single_tail
        && count_unescaped_quotes(after_q).is_multiple_of(2)
        && !has_non_key_quoted_tail(after_q, '"')
}

fn double_quoted_value_end(value: &str) -> usize {
    shell_quoted_value_end(value, ShellQuoteMode::Double, false)
}

fn single_quoted_value_end_in(value: &str, json_escaped: bool) -> usize {
    shell_quoted_value_end(value, ShellQuoteMode::Single, json_escaped)
}

fn shell_quoted_value_end(value: &str, mut mode: ShellQuoteMode, json_escaped: bool) -> usize {
    let mut i = 1;
    while i < value.len() {
        let tail = &value[i..];
        let Some(ch) = tail.chars().next() else {
            break;
        };
        if matches!(ch, '\n' | '\r') {
            return i;
        }
        match mode {
            ShellQuoteMode::Double => {
                if ch == '\\' {
                    i += 1 + tail[1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                if let Some(rest) = tail.strip_prefix('"') {
                    if rest.is_empty() {
                        return i + 1;
                    }
                    let line_rest = rest.split(['\n', '\r']).next().unwrap_or(rest);
                    if rest.starts_with('"') {
                        if json_escaped || outer_double_quote_closes(&line_rest[1..]) {
                            return i + 1;
                        }
                        i += 2;
                        continue;
                    }
                    if rest.starts_with('\'') {
                        if outer_single_quote_closes(&line_rest[1..]) {
                            return i + 1;
                        }
                        mode = ShellQuoteMode::Single;
                        i += 2;
                        continue;
                    }
                    if rest.chars().next().is_some_and(is_quote_boundary)
                        && count_unescaped_quotes(line_rest).is_multiple_of(2)
                        && !has_non_key_quoted_tail(line_rest, '"')
                    {
                        return i + 1;
                    }
                }
                i += ch.len_utf8();
            }
            ShellQuoteMode::Single => {
                if json_escaped && ch == '"' {
                    return i;
                }
                if let Some(esc) = SINGLE_QUOTE_ESCAPES
                    .iter()
                    .find(|pat| tail.starts_with(**pat))
                {
                    i += esc.len();
                    continue;
                }
                if let Some(rest) = tail.strip_prefix('\'') {
                    if rest.is_empty() {
                        return i + 1;
                    }
                    let raw_line_rest = rest.split(['\n', '\r']).next().unwrap_or(rest);
                    let line_rest = if json_escaped {
                        &raw_line_rest[..find_unescaped_json_string_end(raw_line_rest)]
                    } else {
                        raw_line_rest
                    };
                    if rest.starts_with('\'') {
                        if outer_single_quote_closes(&line_rest[1..]) {
                            return i + 1;
                        }
                        i += 2;
                        continue;
                    }
                    if rest.starts_with('"') {
                        if json_escaped || outer_double_quote_closes(&line_rest[1..]) {
                            return i + 1;
                        }
                        mode = ShellQuoteMode::Double;
                        i += 2;
                        continue;
                    }
                    if let Some(after_esc) = rest.strip_prefix("\\\"") {
                        let line_after = line_rest.strip_prefix("\\\"").unwrap_or(after_esc);
                        if line_after
                            .chars()
                            .next()
                            .is_none_or(|c| c == '"' || is_quote_boundary(c))
                            && count_single_quotes(line_after).is_multiple_of(2)
                        {
                            return i + 1;
                        }
                        mode = ShellQuoteMode::JsonEscapedDouble;
                        i += 3;
                        continue;
                    }
                    if let Some(after_esc) = rest.strip_prefix("\\'") {
                        i += 3;
                        if after_esc.chars().next().is_none_or(is_quote_boundary) {
                            return i;
                        }
                        continue;
                    }
                    let quote_count = if json_escaped {
                        count_non_word_single_quotes(line_rest)
                    } else {
                        count_single_quotes(line_rest)
                    };
                    if rest
                        .chars()
                        .next()
                        .is_some_and(|c| matches!(c, '"' | '\\') || is_quote_boundary(c))
                        && quote_count.is_multiple_of(2)
                        && !has_non_key_quoted_tail(line_rest, '\'')
                    {
                        return i + 1;
                    }
                }
                i += ch.len_utf8();
            }
            ShellQuoteMode::JsonEscapedDouble => {
                if ch == '"' {
                    return i;
                }
                if tail.starts_with("\\\\") {
                    i += 2;
                    continue;
                }
                if let Some(rest) = tail.strip_prefix("\\\"") {
                    if let Some(after_sq) = rest.strip_prefix('\'') {
                        let line_after = after_sq.split(['\n', '\r']).next().unwrap_or(after_sq);
                        if !outer_single_quote_closes(line_after) {
                            mode = ShellQuoteMode::Single;
                            i += 3;
                            continue;
                        }
                    }
                    return consume_concatenated_shell_tail(value, i + 2, true);
                }
                i += ch.len_utf8();
            }
        }
    }
    value.len()
}

/// Finds the closing triple quote of a TOML multi-line basic (`"""`) or literal (`'''`) string.
pub(crate) fn find_multiline_close(slice: &str, delim: &str) -> Option<usize> {
    let mut i = 0;
    while i < slice.len() {
        let rest = &slice[i..];
        if delim == "\"\"\"" && rest.starts_with('\\') {
            i += 1;
            if let Some(ch) = slice[i..].chars().next() {
                i += ch.len_utf8();
            }
            continue;
        }
        if rest.starts_with(delim) {
            return Some(i + delim.len());
        }
        let ch = rest.chars().next()?;
        i += ch.len_utf8();
    }
    None
}

/// Finds the end of the enclosing JSON-escaped string (before an unescaped `"` or line break).
pub(crate) fn find_unescaped_json_string_end(after: &str) -> usize {
    let bytes = after.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let mut bs = 1;
            while bytes.get(i + bs) == Some(&b'\\') {
                bs += 1;
            }
            if bytes.get(i + bs) == Some(&b'"') {
                if bs.is_multiple_of(2) {
                    return i + bs;
                }
                i += bs + 1;
                continue;
            }
            i += bs;
            if bs % 2 == 1
                && let Some(ch) = after[i..].chars().next()
            {
                i += ch.len_utf8();
            }
            continue;
        }
        if matches!(bytes[i], b'"' | b'\n' | b'\r') {
            return i;
        }
        let Some(ch) = after[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
    after.len()
}

/// Finds the closing triple quote of a JSON-escaped multi-line basic string (`\"\"\"`).
pub(crate) fn find_json_escaped_multiline_close(slice: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let mut bs = 1;
            while bytes.get(i + bs) == Some(&b'\\') {
                bs += 1;
            }
            if bytes.get(i + bs) == Some(&b'"') {
                if bs.is_multiple_of(2) {
                    return None;
                }
                let toml_bs = (bs - 1) / 2;
                if toml_bs.is_multiple_of(2) && slice[i + bs - 1..].starts_with("\\\"\\\"\\\"") {
                    return Some(i + bs + 5);
                }
                i += bs + 1;
                continue;
            }
            i += bs;
            if bs % 2 == 1
                && let Some(ch) = slice[i..].chars().next()
            {
                i += ch.len_utf8();
            }
            continue;
        }
        if matches!(bytes[i], b'"' | b'\n' | b'\r') {
            return None;
        }
        let ch = slice[i..].chars().next()?;
        i += ch.len_utf8();
    }
    None
}

fn is_word_internal_apostrophe(bytes: &[u8], i: usize) -> bool {
    i > 0
        && bytes[i - 1].is_ascii_alphanumeric()
        && bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric)
}

fn count_non_word_single_quotes(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut count = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let tail = &s[i..];
        if let Some(esc) = SINGLE_QUOTE_ESCAPES
            .iter()
            .find(|pat| tail.starts_with(**pat))
        {
            i += esc.len();
            continue;
        }
        if bytes[i] == b'\'' && !is_word_internal_apostrophe(bytes, i) {
            count += 1;
        }
        i += 1;
    }
    count
}

/// Whether `prefix` (on the current line, immediately before a token) sits inside an open
/// JSON/double-quoted string (an unclosed unescaped `"` outside shell single-quoted spans).
pub(crate) fn is_inside_json_string(prefix: &str) -> bool {
    let line_prefix = prefix.rsplit(['\n', '\r']).next().unwrap_or(prefix);
    let bytes = line_prefix.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut in_ansi_single = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else if in_ansi_single {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'\'' {
                in_ansi_single = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if b == b'\\' {
            i += 2;
            continue;
        } else if b == b'$' && bytes.get(i + 1) == Some(&b'\'') {
            in_ansi_single = true;
            i += 2;
            continue;
        } else if b == b'"' {
            in_double = true;
        } else if b == b'\''
            && !is_word_internal_apostrophe(bytes, i)
            && bytes[i + 1..].contains(&b'\'')
        {
            in_single = true;
        }
        i += 1;
    }
    in_double
}

/// Byte length of a single ANSI-C `$'...'` segment at the start of `value` (`\` escapes the next
/// character; when `json_escaped` is true, `\\'` (`bs % 4 == 2`) is a JSON-escaped apostrophe
/// and an unescaped `"` ends the enclosing JSON string).
fn ansi_c_span_end(value: &str, json_escaped: bool) -> usize {
    let bytes = value.as_bytes();
    let mut i = 2;
    while i < bytes.len() {
        let b = bytes[i];
        if matches!(b, b'\n' | b'\r') || (json_escaped && b == b'"') {
            return i;
        }
        if b == b'\\' {
            let mut bs = 1;
            while bytes.get(i + bs) == Some(&b'\\') {
                bs += 1;
            }
            if bytes.get(i + bs) == Some(&b'\'') {
                let escaped_quote = if json_escaped {
                    bs % 2 == 1 || bs % 4 == 2
                } else {
                    bs % 2 == 1
                };
                if escaped_quote {
                    i += bs + 1;
                    continue;
                }
                return i + bs + 1;
            }
            i += bs;
            if bs % 2 == 1
                && let Some(next) = value[i..].chars().next()
            {
                if matches!(next, '\n' | '\r') {
                    return i;
                }
                i += next.len_utf8();
            }
            continue;
        }
        if b == b'\'' {
            return i + 1;
        }
        let Some(ch) = value[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
    value.len()
}

/// Extends `pos` across any immediately concatenated shell-word segments (unquoted text, `'...'`,
/// `"..."`, `$'...'`, or JSON-escaped `\"...\"`) up to a token boundary, line break, or enclosing
/// JSON string end.
fn consume_concatenated_shell_tail(value: &str, mut pos: usize, json_escaped: bool) -> usize {
    while pos < value.len() {
        let rest = &value[pos..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if matches!(ch, '\n' | '\r') || (json_escaped && ch == '"') || is_quote_boundary(ch) {
            break;
        }
        if rest.starts_with("$'") {
            pos += ansi_c_span_end(rest, json_escaped);
        } else if json_escaped && rest.starts_with("\\\"") {
            pos += json_escaped_double_span_end(rest);
        } else if ch == '\'' {
            pos += single_quoted_value_end_in(rest, json_escaped);
        } else if ch == '"' {
            pos += double_quoted_value_end(rest);
        } else {
            pos += ch.len_utf8();
        }
    }
    pos
}

fn ansi_c_quoted_value_end_in(value: &str, json_escaped: bool) -> usize {
    let span = ansi_c_span_end(value, json_escaped);
    consume_concatenated_shell_tail(value, span, json_escaped)
}

fn json_escaped_double_span_end(value: &str) -> usize {
    let bytes = value.as_bytes();
    let mut i = 2;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' || b == b'"' {
            return i;
        }
        if b == b'\\' {
            let mut bs = 1;
            while bytes.get(i + bs) == Some(&b'\\') {
                bs += 1;
            }
            if bytes.get(i + bs) == Some(&b'"') {
                match bs % 4 {
                    1 => {
                        let after_pos = i + bs + 1;
                        if value[after_pos..].starts_with('\'') {
                            let line_after = value[after_pos + 1..]
                                .split(['\n', '\r'])
                                .next()
                                .unwrap_or(&value[after_pos + 1..]);
                            if !outer_single_quote_closes(line_after) {
                                return after_pos
                                    + single_quoted_value_end_in(&value[after_pos..], true);
                            }
                        }
                        return after_pos;
                    }
                    3 => {
                        i += bs + 1;
                        continue;
                    }
                    _ => return i + bs,
                }
            }
            i += bs;
            if bs % 2 == 1
                && let Some(ch) = value[i..].chars().next()
            {
                i += ch.len_utf8();
            }
            continue;
        }
        let Some(ch) = value[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
    value.len()
}

/// Byte length of a `\"\"\"...\"\"\"`, `"""..."""`, `'''...'''`, `\"...\"`, `$'...'`, `"..."`, or
/// `'...'` quoted value at the start of `value`, if any.
pub(crate) fn quoted_value_end(value: &str) -> Option<usize> {
    quoted_value_end_with_context(value, false)
}

/// Like [`quoted_value_end`], using exact `json_escaped` context for `$'...'` and `'...'` values
/// inside JSON strings.
pub(crate) fn quoted_value_end_with_context(value: &str, json_escaped: bool) -> Option<usize> {
    if let Some(after) = value.strip_prefix("\\\"\\\"\\\"") {
        if let Some(close_end) = find_json_escaped_multiline_close(after) {
            return Some(6 + close_end);
        }
        return Some(6 + find_unescaped_json_string_end(after));
    }
    if let Some(after) = value.strip_prefix("\"\"\"") {
        return Some(find_multiline_close(after, "\"\"\"").map_or(value.len(), |c| 3 + c));
    }
    if let Some(after) = value.strip_prefix("'''") {
        return Some(find_multiline_close(after, "'''").map_or(value.len(), |c| 3 + c));
    }
    if value.starts_with("\\\"") {
        let span = json_escaped_double_span_end(value);
        return Some(consume_concatenated_shell_tail(value, span, true));
    }
    if value.starts_with("$'") {
        return Some(ansi_c_quoted_value_end_in(value, json_escaped));
    }
    if value.starts_with('"') {
        return Some(double_quoted_value_end(value));
    }
    if value.starts_with('\'') {
        return Some(single_quoted_value_end_in(value, json_escaped));
    }
    None
}

/// Splits `name` on punctuation (`_`, `-`, `.`) and camelCase transitions into lowercase tokens.
fn split_identifier_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower_or_digit = false;
    for ch in name.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower_or_digit = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower_or_digit && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
        prev_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Returns true when `name` names a credential/secret without false-matching words like
/// `design`, `author`, or `kansas`.
pub(crate) fn has_secret_keyword(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "restic_password_command" || SAFE_KEY_ID_NAMES.contains(&lower.as_str()) {
        return false;
    }
    if SAFE_OPTION_SUFFIXES.iter().any(|suf| lower.ends_with(suf)) {
        return false;
    }
    if UNAMBIGUOUS_SECRET_SUBSTRINGS
        .iter()
        .any(|part| lower.contains(part))
    {
        return true;
    }
    if trimmed.bytes().any(|b| b.is_ascii_uppercase())
        && !trimmed.bytes().any(|b| b.is_ascii_lowercase())
        && secret_by_default(trimmed)
    {
        return true;
    }
    let words = split_identifier_words(trimmed);
    words
        .iter()
        .any(|word| SECRET_WORD_TOKENS.contains(&word.as_str()))
}

fn is_secret_option(name: &str) -> bool {
    has_secret_keyword(name)
}
