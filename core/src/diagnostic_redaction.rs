// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared log, URL, option, assignment, and multiline configuration/JSON redaction pipeline.

use crate::diagnostics::DIAGNOSTIC_REDACTED;
use crate::keys::recovery_kit::redact_recovery_passphrases;
use crate::restic::redact_secrets;
use crate::restic::redaction::{
    counts_as_secret, find_json_escaped_multiline_close, find_multiline_close,
    find_unescaped_json_string_end, has_secret_keyword, is_inside_json_string, quoted_value_end,
    quoted_value_end_with_context, redact_option_secrets_with, redact_url_passwords_with,
    starts_with_field_assignment,
};

/// Passes `text` through the shared log redaction pipeline and structural redaction rules.
pub fn redact_diagnostic_text(text: &str, secrets: &[&str]) -> String {
    let step1 = redact_secrets(text, secrets);
    let step2 = redact_url_passwords_with(&step1, DIAGNOSTIC_REDACTED);
    let step3 = redact_option_secrets_with(&step2, DIAGNOSTIC_REDACTED);
    let step4 = redact_recovery_passphrases(&step3, DIAGNOSTIC_REDACTED);
    redact_secret_assignments_and_auth(&step4)
}

fn redact_secret_assignments_and_auth(text: &str) -> String {
    redact_secret_assignments_and_auth_with(text, false)
}

#[derive(Clone, Copy)]
enum MultilineState {
    Quote(&'static str),
    BracketArray {
        depth: usize,
        inner_quote: Option<&'static str>,
    },
}

pub(crate) fn ends_with_escaped_delimiter(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() >= 2
        && b[b.len() - 2] == b'\\'
        && matches!(b[b.len() - 1], b'n' | b'r' | b't' | b'b' | b'f' | b'0')
    {
        return true;
    }
    if b.len() >= 4
        && &b[b.len() - 4..b.len() - 2] == b"\\x"
        && b[b.len() - 2..].iter().all(u8::is_ascii_hexdigit)
    {
        return true;
    }
    b.len() >= 6
        && &b[b.len() - 6..b.len() - 4] == b"\\u"
        && b[b.len() - 4..].iter().all(u8::is_ascii_hexdigit)
}

fn tail_starts_with_true_keyword(val_tail: &str) -> bool {
    val_tail.strip_prefix("true").is_some_and(|rest| {
        rest.chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
    })
}

fn line_sets_secret_true(trimmed: &str) -> bool {
    for (eq_idx, _) in trimmed.match_indices('=') {
        if extract_key_before_eq(&trimmed[..eq_idx])
            .is_some_and(|k| k.eq_ignore_ascii_case("secret"))
            && tail_starts_with_true_keyword(trimmed[eq_idx + 1..].trim_start())
        {
            return true;
        }
    }
    false
}

fn enclosing_braces(line: &str, pos: usize) -> Option<&str> {
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let slice = &line[i..];
        if let Some(qlen) = quoted_value_end(slice) {
            if i < pos && pos < i + qlen {
                i += if slice.starts_with("\\\"") { 2 } else { 1 };
            } else {
                i += qlen;
            }
            continue;
        }
        let Some(ch) = slice.chars().next() else {
            break;
        };
        if ch == '{' {
            stack.push(i);
        } else if ch == '}'
            && let Some(open) = stack.pop()
            && open < pos
            && pos <= i
        {
            return Some(&line[open..=i]);
        }
        i += ch.len_utf8();
    }
    stack
        .last()
        .copied()
        .filter(|&open| open < pos)
        .map(|open| &line[open..])
}

fn object_marks_value_secret(line: &str, pos: usize) -> bool {
    let Some(obj) = enclosing_braces(line, pos) else {
        return false;
    };
    let inner = obj.strip_prefix('{').unwrap_or(obj);
    let inner = inner.strip_suffix('}').unwrap_or(inner);
    let mut cursor = 0;
    while let Some(rel) = inner[cursor..].find([':', '=']) {
        let sep = cursor + rel;
        let trimmed_lhs = inner[cursor..sep].trim_end_matches([' ', '\t']);
        let rhs = inner[sep + 1..].trim_start_matches([' ', '\t']);
        let key = if inner.as_bytes()[sep] == b':' {
            extract_quoted_key(trimmed_lhs)
        } else {
            extract_key_before_eq(trimmed_lhs)
        };
        if let Some(k) = key {
            if k.eq_ignore_ascii_case("name")
                && extract_first_quoted_string(rhs).is_some_and(counts_as_secret)
            {
                return true;
            }
            if k.eq_ignore_ascii_case("secret") && tail_starts_with_true_keyword(rhs) {
                return true;
            }
        }
        cursor = sep + 1;
    }
    false
}

fn advance_bracket_depth(
    line: &str,
    mut depth: usize,
    mut inner_quote: Option<&'static str>,
) -> Result<usize, (usize, Option<&'static str>)> {
    let mut i = 0;
    while i < line.len() {
        if let Some(delim) = inner_quote {
            if let Some(close_end) = find_multiline_close(&line[i..], delim) {
                i += close_end;
                inner_quote = None;
                continue;
            }
            return Err((depth, Some(delim)));
        }
        let slice = &line[i..];
        if let Some(delim) = if slice.starts_with("\"\"\"") {
            Some("\"\"\"")
        } else if slice.starts_with("'''") {
            Some("'''")
        } else {
            None
        } {
            if let Some(close_end) = find_multiline_close(&slice[3..], delim) {
                i += 3 + close_end;
                continue;
            }
            return Err((depth, Some(delim)));
        }
        if let Some(qlen) = quoted_value_end(slice) {
            i += qlen;
            continue;
        }
        let Some(ch) = slice.chars().next() else {
            break;
        };
        if ch == '#' {
            break;
        }
        i += ch.len_utf8();
        if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Ok(i);
            }
        }
    }
    Err((depth, inner_quote))
}

fn strip_toml_comment(line: &str) -> &str {
    let mut i = 0;
    while i < line.len() {
        let slice = &line[i..];
        if let Some(qlen) = quoted_value_end(slice) {
            i += qlen;
            continue;
        }
        let Some(ch) = slice.chars().next() else {
            break;
        };
        if ch == '#' {
            return &line[..i];
        }
        i += ch.len_utf8();
    }
    line
}

fn is_toml_section_header(trimmed: &str) -> bool {
    let head = strip_toml_comment(trimmed).trim_end();
    head.starts_with('[') && head.ends_with(']') && !head.contains('=')
}

fn line_marks_colon_env_secret(line: &str) -> bool {
    for (colon_idx, _) in line.match_indices(':') {
        let lhs = line[..colon_idx].trim_end_matches([' ', '\t']);
        let rhs = line[colon_idx + 1..].trim_start_matches([' ', '\t']);
        if let Some(key) = extract_quoted_key(lhs) {
            if key.eq_ignore_ascii_case("name")
                && extract_first_quoted_string(rhs).is_some_and(counts_as_secret)
            {
                return true;
            }
            if key.eq_ignore_ascii_case("secret") && tail_starts_with_true_keyword(rhs) {
                return true;
            }
        }
    }
    false
}

fn update_toml_block_state(
    line: &str,
    mut in_quote: Option<&'static str>,
    mut bracket_depth: usize,
) -> (Option<&'static str>, usize) {
    let mut i = 0;
    while i < line.len() {
        if let Some(delim) = in_quote {
            if let Some(close_end) = find_multiline_close(&line[i..], delim) {
                i += close_end;
                in_quote = None;
                continue;
            }
            return (Some(delim), bracket_depth);
        }
        let slice = &line[i..];
        if let Some(delim) = if slice.starts_with("\"\"\"") {
            Some("\"\"\"")
        } else if slice.starts_with("'''") {
            Some("'''")
        } else {
            None
        } {
            in_quote = Some(delim);
            i += 3;
            continue;
        }
        if let Some(qlen) = quoted_value_end(slice) {
            i += qlen;
            continue;
        }
        let Some(ch) = slice.chars().next() else {
            break;
        };
        if ch == '#' {
            break;
        }
        i += ch.len_utf8();
        if ch == '[' {
            bracket_depth += 1;
        } else if ch == ']' {
            bracket_depth = bracket_depth.saturating_sub(1);
        }
    }
    (in_quote, bracket_depth)
}

fn segment_marks_env_secret(seg: &str) -> bool {
    line_marks_colon_env_secret(seg)
        || line_has_secret_toml_env_name(seg)
        || line_sets_secret_true(seg)
}

fn trim_toml_line_backslash<'a>(s: &'a str, delim: &str) -> (&'a str, bool) {
    if delim == "\"\"\""
        && let Some(stripped) = s.trim_end().strip_suffix('\\')
    {
        return (stripped, true);
    }
    (s, false)
}

fn collect_multiline_env_name_secret(block: &[&str], start_line: usize, eq_idx: usize) -> bool {
    let rhs = block[start_line][eq_idx + 1..].trim_start();
    let delim = if rhs.starts_with("\"\"\"") {
        "\"\"\""
    } else if rhs.starts_with("'''") {
        "'''"
    } else {
        return false;
    };
    if find_multiline_close(&rhs[3..], delim).is_some() {
        return false;
    }
    let (first_part, mut had_cont) = trim_toml_line_backslash(&rhs[3..], delim);
    let mut name_buf = String::from(first_part);
    for raw in &block[start_line + 1..] {
        if !had_cont && !name_buf.is_empty() {
            name_buf.push('\n');
        }
        if let Some(close_end) = find_multiline_close(raw, delim) {
            let before_close = &raw[..close_end - delim.len()];
            let (part, _) = trim_toml_line_backslash(before_close, delim);
            name_buf.push_str(part);
            break;
        }
        let (part, cont) = trim_toml_line_backslash(raw, delim);
        name_buf.push_str(part);
        had_cont = cont;
    }
    counts_as_secret(name_buf.trim())
}

fn toml_block_has_secret_marker(block: &[&str]) -> bool {
    let mut in_quote = None;
    for (idx, line) in block.iter().enumerate() {
        let t = line.trim();
        if line_has_secret_toml_env_name(t) || line_sets_secret_true(t) {
            return true;
        }
        if in_quote.is_none() {
            for (eq_idx, _) in line.match_indices('=') {
                if extract_key_before_eq(&line[..eq_idx]) == Some("name")
                    && collect_multiline_env_name_secret(block, idx, eq_idx)
                {
                    return true;
                }
            }
        }
        (in_quote, _) = update_toml_block_state(line, in_quote, 0);
    }
    false
}

fn mark_toml_secret_blocks(lines: &[&str], secret: &mut [bool]) {
    let mut start = 0usize;
    while start < lines.len() {
        let trimmed_start = lines[start].trim();
        let is_section = is_toml_section_header(trimmed_start);
        if !is_section
            && (trimmed_start.is_empty()
                || (trimmed_start.starts_with('{') && !trimmed_start.contains('='))
                || trimmed_start == "[")
        {
            start += 1;
            continue;
        }
        let (mut in_quote, mut bracket_depth) = update_toml_block_state(lines[start], None, 0);
        let mut end = start + 1;
        while end < lines.len() {
            if in_quote.is_none() && bracket_depth == 0 {
                let t = lines[end].trim();
                if is_toml_section_header(t)
                    || (t.starts_with('{') && !t.contains('='))
                    || t == "["
                    || (!is_section && t.is_empty())
                {
                    break;
                }
            }
            (in_quote, bracket_depth) =
                update_toml_block_state(lines[end], in_quote, bracket_depth);
            end += 1;
        }
        let single_line_multi_inline =
            end == start + 1 && !is_section && lines[start].match_indices("[[").count() > 1;
        if !single_line_multi_inline && toml_block_has_secret_marker(&lines[start..end]) {
            secret[start..end].fill(true);
        }
        start = end;
    }
}

fn finish_brace_segment(seg: &str, stack: &mut [(usize, bool)], line_frames: &mut Vec<usize>) {
    if let Some((id, has_marker)) = stack.last_mut() {
        if seg.contains([':', '=']) {
            line_frames.push(*id);
        }
        if segment_marks_env_secret(seg) {
            *has_marker = true;
        }
    }
}

fn mark_json_secret_braces(lines: &[&str], secret: &mut [bool]) {
    let mut stack: Vec<(usize, bool)> = Vec::new();
    let mut secret_ids: Vec<usize> = Vec::new();
    let mut line_frames: Vec<Vec<usize>> = vec![Vec::new(); lines.len()];
    let mut next_id = 0usize;
    let mut in_multiline: Option<&'static str> = None;
    for (idx, line) in lines.iter().enumerate() {
        let mut seg_start = 0usize;
        let mut i = 0usize;
        while i < line.len() {
            if let Some(delim) = in_multiline {
                if let Some(close_end) = find_multiline_close(&line[i..], delim) {
                    i += close_end;
                    in_multiline = None;
                    continue;
                }
                break;
            }
            let slice = &line[i..];
            if let Some(delim) = if slice.starts_with("\"\"\"") {
                Some("\"\"\"")
            } else if slice.starts_with("'''") {
                Some("'''")
            } else {
                None
            } {
                if let Some(close_end) = find_multiline_close(&slice[3..], delim) {
                    i += 3 + close_end;
                } else {
                    in_multiline = Some(delim);
                    break;
                }
                continue;
            }
            if let Some(qlen) = quoted_value_end(slice) {
                i += qlen;
                continue;
            }
            let Some(ch) = slice.chars().next() else {
                break;
            };
            if ch == '{' {
                finish_brace_segment(&line[seg_start..i], &mut stack, &mut line_frames[idx]);
                stack.push((next_id, false));
                next_id += 1;
                seg_start = i + 1;
            } else if ch == '}' {
                finish_brace_segment(&line[seg_start..i], &mut stack, &mut line_frames[idx]);
                if let Some((id, has_marker)) = stack.pop()
                    && has_marker
                {
                    secret_ids.push(id);
                }
                seg_start = i + 1;
            }
            i += ch.len_utf8();
        }
        if in_multiline.is_none() {
            finish_brace_segment(&line[seg_start..], &mut stack, &mut line_frames[idx]);
        }
    }
    for (id, has_marker) in stack {
        if has_marker {
            secret_ids.push(id);
        }
    }
    for (idx, frames) in line_frames.into_iter().enumerate() {
        if frames.iter().any(|id| secret_ids.contains(id)) {
            secret[idx] = true;
        }
    }
}

fn compute_secret_env_lines(lines: &[&str], treat_value_as_secret: bool) -> Vec<bool> {
    if treat_value_as_secret {
        return vec![true; lines.len()];
    }
    let mut secret = vec![false; lines.len()];
    mark_toml_secret_blocks(lines, &mut secret);
    mark_json_secret_braces(lines, &mut secret);
    secret
}

pub(crate) fn redact_secret_assignments_and_auth_with(
    text: &str,
    treat_value_as_secret: bool,
) -> String {
    let chunks: Vec<&str> = text.split_inclusive('\n').collect();
    let lines: Vec<&str> = chunks
        .iter()
        .map(|chunk| chunk.strip_suffix('\n').unwrap_or(chunk))
        .collect();
    let line_env_secret = compute_secret_env_lines(&lines, treat_value_as_secret);
    let mut out = String::with_capacity(text.len());
    let mut multiline_state: Option<MultilineState> = None;
    for (idx, (&chunk, &line)) in chunks.iter().zip(&lines).enumerate() {
        let nl = if chunk.ends_with('\n') { "\n" } else { "" };
        let env_secret = line_env_secret[idx];
        if let Some(state) = multiline_state {
            let close_info = match state {
                MultilineState::Quote(delim) => {
                    find_multiline_close(line, delim).map(|c| (delim, c))
                }
                MultilineState::BracketArray { depth, inner_quote } => {
                    match advance_bracket_depth(line, depth, inner_quote) {
                        Ok(close_end) => Some(("]", close_end)),
                        Err((next_depth, next_quote)) => {
                            multiline_state = Some(MultilineState::BracketArray {
                                depth: next_depth,
                                inner_quote: next_quote,
                            });
                            None
                        }
                    }
                }
            };
            if let Some((close_token, close_end)) = close_info {
                let rest = &line[close_end..];
                let (redacted_rest, reopened) =
                    redact_line_with_multiline(rest, treat_value_as_secret, env_secret);
                out.push_str(close_token);
                out.push_str(&redacted_rest);
                out.push_str(nl);
                multiline_state = reopened;
            }
            continue;
        }
        let (redacted_line, opened_multiline) =
            redact_line_with_multiline(line, treat_value_as_secret, env_secret);
        out.push_str(&redacted_line);
        multiline_state = opened_multiline;
        out.push_str(nl);
    }
    out
}

fn redact_line_with_multiline(
    line: &str,
    treat_value_as_secret: bool,
    env_secret: bool,
) -> (String, Option<MultilineState>) {
    if let Some((lhs_end, state)) =
        opens_unclosed_multiline(line, treat_value_as_secret, env_secret)
    {
        let redacted_lhs =
            redact_assignment_line(&line[..lhs_end], treat_value_as_secret, env_secret);
        let open_token = match state {
            MultilineState::Quote(delim) => delim,
            MultilineState::BracketArray { .. } => "[",
        };
        return (
            format!("{redacted_lhs}{open_token}{DIAGNOSTIC_REDACTED}"),
            Some(state),
        );
    }
    (
        redact_assignment_line(line, treat_value_as_secret, env_secret),
        None,
    )
}

fn unclosed_rhs_state(rhs: &str) -> Option<MultilineState> {
    if let Some(delim) = if rhs.starts_with("\"\"\"") {
        Some("\"\"\"")
    } else if rhs.starts_with("'''") {
        Some("'''")
    } else {
        None
    } && find_multiline_close(&rhs[delim.len()..], delim).is_none()
    {
        return Some(MultilineState::Quote(delim));
    }
    if rhs.starts_with('[')
        && let Err((depth, inner_quote)) = advance_bracket_depth(rhs, 0, None)
        && depth > 0
    {
        return Some(MultilineState::BracketArray { depth, inner_quote });
    }
    None
}

fn opens_unclosed_multiline(
    line: &str,
    treat_value_as_secret: bool,
    env_secret: bool,
) -> Option<(usize, MultilineState)> {
    let mut best: Option<(usize, MultilineState)> = None;
    let mut colon_env_secret = env_secret;
    for (colon_idx, _) in line.match_indices(':') {
        let lhs = line[..colon_idx].trim_end_matches([' ', '\t']);
        let rhs = line[colon_idx + 1..].trim_start_matches([' ', '\t']);
        if lhs.contains('{') {
            colon_env_secret = env_secret;
        }
        let is_secret = if let Some(key) = extract_quoted_key(lhs) {
            if key.eq_ignore_ascii_case("name")
                && let Some(var_name) = extract_first_quoted_string(rhs)
            {
                colon_env_secret = treat_value_as_secret || counts_as_secret(var_name);
            }
            if key.eq_ignore_ascii_case("secret") && tail_starts_with_true_keyword(rhs) {
                colon_env_secret = true;
            }
            let eff = colon_env_secret || object_marks_value_secret(line, colon_idx);
            key.eq_ignore_ascii_case("authorization") || is_assignment_secret_key(key, eff)
        } else if is_unquoted_authorization_lhs(lhs) {
            true
        } else if !line[colon_idx + 1..].starts_with("//")
            && let Some(key) = extract_key_before_eq(lhs)
        {
            let eff = colon_env_secret || object_marks_value_secret(line, colon_idx);
            is_assignment_secret_key(key, eff)
        } else {
            false
        };
        if is_secret && let Some(state) = unclosed_rhs_state(rhs) {
            best = Some((line.len() - rhs.len(), state));
            break;
        }
    }
    let mut eq_env_secret = env_secret;
    for (eq_idx, _) in line.match_indices('=') {
        let Some(key) = extract_key_before_eq(&line[..eq_idx]) else {
            continue;
        };
        let rhs = line[eq_idx + 1..].trim_start();
        if line[..eq_idx].contains('{') || line[..eq_idx].contains("[[") {
            eq_env_secret = env_secret;
        }
        if key == "name"
            && let Some(var_name) = extract_first_quoted_string(rhs)
        {
            eq_env_secret = treat_value_as_secret || counts_as_secret(var_name);
        }
        if key.eq_ignore_ascii_case("secret") && tail_starts_with_true_keyword(rhs) {
            eq_env_secret = true;
        }
        let eff = eq_env_secret
            || object_marks_value_secret(line, eq_idx)
            || inline_toml_section_marks_secret(line, eq_idx);
        if is_assignment_secret_key(key, eff)
            && let Some(state) = unclosed_rhs_state(rhs)
        {
            let lhs_end = line.len() - rhs.len();
            if best.is_none_or(|(prev, _)| lhs_end < prev) {
                best = Some((lhs_end, state));
            }
            break;
        }
    }
    best
}

fn extract_first_quoted_string(rhs: &str) -> Option<&str> {
    if let Some(after) = rhs.strip_prefix("\\\"\\\"\\\"")
        && let Some(end) = after.find("\\\"\\\"\\\"")
    {
        return Some(&after[..end]);
    }
    if let Some(after) = rhs.strip_prefix("\"\"\"")
        && let Some(end) = after.find("\"\"\"")
    {
        return Some(&after[..end]);
    }
    if let Some(after) = rhs.strip_prefix("'''")
        && let Some(end) = after.find("'''")
    {
        return Some(&after[..end]);
    }
    if let Some(after) = rhs.strip_prefix("\\\"")
        && let Some(end) = after.find("\\\"")
    {
        return Some(&after[..end]);
    }
    if let Some(after) = rhs.strip_prefix('"')
        && let Some(end) = after.find('"')
    {
        return Some(&after[..end]);
    }
    if let Some(after) = rhs.strip_prefix('\'')
        && let Some(end) = after.find('\'')
    {
        return Some(&after[..end]);
    }
    None
}

fn line_has_secret_toml_env_name(trimmed: &str) -> bool {
    for (eq_idx, _) in trimmed.match_indices('=') {
        if extract_key_before_eq(&trimmed[..eq_idx]) != Some("name") {
            continue;
        }
        let rhs = trimmed[eq_idx + 1..].trim_start();
        if extract_first_quoted_string(rhs).is_some_and(counts_as_secret) {
            return true;
        }
    }
    false
}

fn inline_toml_section_marks_secret(line: &str, pos: usize) -> bool {
    if enclosing_braces(line, pos).is_some() {
        return false;
    }
    let Some(sec_start) = line[..pos].rfind("[[") else {
        return false;
    };
    let sec_end = line[pos..].find("[[").map_or(line.len(), |rel| pos + rel);
    let seg = &line[sec_start..sec_end];
    line_has_secret_toml_env_name(seg) || line_sets_secret_true(seg)
}

fn is_unquoted_authorization_lhs(prefix: &str) -> bool {
    let t = prefix.trim_end_matches([' ', '\t']);
    let len = "authorization".len();
    let Some(start) = t.len().checked_sub(len) else {
        return false;
    };
    let Some(tail) = t.get(start..) else {
        return false;
    };
    tail.eq_ignore_ascii_case("authorization")
        && (ends_with_escaped_delimiter(&t[..start])
            || t[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_'))
}

fn redacted_bracket_array(val_tail: &str) -> (String, usize) {
    let mut depth = 0usize;
    let mut i = 0;
    while i < val_tail.len() {
        let slice = &val_tail[i..];
        if let Some(qlen) = quoted_value_end(slice) {
            i += qlen;
            continue;
        }
        let Some(ch) = slice.chars().next() else {
            break;
        };
        i += ch.len_utf8();
        if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                if i <= 2 {
                    return (String::new(), 0);
                }
                return (format!("[{DIAGNOSTIC_REDACTED}]"), i);
            }
        }
    }
    if val_tail.len() <= 1 {
        (String::new(), 0)
    } else {
        (format!("[{DIAGNOSTIC_REDACTED}]"), val_tail.len())
    }
}

fn redacted_auth_value(val_tail: &str, in_json: bool) -> (String, usize) {
    if val_tail.starts_with('[') {
        return redacted_bracket_array(val_tail);
    }
    if val_tail.starts_with("\"\"\"")
        || val_tail.starts_with("'''")
        || quoted_value_end_with_context(val_tail, in_json).is_some()
    {
        return redacted_rhs_token_with_context(val_tail, false, in_json);
    }
    let end = val_tail
        .find([',', ';', '}', ']', ')', '"', '\''])
        .unwrap_or(val_tail.len());
    let trimmed_end = val_tail[..end].trim_end().len();
    if trimmed_end == 0 {
        (String::new(), 0)
    } else {
        (DIAGNOSTIC_REDACTED.to_string(), trimmed_end)
    }
}

fn starts_with_auth_scheme(val_tail: &str) -> bool {
    const SCHEMES: [&str; 4] = ["bearer ", "basic ", "token ", "digest "];
    SCHEMES.iter().any(|scheme| {
        val_tail
            .get(..scheme.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
    })
}

fn is_bare_boolean_token(val_tail: &str) -> bool {
    for kw in ["true", "false"] {
        if let Some(rest) = val_tail.strip_prefix(kw)
            && rest
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
        {
            return true;
        }
    }
    false
}

fn redact_colon_secret_fields(
    line: &str,
    treat_value_as_secret: bool,
    env_secret: bool,
) -> (String, bool) {
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    let mut current_env_secret = env_secret;
    while let Some(rel_colon) = line[cursor..].find(':') {
        let colon_idx = cursor + rel_colon;
        let lhs = &line[cursor..colon_idx];
        if lhs.contains('{') {
            current_env_secret = env_secret;
        }
        let after_colon = &line[colon_idx + 1..];
        let ws2: usize = after_colon
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .map(char::len_utf8)
            .sum();
        let val_tail = &after_colon[ws2..];
        if let Some(key) = extract_quoted_key(lhs.trim_end_matches([' ', '\t'])) {
            if key == "name"
                && let Some(var_name) = extract_first_quoted_string(val_tail)
            {
                current_env_secret = treat_value_as_secret || counts_as_secret(var_name);
            }
            if key.eq_ignore_ascii_case("secret") && tail_starts_with_true_keyword(val_tail) {
                current_env_secret = true;
            }
            let effective_env_secret =
                current_env_secret || object_marks_value_secret(line, colon_idx);
            let in_json = is_inside_json_string(&line[..colon_idx + 1 + ws2]);
            let (rep, consumed) = if key.eq_ignore_ascii_case("authorization") {
                redacted_auth_value(val_tail, in_json)
            } else if is_assignment_secret_key(key, effective_env_secret)
                && !is_bare_boolean_token(val_tail)
            {
                let in_braces = enclosing_braces(line, colon_idx).is_some();
                if val_tail.starts_with('[') {
                    redacted_bracket_array(val_tail)
                } else if starts_with_auth_scheme(val_tail) {
                    redacted_auth_value(val_tail, in_json)
                } else {
                    redacted_rhs_token_with_context(val_tail, in_braces, in_json)
                }
            } else {
                (String::new(), 0)
            };
            if consumed > 0 {
                let prefix_end = colon_idx + 1 + ws2;
                out.push_str(&line[cursor..prefix_end]);
                out.push_str(&rep);
                cursor = prefix_end + consumed;
                continue;
            }
        } else if is_unquoted_authorization_lhs(lhs) {
            out.push_str(&line[cursor..=colon_idx]);
            out.push(' ');
            out.push_str(DIAGNOSTIC_REDACTED);
            return (out, current_env_secret);
        } else if !after_colon.starts_with("//")
            && !lhs.ends_with(':')
            && !after_colon.starts_with(':')
            && !is_bare_boolean_token(val_tail)
            && let Some(key) = extract_key_before_eq(lhs)
            && is_assignment_secret_key(
                key,
                current_env_secret || object_marks_value_secret(line, colon_idx),
            )
        {
            let in_braces = enclosing_braces(line, colon_idx).is_some();
            let in_json = is_inside_json_string(&line[..colon_idx + 1 + ws2]);
            let (rep, consumed) = if starts_with_auth_scheme(val_tail) {
                redacted_auth_value(val_tail, in_json)
            } else {
                redacted_rhs_token_with_context(val_tail, in_braces, in_json)
            };
            if consumed > 0 {
                let prefix_end = colon_idx + 1 + ws2;
                out.push_str(&line[cursor..prefix_end]);
                out.push_str(&rep);
                cursor = prefix_end + consumed;
                continue;
            }
        }
        out.push_str(&line[cursor..=colon_idx]);
        cursor = colon_idx + 1;
    }
    out.push_str(&line[cursor..]);
    (out, current_env_secret)
}

fn enclosing_key_quote_start(
    line: &str,
    eq_idx: usize,
    key: &str,
) -> Option<(usize, &'static str)> {
    let prefix = line[..eq_idx].trim_end_matches([' ', '\t']);
    if prefix.ends_with('"') || prefix.ends_with('\'') {
        return None;
    }
    let key_start = prefix.len().checked_sub(key.len())?;
    let before_key = &prefix[..key_start];
    let (open_pos, delim) = if let Some(b) = before_key.strip_suffix('"') {
        let bs = b.bytes().rev().take_while(|&c| c == b'\\').count();
        if bs % 2 == 1 {
            (b.len() - 1, "\\\"")
        } else {
            (b.len(), "\"")
        }
    } else if let Some(b) = before_key.strip_suffix("$'") {
        (b.len(), "'")
    } else {
        let b = before_key.strip_suffix('\'')?;
        (b.len(), "'")
    };
    let before_quote = &prefix[..open_pos];
    let boundary_ok = before_quote.is_empty()
        || before_quote.ends_with("\\\\")
        || ends_with_escaped_delimiter(before_quote)
        || before_quote.chars().next_back().is_some_and(|c| {
            c.is_whitespace() || matches!(c, ',' | ';' | ':' | '(' | '[' | '{' | '=' | '"' | '\'')
        });
    boundary_ok.then_some((open_pos, delim))
}

fn redacted_whole_quoted_option(
    line: &str,
    eq_idx: usize,
    key: &str,
    val_start: usize,
) -> Option<(String, usize)> {
    let (open_q_pos, delim) = enclosing_key_quote_start(line, eq_idx, key)?;
    let in_json = is_inside_json_string(&line[..open_q_pos]);
    let qlen = quoted_value_end_with_context(&line[open_q_pos..], in_json)?;
    let end = open_q_pos + qlen;
    if end <= val_start {
        return None;
    }
    let span = &line[val_start..end];
    let consumed = if span.ends_with(delim) && end - delim.len() >= val_start {
        end - delim.len() - val_start
    } else {
        end - val_start
    };
    if consumed == 0 {
        let after_delim = &line[end..];
        let at_boundary = after_delim.chars().next().is_none_or(|c| {
            c.is_whitespace()
                || matches!(c, ',' | ';' | ')' | ']' | '}' | '|' | '&')
                || (in_json && c == '"')
        });
        return (span == delim && at_boundary).then(|| (delim.to_string(), delim.len()));
    }
    Some((DIAGNOSTIC_REDACTED.to_string(), consumed))
}

fn redact_assignment_line(line: &str, treat_value_as_secret: bool, env_secret: bool) -> String {
    let (line_owned, mut current_env_secret) =
        redact_colon_secret_fields(line, treat_value_as_secret, env_secret);
    let line = line_owned.as_str();
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    while let Some(rel_eq) = line[cursor..].find('=') {
        let eq_idx = cursor + rel_eq;
        let brace_slice = &line[cursor..eq_idx];
        let after_last_colon = brace_slice
            .rfind(':')
            .map_or(brace_slice, |rel| &brace_slice[rel + 1..]);
        if after_last_colon.contains('{') || brace_slice.contains("[[") {
            current_env_secret = env_secret;
        }
        let Some(key) = extract_key_before_eq(&line[cursor..eq_idx]) else {
            out.push_str(&line[cursor..=eq_idx]);
            cursor = eq_idx + 1;
            continue;
        };
        let rhs = &line[eq_idx + 1..];
        let ws_len: usize = rhs
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .map(char::len_utf8)
            .sum();
        let val_tail = &rhs[ws_len..];
        if key == "name"
            && let Some(var_name) = extract_first_quoted_string(val_tail)
        {
            current_env_secret = treat_value_as_secret || counts_as_secret(var_name);
        }
        if key.eq_ignore_ascii_case("secret") && tail_starts_with_true_keyword(val_tail) {
            current_env_secret = true;
        }
        let effective_env_secret = current_env_secret
            || object_marks_value_secret(line, eq_idx)
            || inline_toml_section_marks_secret(line, eq_idx);
        if !is_assignment_secret_key(key, effective_env_secret) || is_bare_boolean_token(val_tail) {
            out.push_str(&line[cursor..=eq_idx]);
            cursor = eq_idx + 1;
            continue;
        }
        out.push_str(&line[cursor..=eq_idx]);
        out.push_str(&rhs[..ws_len]);
        let val_start = eq_idx + 1 + ws_len;
        let in_braces = enclosing_braces(line, eq_idx).is_some();
        let in_json = is_inside_json_string(&line[..val_start]);
        let (replacement, consumed) = redacted_whole_quoted_option(line, eq_idx, key, val_start)
            .unwrap_or_else(|| redacted_rhs_token_with_context(val_tail, in_braces, in_json));
        if consumed == 0 {
            cursor = val_start;
        } else {
            out.push_str(&replacement);
            cursor = val_start + consumed;
        }
    }
    out.push_str(&line[cursor..]);
    out
}

fn extract_quoted_key(trimmed: &str) -> Option<&str> {
    let valid_boundary = |before: &str| {
        before.is_empty()
            || ends_with_escaped_delimiter(before)
            || before.chars().next_back().is_some_and(|c| {
                c.is_whitespace()
                    || matches!(
                        c,
                        ',' | ';' | ':' | '.' | '{' | '(' | '[' | '"' | '\'' | '='
                    )
            })
    };
    if let Some(before_close) = trimmed.strip_suffix("\\\"") {
        let open = before_close.rfind("\\\"")?;
        if valid_boundary(&before_close[..open]) {
            let key = &before_close[open + 2..];
            return (!key.is_empty()).then_some(key);
        }
        return None;
    }
    let q = trimmed
        .chars()
        .next_back()
        .filter(|c| matches!(c, '"' | '\''))?;
    let inner_end = trimmed.len() - 1;
    let open = trimmed[..inner_end].rfind(q)?;
    if valid_boundary(&trimmed[..open]) {
        let key = &trimmed[open + 1..inner_end];
        return (!key.is_empty()).then_some(key);
    }
    None
}

fn extract_key_before_eq(prefix: &str) -> Option<&str> {
    let trimmed = prefix.trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.ends_with('"') || trimmed.ends_with('\'') {
        return extract_quoted_key(trimmed);
    }
    let start = trimmed
        .rfind(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.'))
        .map_or(0, |idx| {
            idx + trimmed[idx..].chars().next().map_or(1, char::len_utf8)
        });
    if start > 0 && trimmed.as_bytes().get(start - 1) == Some(&b'/') {
        return None;
    }
    let mut key = &trimmed[start..];
    if start > 0 && trimmed.as_bytes().get(start - 1) == Some(&b'\\') {
        if key.len() > 5
            && key.as_bytes()[0] == b'u'
            && key[1..5].bytes().all(|b| b.is_ascii_hexdigit())
        {
            key = &key[5..];
        } else if key.len() > 3
            && key.as_bytes()[0] == b'x'
            && key[1..3].bytes().all(|b| b.is_ascii_hexdigit())
        {
            key = &key[3..];
        } else if key.len() > 1 && key.as_bytes()[0] == b'0' {
            key = &key[1..];
        } else if key.len() > 1 && matches!(key.as_bytes()[0], b'n' | b'r' | b't' | b'b' | b'f') {
            let tail = &key[1..];
            let tail_is_known = tail.eq_ignore_ascii_case("secret")
                || tail.eq_ignore_ascii_case("name")
                || tail.eq_ignore_ascii_case("value")
                || has_secret_keyword(tail);
            let key_is_literal = key.eq_ignore_ascii_case("value")
                || key.eq_ignore_ascii_case("name")
                || key.eq_ignore_ascii_case("secret")
                || has_secret_keyword(key);
            if tail_is_known || !key_is_literal {
                key = tail;
            }
        }
    }
    (!key.is_empty()).then_some(key)
}

fn unquoted_rhs_end_in_braces(tail: &str) -> usize {
    let mut i = 0;
    while i < tail.len() {
        let slice = &tail[i..];
        if let Some(after) = slice.strip_prefix("\\\"") {
            if after.is_empty()
                || after.starts_with(['"', '}', ']', ',', ' ', '\t'])
                || (after.starts_with(';') && starts_with_field_assignment(&after[1..]))
            {
                return i;
            }
            i += 2;
            continue;
        }
        let Some(ch) = slice.chars().next() else {
            break;
        };
        if matches!(ch, '\n' | '\r') {
            return i;
        }
        let after = &slice[ch.len_utf8()..];
        match ch {
            '}' if after.is_empty() || after.starts_with([' ', '\t', ',', ']', '}', '"', '\'']) => {
                return i;
            }
            '"' if after.is_empty()
                || after.starts_with(['}', ']', ' ', '\t'])
                || (after.starts_with([',', ';']) && starts_with_field_assignment(&after[1..])) =>
            {
                return i;
            }
            '\'' if after.is_empty()
                || after.starts_with(['}', ']'])
                || (after.starts_with([',', ';']) && starts_with_field_assignment(&after[1..])) =>
            {
                return i;
            }
            ',' | ';' if starts_with_field_assignment(after) => return i,
            _ => i += ch.len_utf8(),
        }
    }
    tail.len()
}

fn redacted_rhs_token_with_context(tail: &str, in_braces: bool, in_json: bool) -> (String, usize) {
    if let Some(after_open) = tail.strip_prefix("\\\"\\\"\\\"") {
        if let Some(close_end) = find_json_escaped_multiline_close(after_open) {
            if close_end == 6 {
                return (String::new(), 0);
            }
            return (
                format!("\\\"\\\"\\\"{DIAGNOSTIC_REDACTED}\\\"\\\"\\\""),
                6 + close_end,
            );
        }
        let inner_end = find_unescaped_json_string_end(after_open);
        if inner_end == 0 {
            return (String::new(), 0);
        }
        return (
            format!("\\\"\\\"\\\"{DIAGNOSTIC_REDACTED}\\\"\\\"\\\""),
            6 + inner_end,
        );
    }
    if tail.starts_with('[') {
        return redacted_bracket_array(tail);
    }
    if let Some(delim) = if tail.starts_with("\"\"\"") {
        Some("\"\"\"")
    } else if tail.starts_with("'''") {
        Some("'''")
    } else {
        None
    } {
        if tail.len() == delim.len() {
            return (String::new(), 0);
        }
        if let Some(close_end) = find_multiline_close(&tail[delim.len()..], delim) {
            let total = delim.len() + close_end;
            let inner = &tail[delim.len()..total - delim.len()];
            if inner.is_empty() {
                return (String::new(), 0);
            }
            return (format!("{delim}{DIAGNOSTIC_REDACTED}{delim}"), total);
        }
        return (format!("{delim}{DIAGNOSTIC_REDACTED}{delim}"), tail.len());
    }
    if let Some(end) = quoted_value_end_with_context(tail, in_json) {
        let (open_delim, close_delim) = if tail.starts_with("\\\"") {
            ("\\\"", "\\\"")
        } else if tail.starts_with('"') {
            ("\"", "\"")
        } else if tail.starts_with("$'") {
            ("$'", "'")
        } else {
            ("'", "'")
        };
        let inner_end =
            if tail[..end].ends_with(close_delim) && end >= open_delim.len() + close_delim.len() {
                end - close_delim.len()
            } else {
                end
            };
        if inner_end <= open_delim.len() {
            return (String::new(), 0);
        }
        return (
            format!("{open_delim}{DIAGNOSTIC_REDACTED}{close_delim}"),
            end,
        );
    }
    if tail.starts_with(DIAGNOSTIC_REDACTED) {
        return (DIAGNOSTIC_REDACTED.to_string(), DIAGNOSTIC_REDACTED.len());
    }
    let end = if in_braces {
        unquoted_rhs_end_in_braces(tail)
    } else {
        tail.find(['\n', '\r']).unwrap_or(tail.len())
    };
    if end == 0 {
        (String::new(), 0)
    } else {
        (DIAGNOSTIC_REDACTED.to_string(), end)
    }
}

fn is_assignment_secret_key(key: &str, env_secret: bool) -> bool {
    has_secret_keyword(key) || (env_secret && key.eq_ignore_ascii_case("value"))
}

#[cfg(test)]
mod tests;
