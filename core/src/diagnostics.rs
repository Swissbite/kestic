// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Diagnostic report generation, shared log/config redaction, and safe file export.

use crate::clock::Clock;
use crate::config::AppConfig;
use crate::destination::local::{NotALocalPath, local_path_from_dialog_url};
use crate::keys::recovery_kit::redact_recovery_passphrases;
use crate::model::{DestinationKind, Run, RunKind};
use crate::process::bounded_command::{OUTPUT_LIMIT, output_within};
use crate::restic::command_kinds::{
    counts_as_secret, find_json_escaped_multiline_close, find_multiline_close,
    find_unescaped_json_string_end, has_secret_keyword, quoted_value_end,
    redact_option_secrets_with, redact_url_passwords_with,
};
use crate::restic::redact_secrets;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Replacement token used for redacted values in diagnostic reports (matches log redaction).
pub const DIAGNOSTIC_REDACTED: &str = "***REDACTED***";
/// Default number of days of daemon journal entries included in a diagnostic report.
pub const DEFAULT_JOURNAL_DAYS: i64 = 7;
/// Maximum number of journal lines kept in a diagnostic report.
pub const MAX_JOURNAL_LINES: usize = 2000;
/// Maximum number of recent runs included in a diagnostic report.
pub const MAX_DIAGNOSTIC_RUNS: usize = 50;

const JOURNAL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_UNTRUSTED_LABEL_LEN: usize = 128;

/// Output of reading daemon journal lines for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalOutput {
    pub lines: Vec<String>,
    pub truncated: bool,
}

/// Source of daemon journal lines, injectable for isolated tests.
pub trait JournalReader: Send + Sync {
    fn read_lines(&self, since: OffsetDateTime, max_lines: usize) -> Result<JournalOutput, String>;
}

/// Systemd user journal reader invoking `journalctl` with a bounded timeout and output limit.
#[derive(Debug, Clone)]
pub struct SystemJournalReader {
    program: PathBuf,
    timeout: Duration,
}

impl Default for SystemJournalReader {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemJournalReader {
    /// Creates a reader using `journalctl` from `PATH`.
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("journalctl"),
            timeout: JOURNAL_TIMEOUT,
        }
    }

    /// Creates a reader invoking an explicit `journalctl` binary path (used in tests).
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            timeout: JOURNAL_TIMEOUT,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl JournalReader for SystemJournalReader {
    fn read_lines(&self, since: OffsetDateTime, max_lines: usize) -> Result<JournalOutput, String> {
        let utc = since.to_offset(UtcOffset::UTC);
        let since_str = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
            utc.year(),
            u8::from(utc.month()),
            utc.day(),
            utc.hour(),
            utc.minute(),
            utc.second()
        );
        let max_arg = max_lines.saturating_add(1).max(1).to_string();
        let mut cmd = Command::new(&self.program);
        cmd.args([
            "--user",
            "--no-pager",
            "--output=short-iso",
            "--since",
            &since_str,
            "--lines",
            &max_arg,
            "_COMM=kestic",
            "+",
            "SYSLOG_IDENTIFIER=kestic",
            "+",
            "_SYSTEMD_USER_UNIT=app-net.daester.Kestic.daemon@autostart.service",
        ]);
        let output =
            output_within(cmd, self.timeout).map_err(|e| format!("journalctl failed: {e}"))?;
        if !output.status.success() {
            let err_text = String::from_utf8_lossy(&output.stderr);
            let detail = err_text.trim();
            return Err(if detail.is_empty() {
                format!("journalctl exited with {}", output.status)
            } else {
                format!("journalctl exited with {}: {detail}", output.status)
            });
        }
        let byte_limit = usize::try_from(OUTPUT_LIMIT).unwrap_or(usize::MAX);
        let mut truncated = output.stdout.len() >= byte_limit;
        let decoded = String::from_utf8_lossy(&output.stdout);
        let mut lines: Vec<String> = decoded
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with("-- No entries --"))
            .map(ToOwned::to_owned)
            .collect();
        if lines.len() > max_lines {
            let drop_count = lines.len() - max_lines;
            lines.drain(..drop_count);
            truncated = true;
        }
        Ok(JournalOutput { lines, truncated })
    }
}

/// Version and build commit of a Kestic binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticBuildStamp {
    pub version: String,
    pub commit: String,
}

/// Status and version details of `restic` for the diagnostic report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticResticInfo {
    pub configured_provider: String,
    pub active_source: Option<String>,
    pub version: Option<String>,
    pub binary_path: Option<String>,
    pub system_version: Option<String>,
    pub app_managed_version: Option<String>,
    pub available: bool,
    pub detail: Option<String>,
}

/// State of `config.toml` when building a diagnostic report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticConfigSource {
    Loaded(AppConfig),
    Unreadable {
        error: String,
        raw_content: Option<String>,
    },
    Missing,
}

/// Inputs required to render a redacted diagnostic report.
#[derive(Debug, Clone)]
pub struct DiagnosticReportInput {
    pub generated_at: OffsetDateTime,
    pub gui_build: Option<DiagnosticBuildStamp>,
    pub daemon_build: DiagnosticBuildStamp,
    pub restic: DiagnosticResticInfo,
    pub secret_store_note: String,
    pub journal_since: OffsetDateTime,
    pub journal: Result<JournalOutput, String>,
    pub runs: Vec<Run>,
    pub config: DiagnosticConfigSource,
}

/// Errors when writing a diagnostic report to a user-selected file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiagnosticFileError {
    #[error("file already exists")]
    Exists,
    #[error("{0}")]
    Failed(String),
}

/// Default filename for a diagnostic export on the current UTC date from `clock`.
pub fn suggested_filename(clock: &dyn Clock) -> String {
    let date = clock.now_utc().to_offset(UtcOffset::UTC).date();
    format!(
        "kestic-diagnostics-{:04}-{:02}-{:02}.txt",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// Sanitizes untrusted metadata strings (such as D-Bus-supplied GUI build stamps) by replacing
/// control characters with spaces and capping length.
pub fn sanitize_untrusted_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_UNTRUSTED_LABEL_LEN));
    for ch in raw.chars() {
        if ch.is_control() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
        if out.len() >= MAX_UNTRUSTED_LABEL_LEN {
            break;
        }
    }
    out.trim().to_string()
}

/// Returns a copy of `config` with any secret-bearing fields redacted and any extracted secrets.
pub fn sanitize_config(config: &AppConfig) -> (AppConfig, Vec<String>) {
    let mut sanitized = config.clone();
    let mut extracted = Vec::new();
    for dest in &mut sanitized.destinations {
        match &mut dest.kind {
            DestinationKind::Rest { url, .. } => {
                *url = redact_url_passwords_with(url, DIAGNOSTIC_REDACTED);
            }
            DestinationKind::S3 { endpoint, .. } => {
                *endpoint = redact_url_passwords_with(endpoint, DIAGNOSTIC_REDACTED);
            }
            DestinationKind::Generic { url, env } => {
                *url = redact_option_secrets_with(
                    &redact_url_passwords_with(url, DIAGNOSTIC_REDACTED),
                    DIAGNOSTIC_REDACTED,
                );
                for var in env {
                    if var.secret || counts_as_secret(&var.name) {
                        if let Some(val) = var.value.take()
                            && !val.is_empty()
                        {
                            extracted.push(val);
                            var.value = Some(DIAGNOSTIC_REDACTED.to_string());
                        }
                    } else if let Some(val) = &mut var.value {
                        *val = redact_option_secrets_with(
                            &redact_url_passwords_with(val, DIAGNOSTIC_REDACTED),
                            DIAGNOSTIC_REDACTED,
                        );
                    }
                }
            }
            DestinationKind::Local { .. } | DestinationKind::Sftp { .. } => {}
        }
    }
    (sanitized, extracted)
}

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

fn ends_with_escaped_delimiter(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() >= 2
        && b[b.len() - 2] == b'\\'
        && matches!(b[b.len() - 1], b'n' | b'r' | b't' | b'b' | b'f')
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
            i += qlen;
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

fn is_toml_section_header(trimmed: &str) -> bool {
    trimmed.starts_with('[')
        && trimmed.ends_with(']')
        && !trimmed.contains('=')
        && !trimmed.contains(':')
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

fn mark_toml_secret_blocks(lines: &[&str], secret: &mut [bool]) {
    let mut start = 0usize;
    while start < lines.len() {
        let trimmed_start = lines[start].trim();
        let is_section = is_toml_section_header(trimmed_start);
        if !is_section
            && (trimmed_start.is_empty() || trimmed_start.starts_with('{') || trimmed_start == "[")
        {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < lines.len() {
            let t = lines[end].trim();
            if is_toml_section_header(t)
                || t.starts_with('{')
                || t == "["
                || (!is_section && t.is_empty())
            {
                break;
            }
            end += 1;
        }
        let has_marker = (start..end).any(|i| {
            let trimmed = lines[i].trim();
            extract_toml_env_name(trimmed).is_some_and(|n| counts_as_secret(&n))
                || line_sets_secret_true(trimmed)
        });
        if has_marker {
            secret[start..end].fill(true);
        }
        start = end;
    }
}

fn mark_json_secret_braces(lines: &[&str], secret: &mut [bool]) {
    let mut stack: Vec<(usize, bool)> = Vec::new();
    let mut secret_ids: Vec<usize> = Vec::new();
    let mut line_frame: Vec<Option<usize>> = vec![None; lines.len()];
    let mut next_id = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        let frame_before = stack.last().map(|&(id, _)| id);
        let mut first_opened: Option<usize> = None;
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
            i += ch.len_utf8();
            if ch == '{' {
                stack.push((next_id, false));
                if first_opened.is_none() {
                    first_opened = Some(next_id);
                }
                next_id += 1;
            } else if ch == '}'
                && let Some((id, has_marker)) = stack.pop()
                && has_marker
            {
                secret_ids.push(id);
            }
        }
        line_frame[idx] = if line.trim_start().starts_with('{') {
            first_opened.or(frame_before)
        } else {
            frame_before
        };
        if let Some((_, has_marker)) = stack.last_mut()
            && line_marks_colon_env_secret(line)
        {
            *has_marker = true;
        }
    }
    for (id, has_marker) in stack {
        if has_marker {
            secret_ids.push(id);
        }
    }
    for (idx, frame_id) in line_frame.into_iter().enumerate() {
        if let Some(id) = frame_id
            && secret_ids.contains(&id)
        {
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

fn redact_secret_assignments_and_auth_with(text: &str, treat_value_as_secret: bool) -> String {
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
        } else {
            is_unquoted_authorization_lhs(lhs)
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
        if line[..eq_idx].contains('{') {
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
        let eff = eq_env_secret || object_marks_value_secret(line, eq_idx);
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

fn extract_toml_env_name(trimmed: &str) -> Option<String> {
    let mut last = None;
    for (eq_idx, _) in trimmed.match_indices('=') {
        if extract_key_before_eq(&trimmed[..eq_idx]) != Some("name") {
            continue;
        }
        let rhs = trimmed[eq_idx + 1..].trim_start();
        if let Some(val) = extract_first_quoted_string(rhs) {
            last = Some(val.to_string());
        }
    }
    last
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

fn redacted_auth_value(val_tail: &str) -> (String, usize) {
    if val_tail.starts_with('[') {
        return redacted_bracket_array(val_tail);
    }
    if val_tail.starts_with("\"\"\"")
        || val_tail.starts_with("'''")
        || quoted_value_end(val_tail).is_some()
    {
        return redacted_rhs_token(val_tail);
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
            let (rep, consumed) = if key.eq_ignore_ascii_case("authorization") {
                redacted_auth_value(val_tail)
            } else if is_assignment_secret_key(key, effective_env_secret) {
                if val_tail.starts_with('[') {
                    redacted_bracket_array(val_tail)
                } else if val_tail.starts_with("\"\"\"")
                    || val_tail.starts_with("'''")
                    || val_tail.starts_with("\\\"\\\"\\\"")
                    || quoted_value_end(val_tail).is_some()
                {
                    redacted_rhs_token(val_tail)
                } else {
                    (String::new(), 0)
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
        }
        out.push_str(&line[cursor..=colon_idx]);
        cursor = colon_idx + 1;
    }
    out.push_str(&line[cursor..]);
    (out, current_env_secret)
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
        if after_last_colon.contains('{') {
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
        let effective_env_secret = current_env_secret || object_marks_value_secret(line, eq_idx);
        if !is_assignment_secret_key(key, effective_env_secret) {
            out.push_str(&line[cursor..=eq_idx]);
            cursor = eq_idx + 1;
            continue;
        }
        out.push_str(&line[cursor..=eq_idx]);
        out.push_str(&rhs[..ws_len]);
        let (replacement, consumed) = redacted_rhs_token(val_tail);
        if consumed == 0 {
            cursor = eq_idx + 1 + ws_len;
        } else {
            out.push_str(&replacement);
            cursor = eq_idx + 1 + ws_len + consumed;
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
                    || matches!(c, ',' | ';' | ':' | '{' | '(' | '[' | '"' | '\'' | '=')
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
        } else if key.len() > 1
            && matches!(key.as_bytes()[0], b'n' | b'r' | b't' | b'b' | b'f')
            && !has_secret_keyword(key)
            && !key.eq_ignore_ascii_case("value")
            && !key.eq_ignore_ascii_case("name")
            && !key.eq_ignore_ascii_case("secret")
        {
            key = &key[1..];
        }
    }
    (!key.is_empty()).then_some(key)
}

fn redacted_rhs_token(tail: &str) -> (String, usize) {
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
    if let Some(end) = quoted_value_end(tail) {
        let delim = if tail.starts_with("\\\"") {
            "\\\""
        } else if tail.starts_with('"') {
            "\""
        } else {
            "'"
        };
        let inner_end = if tail[..end].ends_with(delim) && end >= delim.len() * 2 {
            end - delim.len()
        } else {
            end
        };
        if inner_end <= delim.len() {
            return (String::new(), 0);
        }
        return (format!("{delim}{DIAGNOSTIC_REDACTED}{delim}"), end);
    }
    let end = tail
        .find([' ', '\t', '"', '\'', ',', ';', '&', ')', ']', '}'])
        .unwrap_or(tail.len());
    if end == 0 {
        (String::new(), 0)
    } else {
        (DIAGNOSTIC_REDACTED.to_string(), end)
    }
}

fn is_assignment_secret_key(key: &str, env_secret: bool) -> bool {
    has_secret_keyword(key) || (env_secret && key.eq_ignore_ascii_case("value"))
}

/// Renders the full diagnostic report and redacts the entire text through the shared pipeline.
pub fn build_diagnostic_report(input: &DiagnosticReportInput, extra_secrets: &[&str]) -> String {
    let mut owned_secrets: Vec<String> = Vec::new();
    let config_section = render_config_section(&input.config, &mut owned_secrets);

    let mut report = String::with_capacity(8192);
    let _ = writeln!(report, "# Kestic Diagnostic Report");
    let _ = writeln!(report, "Generated: {}", format_rfc3339(input.generated_at));
    let _ = writeln!(report);
    append_versions_section(&mut report, input);
    append_restic_section(&mut report, &input.restic);
    append_runs_section(&mut report, &input.runs);
    append_journal_section(&mut report, input.journal_since, &input.journal);
    let _ = writeln!(report, "## Configuration (without secrets)");
    report.push_str(&config_section);

    let mut all_secrets: Vec<&str> = Vec::with_capacity(extra_secrets.len() + owned_secrets.len());
    all_secrets.extend_from_slice(extra_secrets);
    all_secrets.extend(owned_secrets.iter().map(String::as_str));
    redact_diagnostic_text(&report, &all_secrets)
}

fn format_rfc3339(at: OffsetDateTime) -> String {
    at.to_offset(UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(at)
        .format(&Rfc3339)
        .unwrap_or_else(|_| at.unix_timestamp().to_string())
}

fn append_versions_section(out: &mut String, input: &DiagnosticReportInput) {
    let _ = writeln!(out, "## Kestic Version");
    if let Some(gui) = &input.gui_build {
        let ver = sanitize_untrusted_label(&gui.version);
        let commit = sanitize_untrusted_label(&gui.commit);
        let _ = writeln!(out, "GUI: {} ({})", non_empty(&ver), non_empty(&commit));
    } else {
        let _ = writeln!(out, "GUI: unknown");
    }
    let daemon_ver = sanitize_untrusted_label(&input.daemon_build.version);
    let daemon_commit = sanitize_untrusted_label(&input.daemon_build.commit);
    let _ = writeln!(
        out,
        "Background service: {} ({})",
        non_empty(&daemon_ver),
        non_empty(&daemon_commit)
    );
    let _ = writeln!(out, "Secret store: {}", input.secret_store_note);
    let _ = writeln!(out);
}

fn non_empty(value: &str) -> &str {
    if value.is_empty() { "unknown" } else { value }
}

fn append_restic_section(out: &mut String, restic: &DiagnosticResticInfo) {
    let _ = writeln!(out, "## restic");
    let _ = writeln!(out, "Configured source: {}", restic.configured_provider);
    let _ = writeln!(
        out,
        "Active source: {}",
        restic.active_source.as_deref().unwrap_or("none")
    );
    let _ = writeln!(
        out,
        "Version: {}",
        restic.version.as_deref().unwrap_or("unavailable")
    );
    let _ = writeln!(
        out,
        "Binary path: {}",
        restic.binary_path.as_deref().unwrap_or("unavailable")
    );
    if let Some(sys) = &restic.system_version {
        let _ = writeln!(out, "System restic version: {sys}");
    }
    if let Some(app) = &restic.app_managed_version {
        let _ = writeln!(out, "App-managed restic version: {app}");
    }
    let _ = writeln!(out, "Available: {}", restic.available);
    if let Some(detail) = &restic.detail
        && !detail.trim().is_empty()
    {
        let _ = writeln!(out, "Detail: {}", detail.trim());
    }
    let _ = writeln!(out);
}

fn append_runs_section(out: &mut String, runs: &[Run]) {
    let _ = writeln!(out, "## Recent Runs");
    if runs.is_empty() {
        let _ = writeln!(out, "(no recorded runs)");
        let _ = writeln!(out);
        return;
    }
    let shown = runs.len().min(MAX_DIAGNOSTIC_RUNS);
    if runs.len() > shown {
        let _ = writeln!(out, "(showing newest {shown} of {} runs)", runs.len());
    }
    for run in runs.iter().take(shown) {
        let kind = match &run.kind {
            RunKind::Backup { backup_id } => format!("backup:{backup_id}"),
            RunKind::Maintenance => "maintenance".to_string(),
            RunKind::Restore {
                backup_id: Some(id),
            } => format!("restore:{id}"),
            RunKind::Restore { backup_id: None } => "restore".to_string(),
            RunKind::Meta {
                backup_id: Some(id),
            } => format!("meta:{id}"),
            RunKind::Meta { backup_id: None } => "meta".to_string(),
        };
        let finished = run
            .finished_at
            .map_or_else(|| "-".to_string(), format_rfc3339);
        let duration = run
            .duration_ms
            .map_or_else(|| "-".to_string(), |ms| format!("{ms}ms"));
        let exit = run
            .exit_code
            .map_or_else(|| "-".to_string(), |c| c.to_string());
        let _ = writeln!(
            out,
            "- id={} kind={} dest={} status={} started={} finished={} duration={} exit_code={}",
            run.id,
            kind,
            run.destination_id,
            run.status.wire_name(),
            format_rfc3339(run.started_at),
            finished,
            duration,
            exit,
        );
        if let Some(err) = run.error_kind {
            let _ = writeln!(out, "  error_kind={}", err.as_str());
        }
        if let Some(reason) = run.pending_reason {
            let _ = writeln!(out, "  pending_reason={}", reason.wire_name());
        }
        if let Some(interruption) = run.interruption_reason {
            let _ = writeln!(out, "  interruption_reason={}", interruption.as_str());
        }
        if let Some(summary) = &run.summary_message {
            let _ = writeln!(out, "  summary={summary}");
        }
        for cmd in &run.commands {
            let _ = writeln!(
                out,
                "  cmd: {} {} (exit={}, duration={}ms, env_keys=[{}])",
                cmd.executable,
                cmd.args.join(" "),
                cmd.exit_code,
                cmd.duration_ms,
                cmd.env_keys.join(", "),
            );
        }
    }
    let _ = writeln!(out);
}

fn parse_journal_timestamp(ts: &str) -> Option<OffsetDateTime> {
    if let Ok(parsed) = OffsetDateTime::parse(ts, &Rfc3339) {
        return Some(parsed);
    }
    // `journalctl --output=short-iso` writes colonless numeric offsets such as `+0000` or `-0530`.
    let bytes = ts.as_bytes();
    if bytes.len() >= 5 {
        let sign = bytes[bytes.len() - 5];
        let digits = &bytes[bytes.len() - 4..];
        if (sign == b'+' || sign == b'-') && digits.iter().all(u8::is_ascii_digit) {
            let split = ts.len() - 2;
            let normalized = format!("{}:{}", &ts[..split], &ts[split..]);
            if let Ok(parsed) = OffsetDateTime::parse(&normalized, &Rfc3339) {
                return Some(parsed);
            }
        }
    }
    None
}

fn append_journal_section(
    out: &mut String,
    since: OffsetDateTime,
    journal: &Result<JournalOutput, String>,
) {
    let _ = writeln!(out, "## Daemon Journal (since {})", format_rfc3339(since));
    match journal {
        Ok(data) => {
            let mut kept = 0usize;
            for line in &data.lines {
                if let Some(ts) = line.split_whitespace().next()
                    && let Some(parsed) = parse_journal_timestamp(ts)
                    && parsed < since
                {
                    continue;
                }
                let _ = writeln!(out, "{line}");
                kept += 1;
            }
            if kept == 0 {
                let _ = writeln!(out, "(no journal entries in window)");
            } else if data.truncated {
                let _ = writeln!(out, "(journal output truncated to limits)");
            }
        }
        Err(err) => {
            let _ = writeln!(out, "(journal unavailable: {err})");
        }
    }
    let _ = writeln!(out);
}

fn render_config_section(
    config: &DiagnosticConfigSource,
    owned_secrets: &mut Vec<String>,
) -> String {
    match config {
        DiagnosticConfigSource::Loaded(cfg) => {
            let (sanitized, extracted) = sanitize_config(cfg);
            owned_secrets.extend(extracted);
            toml::to_string_pretty(&sanitized)
                .unwrap_or_else(|e| format!("(failed to serialize configuration: {e})\n"))
        }
        DiagnosticConfigSource::Unreadable { error, raw_content } => {
            let safe_error = redact_secret_assignments_and_auth_with(error, true);
            let mut text = format!("(configuration unreadable: {safe_error})\n");
            if let Some(raw) = raw_content {
                let pre_redacted = redact_secret_assignments_and_auth_with(raw, true);
                text.push_str("--- raw configuration (redacted) ---\n");
                text.push_str(&pre_redacted);
                if !pre_redacted.ends_with('\n') {
                    text.push('\n');
                }
            }
            text
        }
        DiagnosticConfigSource::Missing => "(no configuration file present yet)\n".to_string(),
    }
}

fn redact_single_slash_file_url(url: &str) -> String {
    let Some(rest) = url.get(5..) else {
        return url.to_string();
    };
    let slashes: String = rest.chars().take_while(|&c| c == '/').collect();
    let after = &rest[slashes.len()..];
    let probe = format!("file://{after}");
    let redacted = redact_url_passwords_with(&probe, DIAGNOSTIC_REDACTED);
    let body = redacted.strip_prefix("file://").unwrap_or(after);
    format!("{}{}{body}", &url[..5], slashes)
}

/// Resolves a user-selected dialog URL or path for diagnostic saving, rejecting non-local, empty,
/// single-slash `file:/...`, or NUL-containing paths and redacting any URL credentials in errors.
pub fn resolve_diagnostic_save_path(url: &str) -> Result<PathBuf, NotALocalPath> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(NotALocalPath(String::new()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file:") && !lower.starts_with("file://") {
        return Err(NotALocalPath(redact_single_slash_file_url(trimmed)));
    }
    let path = local_path_from_dialog_url(trimmed)?;
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.contains(&0) {
        return Err(NotALocalPath(trimmed.to_string()));
    }
    Ok(path)
}

/// Writes `content` to a new file at `path` with mode `0600` (`create_new`, never overwriting).
pub fn write_diagnostic_file(path: &Path, content: &str) -> Result<(), DiagnosticFileError> {
    write_diagnostic_file_with(path, |file| file.write_all(content.as_bytes()))
}

fn write_diagnostic_file_with(
    path: &Path,
    writer: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<(), DiagnosticFileError> {
    if path.as_os_str().is_empty() {
        return Err(DiagnosticFileError::Failed("empty file path".to_string()));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => DiagnosticFileError::Exists,
            _ => DiagnosticFileError::Failed(e.to_string()),
        })?;
    let written = file
        .set_permissions(fs::Permissions::from_mode(0o600))
        .and_then(|()| writer(&mut file))
        .and_then(|()| file.sync_all());
    drop(file);
    written.map_err(|e| {
        fs::remove_file(path).ok();
        DiagnosticFileError::Failed(e.to_string())
    })
}

#[cfg(test)]
mod tests;
