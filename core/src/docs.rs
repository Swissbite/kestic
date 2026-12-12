// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Resolves handbook documentation URLs (offline HTML first, website fallback) and maps error
//! codes to their troubleshooting anchors or guide chapters.

use kestic_i18n::codes::{ConnectionTestCode, ErrorKind};
use std::fs;
use std::path::Path;

/// Default installation directory of the bundled offline HTML handbook.
pub const OFFLINE_DOCS_DIR: &str = "/usr/share/doc/kestic/html";

/// Base URL of the online handbook on the Kestic website.
pub const ONLINE_DOCS_BASE_URL: &str = "https://swissbite.github.io/kestic/docs/";

/// A documentation target (relative page slug and optional fragment anchor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocTarget {
    /// Page slug relative to the docs root (empty string for the handbook index).
    pub page: &'static str,
    /// Optional `#anchor` without the leading `#`.
    pub anchor: Option<&'static str>,
}

/// Resolves `target` against the default installed offline HTML directory, falling back to the
/// online handbook URL.
#[must_use]
pub fn resolve_doc_url(target: DocTarget) -> String {
    resolve_doc_url_with_root(target, Path::new(OFFLINE_DOCS_DIR))
}

fn encode_file_url(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    let mut out = String::from("file://");
    for byte in raw.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

/// Resolves `target` against `offline_root`, returning a `file://` URL when the target HTML file
/// exists on disk and otherwise the corresponding online URL under [`ONLINE_DOCS_BASE_URL`].
#[must_use]
pub fn resolve_doc_url_with_root(target: DocTarget, offline_root: &Path) -> String {
    let page = target.page.trim_matches('/');
    let rel_html = if page.is_empty() {
        "index.html".to_string()
    } else {
        format!("{page}/index.html")
    };
    let candidate = offline_root.join(&rel_html);
    let mut url = if candidate.is_file() {
        encode_file_url(&candidate)
    } else if page.is_empty() {
        ONLINE_DOCS_BASE_URL.to_string()
    } else {
        format!("{ONLINE_DOCS_BASE_URL}{page}/")
    };
    if let Some(anchor) = target.anchor.filter(|a| !a.is_empty()) {
        url.push('#');
        url.push_str(anchor);
    }
    url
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
