// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Classifying `restic key add` stderr lines that indicate a read-only or append-only repository
//! rather than a transient network error, lock conflict, or wrong password.

fn tokenize_preserving_quotes(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(after_open) = rest.strip_prefix('"')
            && let Some(close) = after_open.find('"')
        {
            let after_quote = &after_open[close + 1..];
            let tail_len = after_quote
                .find(char::is_whitespace)
                .unwrap_or(after_quote.len());
            let end = 1 + close + 1 + tail_len;
            tokens.push(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        tokens.push(&rest[..end]);
        rest = &rest[end..];
    }
    tokens
}

fn is_path_or_endpoint_token(word: &str) -> bool {
    if word.contains('/') || word.contains("://") || word.contains('[') {
        return true;
    }
    let stripped = word
        .trim_matches(|c: char| !c.is_alphanumeric() && c != ':')
        .trim_end_matches(':');
    stripped.rsplit_once(':').is_some_and(|(host, port)| {
        !host.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
    })
}

fn strip_non_os_paths_and_urls(line: &str) -> String {
    let tokens = tokenize_preserving_quotes(line);
    let mut kept = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let word = tokens[i];
        if word.starts_with('/') && !word.ends_with(':') {
            let mut j = i + 1;
            let mut multi_slash_end = None;
            while j < tokens.len() {
                if tokens[j].contains('/') {
                    multi_slash_end = Some(j);
                    break;
                }
                if tokens[j].ends_with(':') {
                    break;
                }
                j += 1;
            }
            if let Some(end_idx) = multi_slash_end {
                i = end_idx + 1;
                continue;
            }
        }
        if !is_path_or_endpoint_token(word) {
            kept.push(word);
        }
        i += 1;
    }
    kept.join(" ").to_ascii_lowercase()
}

/// Whether `stderr` from `restic key add` indicates the repository refused writing (read-only or
/// append-only), as opposed to wrong password, lock conflict, or transient/generic failures.
pub(crate) fn is_write_refusal_error(stderr: &str) -> bool {
    stderr.lines().any(|line| {
        let line_lower = line.to_ascii_lowercase();
        if line_lower.contains("subprocess ssh:")
            || line_lower.contains("unable to start the sftp session")
        {
            return false;
        }
        const OS_OPS: [&str; 8] = [
            "open ",
            "lstat ",
            "mkdir ",
            "stat ",
            "write ",
            "rename ",
            "remove ",
            "unable to access ",
        ];
        let is_os_or_dns_path = OS_OPS.iter().any(|op| {
            line_lower.starts_with(op)
                || line_lower
                    .match_indices(op)
                    .any(|(i, _)| matches!(line_lower.as_bytes()[i - 1], b' ' | b':' | b'\t'))
        }) || line_lower.contains("lookup ");
        let cleaned = if is_os_or_dns_path {
            line.rsplit_once(": ")
                .map_or_else(|| line_lower.clone(), |(_, tail)| tail.to_ascii_lowercase())
        } else {
            strip_non_os_paths_and_urls(line)
        };
        const MARKERS: [&str; 17] = [
            "403 forbidden",
            "unexpected http response (403)",
            "http 403",
            "405 method not allowed",
            "unexpected http response (405)",
            "http 405",
            "accessdenied",
            "access denied",
            "append-only",
            "append only",
            "immutable",
            "read-only",
            "readonly",
            "ssh_fx_permission_denied",
            "sftp: permission denied",
            "read-only file system",
            "operation not permitted",
        ];
        if MARKERS.iter().any(|m| cleaned.contains(m)) {
            return true;
        }
        cleaned.contains("permission denied")
            && !cleaned.contains("publickey")
            && !cleaned.contains("keyboard-interactive")
    })
}

#[cfg(test)]
mod tests;
