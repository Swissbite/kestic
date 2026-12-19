// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolves handbook documentation URLs (offline HTML first, website fallback) and maps error
//! codes to their troubleshooting anchors or guide chapters.

use kestic_i18n::codes::{ConnectionTestCode, ErrorKind};
use std::fs;
use std::path::Path;

/// Default installation directory of the bundled offline HTML handbook.
pub const OFFLINE_DOCS_DIR: &str = "/usr/share/doc/kestic/html";

/// Base URL of the online English handbook on the Kestic website.
pub const ONLINE_DOCS_BASE_URL: &str = "https://swissbite.github.io/kestic/docs/";

/// Resolved handbook locale family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocsLocale {
    /// English (default and fallback).
    En,
    /// Standard German (`de`, `de-AT`, etc.).
    De,
    /// Swiss / Liechtenstein German (`de-CH`, `de-LI`).
    DeCh,
}

fn is_ch_or_li_german(subtags: &[&str]) -> bool {
    // BCP 47 / Qt tags may include a 4-letter script subtag (e.g. `de-Latn-CH`),
    // so check any 2-letter region subtag before any 1-letter extension/private-use singleton (`-x-`, `-u-`, `-t-`).
    subtags
        .iter()
        .take_while(|tag| tag.len() != 1)
        .any(|tag| tag.len() == 2 && matches!(*tag, "ch" | "li"))
}

/// Resolves the handbook locale from an ordered list of UI language tags (such as
/// `QLocale().uiLanguages()`), falling back to English.
#[must_use]
pub fn resolve_docs_locale<S: AsRef<str>>(ui_languages: &[S]) -> DocsLocale {
    for raw_tag in ui_languages {
        let base = raw_tag
            .as_ref()
            .trim()
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .replace('_', "-");
        if base.is_empty() || !base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            continue;
        }
        let parts: Vec<&str> = base.split('-').collect();
        if parts.iter().any(|p| p.is_empty()) {
            continue;
        }
        let Some(&primary) = parts.first() else {
            continue;
        };
        match primary {
            "en" | "c" | "posix" => return DocsLocale::En,
            "de" => {
                if is_ch_or_li_german(&parts[1..]) {
                    return DocsLocale::DeCh;
                }
                return DocsLocale::De;
            }
            _ => {}
        }
    }
    DocsLocale::En
}

fn online_docs_base_for_locale(locale: DocsLocale) -> &'static str {
    match locale {
        DocsLocale::En => ONLINE_DOCS_BASE_URL,
        DocsLocale::De => "https://swissbite.github.io/kestic/de/docs/",
        DocsLocale::DeCh => "https://swissbite.github.io/kestic/de-ch/docs/",
    }
}

/// Resolves `target` against `offline_root` for `ui_languages`, preferring `de-ch/` (with fallback
/// to `de/`, then English) for `de_CH`/`de_LI`, `de/` (with fallback to English) for other
/// German locales, English offline HTML, and otherwise returning the localized online URL under
/// `https://swissbite.github.io/kestic/`.
#[must_use]
pub fn resolve_doc_url_for_languages<S: AsRef<str>>(
    target: DocTarget,
    offline_root: &Path,
    ui_languages: &[S],
) -> String {
    let locale = resolve_docs_locale(ui_languages);
    let page = sanitize_doc_page(target.page);
    let rel_html = if page.is_empty() {
        "index.html".to_string()
    } else {
        format!("{page}/index.html")
    };

    let candidate_prefixes: &[&str] = match locale {
        DocsLocale::DeCh => &["de-ch", "de", ""],
        DocsLocale::De => &["de", ""],
        DocsLocale::En => &[""],
    };

    let offline_candidate = candidate_prefixes
        .iter()
        .map(|prefix| {
            if prefix.is_empty() {
                offline_root.join(&rel_html)
            } else {
                offline_root.join(prefix).join(&rel_html)
            }
        })
        .find(|path| is_safe_offline_file(path, offline_root));

    let mut url = if let Some(candidate) = offline_candidate {
        encode_file_url(&candidate)
    } else {
        let base = online_docs_base_for_locale(locale);
        if page.is_empty() {
            base.to_string()
        } else {
            format!("{base}{page}/")
        }
    };

    if let Some(anchor) = target.anchor.filter(|a| !a.is_empty()) {
        url.push('#');
        append_percent_encoded(&mut url, anchor.as_bytes(), false);
    }
    url
}

fn sanitize_doc_page(raw: &str) -> &str {
    let trimmed = raw.trim_matches('/');
    if trimmed.is_empty() {
        return "";
    }
    let valid = trimmed.split('/').all(|seg| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && !seg.contains(['\\', '\0', '?', '#'])
            && !seg.chars().any(char::is_whitespace)
    });
    if valid { trimmed } else { "" }
}

fn is_safe_offline_file(candidate: &Path, offline_root: &Path) -> bool {
    if !candidate.is_file() {
        return false;
    }
    let Ok(canon_root) = fs::canonicalize(offline_root) else {
        return false;
    };
    let Ok(canon_file) = fs::canonicalize(candidate) else {
        return false;
    };
    canon_file.starts_with(&canon_root)
}

/// A documentation target (relative page slug and optional fragment anchor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocTarget {
    /// Page slug relative to the docs root (empty string for the handbook index).
    pub page: &'static str,
    /// Optional `#anchor` without the leading `#`.
    pub anchor: Option<&'static str>,
}

fn append_percent_encoded(out: &mut String, bytes: &[u8], allow_slash: bool) {
    for &byte in bytes {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b'/' if allow_slash => out.push('/'),
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
}

fn encode_file_url(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = String::from("file://");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        append_percent_encoded(&mut out, abs.as_os_str().as_bytes(), true);
    }
    #[cfg(not(unix))]
    {
        append_percent_encoded(&mut out, abs.to_string_lossy().as_bytes(), true);
    }
    out
}

#[cfg(test)]
fn resolve_doc_url_with_root(target: DocTarget, offline_root: &Path) -> String {
    resolve_doc_url_for_languages(target, offline_root, &[] as &[&str])
}

/// Maps a run/backup [`ErrorKind`] to its handbook target (custom-certificate guide for
/// `CertificateUntrusted`, troubleshooting anchor for all other error kinds).
#[must_use]
pub fn help_target_for_error_kind(kind: ErrorKind) -> DocTarget {
    match kind {
        ErrorKind::CertificateUntrusted => DocTarget {
            page: "guides/custom-certificate",
            anchor: None,
        },
        other => DocTarget {
            page: "troubleshooting",
            anchor: Some(other.as_str()),
        },
    }
}

/// Maps a destination connection-test [`ConnectionTestCode`] to its handbook target when a
/// matching troubleshooting anchor or guide exists.
#[must_use]
pub fn help_target_for_connection_test(code: ConnectionTestCode) -> Option<DocTarget> {
    match code {
        ConnectionTestCode::CertificateUntrusted => {
            Some(help_target_for_error_kind(ErrorKind::CertificateUntrusted))
        }
        ConnectionTestCode::WrongPassword => {
            Some(help_target_for_error_kind(ErrorKind::WrongPassword))
        }
        ConnectionTestCode::RepositoryMissing => {
            Some(help_target_for_error_kind(ErrorKind::RepoMissing))
        }
        ConnectionTestCode::DestinationUnreachable | ConnectionTestCode::NotResponding => Some(
            help_target_for_error_kind(ErrorKind::DestinationUnreachable),
        ),
        ConnectionTestCode::AuthFailed | ConnectionTestCode::SshKeyRejected => {
            Some(help_target_for_error_kind(ErrorKind::AuthFailed))
        }
        ConnectionTestCode::SecretStoreLocked => {
            Some(help_target_for_error_kind(ErrorKind::SecretStoreLocked))
        }
        ConnectionTestCode::ResticUnavailable => {
            Some(help_target_for_error_kind(ErrorKind::ResticUnavailable))
        }
        ConnectionTestCode::UnknownHostKey => {
            Some(help_target_for_error_kind(ErrorKind::HostKeyUnknown))
        }
        ConnectionTestCode::HostKeyChanged => {
            Some(help_target_for_error_kind(ErrorKind::HostKeyChanged))
        }
        ConnectionTestCode::CommandFailed | ConnectionTestCode::Internal => {
            Some(help_target_for_error_kind(ErrorKind::Unknown))
        }
        ConnectionTestCode::InvalidInput
        | ConnectionTestCode::DuplicateLocation
        | ConnectionTestCode::RepositoryExists
        | ConnectionTestCode::NotWritable
        | ConnectionTestCode::MissingPassword
        | ConnectionTestCode::DaemonUnreachable
        | ConnectionTestCode::NotALocalPath
        | ConnectionTestCode::UnsupportedScheme
        | ConnectionTestCode::ReservedVariable
        | ConnectionTestCode::ProgramMissing
        | ConnectionTestCode::JumpHostUnsupported
        | ConnectionTestCode::OtherRepository
        | ConnectionTestCode::CredentialsNotEntered
        | ConnectionTestCode::CredentialsRequired
        | ConnectionTestCode::SecretInUrl
        | ConnectionTestCode::UnusableSshName
        | ConnectionTestCode::UnquotablePath
        | ConnectionTestCode::SshConfigTimeout
        | ConnectionTestCode::SftpUnavailable => None,
    }
}

#[cfg(test)]
mod tests;
