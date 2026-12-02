// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Identity of a restic repository and the rules for editing the connection of a destination:
//! a repository keeps its ID when its files are copied or moved or the server gets a new
//! address, so an edited connection is saved only when it leads to the repository with the ID
//! Kestic knows. Saved credentials go only to the server they were entered for.

use crate::model::DestinationKind;
use std::fmt;
use thiserror::Error;

/// The ID of a restic repository (`restic cat config`, field `id`): 64 lowercase hex digits,
/// with the format version that output named (`version`), when it named a usable one. Two IDs are
/// equal when their digits are; the version does not take part in the comparison.
#[derive(Debug, Clone)]
pub struct RepositoryId {
    digits: String,
    format_version: Option<u8>,
}

impl PartialEq for RepositoryId {
    fn eq(&self, other: &Self) -> bool {
        self.digits == other.digits
    }
}

impl Eq for RepositoryId {}

impl std::hash::Hash for RepositoryId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.digits.hash(state);
    }
}

/// Why a text is no repository ID.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RepositoryIdError {
    /// The output of `restic cat config` is no JSON object with a string field `id`.
    #[error("restic printed no repository config: {0}")]
    NoConfig(String),
    /// The ID is not 64 hex digits.
    #[error("'{0}' is no restic repository ID")]
    Malformed(String),
}

impl RepositoryId {
    /// Checks `id`: 64 hex digits, stored in lowercase.
    pub fn parse(id: &str) -> Result<Self, RepositoryIdError> {
        let trimmed = id.trim();
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(RepositoryIdError::Malformed(trimmed.to_string()));
        }
        Ok(Self {
            digits: trimmed.to_ascii_lowercase(),
            format_version: None,
        })
    }

    /// The same ID with `format_version` (`None` when none is known).
    pub(crate) fn with_format_version(mut self, format_version: Option<u8>) -> Self {
        self.format_version = format_version;
        self
    }

    /// The repository format version (1 or 2 for restic 0.18), if it is known.
    pub fn format_version(&self) -> Option<u8> {
        self.format_version
    }

    /// The ID from the output of `restic cat config` (a JSON object, possibly indented).
    pub fn from_cat_config(stdout: &str) -> Result<Self, RepositoryIdError> {
        // The whole output, the output from its first `{` (after a line that is no JSON) and, for
        // `init --json`, which may print more than one JSON line, every line.
        let from_brace = stdout.find('{').map_or("", |at| &stdout[at..]);
        let (id, version) = [stdout.trim(), from_brace.trim()]
            .into_iter()
            .chain(stdout.lines().map(str::trim))
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .find_map(|value| {
                let id = value.get("id")?.as_str()?.to_owned();
                // A missing or odd `version` is no reason to refuse the repository.
                let version = value
                    .get("version")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|v| u8::try_from(v).ok())
                    .filter(|v| *v >= 1);
                Some((id, version))
            })
            .ok_or_else(|| RepositoryIdError::NoConfig(first_line(stdout)))?;
        Ok(Self::parse(&id)?.with_format_version(version))
    }

    pub fn as_str(&self) -> &str {
        &self.digits
    }

    /// The first eight digits, as snapshots are named.
    pub fn short(&self) -> &str {
        &self.digits[..8]
    }
}

impl fmt::Display for RepositoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.digits)
    }
}

/// Whether an edited connection leads to the repository Kestic knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryMatch {
    /// The same repository: the edit may be saved.
    Same,
    /// Another repository, or none Kestic could compare with: nothing is saved.
    Other,
}

/// Compares the ID found at the edited connection with the known one: the stored ID, or for a
/// destination without a stored ID the one read at its saved address. Without a known ID every
/// repository counts as another one.
pub fn decide(known: Option<&RepositoryId>, found: &RepositoryId) -> RepositoryMatch {
    if known == Some(found) {
        RepositoryMatch::Same
    } else {
        RepositoryMatch::Other
    }
}

/// Whether the edit changes where or how the repository is reached (address, user, region,
/// variables); a new name alone does not.
pub fn connection_changed(old: &DestinationKind, new: &DestinationKind) -> bool {
    old != new
}

/// Whether credentials saved for `old` may be used for `new`: only on the same server. S3: the
/// same endpoint (scheme, host, port). REST: the same scheme and host (the port may change). Generic form: the same repository
/// URL up to the path, with the same variables that are not secret. SFTP and local destinations
/// have no saved backend credentials.
pub fn same_server(old: &DestinationKind, new: &DestinationKind) -> bool {
    match (old, new) {
        (DestinationKind::S3 { endpoint: a, .. }, DestinationKind::S3 { endpoint: b, .. }) => {
            matches!(
                (crate::destination::s3::normalized_endpoint(a), crate::destination::s3::normalized_endpoint(b)),
                (Ok(a), Ok(b)) if a == b
            )
        }
        (DestinationKind::Rest { url: a, .. }, DestinationKind::Rest { url: b, .. }) => {
            matches!((rest_server(a), rest_server(b)), (Some(a), Some(b)) if a == b)
        }
        (
            DestinationKind::Generic { url: a, env: env_a },
            DestinationKind::Generic { url: b, env: env_b },
        ) => generic_server(a) == generic_server(b) && plain_vars(env_a) == plain_vars(env_b),
        (DestinationKind::Local { .. }, DestinationKind::Local { .. })
        | (DestinationKind::Sftp { .. }, DestinationKind::Sftp { .. }) => true,
        _ => false,
    }
}

/// Scheme and host of a REST URL, in ASCII lowercase: a change to `http` would send the saved
/// password unencrypted.
fn rest_server(url: &str) -> Option<(String, String)> {
    let ascii = crate::model::normalize_rest_url_to_ascii(url).ok()?;
    let parsed = url::Url::parse(&ascii).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    Some((parsed.scheme().to_string(), host))
}

/// The variables of a generic destination that are not secret, with their values: they can name
/// the server too (`OS_AUTH_URL`, `AZURE_ENDPOINT_SUFFIX`, a remote's `RCLONE_CONFIG_*`).
fn plain_vars(env: &[crate::destination::generic::EnvVar]) -> Vec<(&str, Option<&str>)> {
    let mut vars: Vec<(&str, Option<&str>)> = env
        .iter()
        .filter(|v| !v.secret)
        .map(|v| (v.name.as_str(), v.value.as_deref()))
        .collect();
    vars.sort_unstable();
    vars
}

/// The part of a generic repository URL that names the server, compared as text; anything the
/// rule cannot split safely counts as a whole, so a change of it needs the credentials again.
///
/// - `b2:`, `azure:`, `gs:`, `swift:`: the scheme and the bucket or container (`b2:bucket:path` →
///   `b2:bucket`).
/// - `rclone:` with a plain remote (`rclone:remote:path`) or a backend without parameters
///   (`rclone::local:/srv`): up to the remote or backend name.
/// - Everything else, in particular an `rclone:` connection string with parameters (their values
///   may hold URLs with `:`) and any address with `://`: the whole URL.
fn generic_server(url: &str) -> &str {
    let trimmed = url.trim();
    let Some((scheme, address)) = trimmed.split_once(':') else {
        return trimmed;
    };
    if address.contains("://") || address.contains(['"', '\'', ',']) {
        return trimmed;
    }
    // `rclone::backend:path` names a backend instead of a configured remote.
    let (lead, rest) = match (scheme, address.strip_prefix(':')) {
        ("rclone", Some(rest)) => (1, rest),
        _ => (0, address),
    };
    let named = matches!(scheme, "b2" | "azure" | "gs" | "swift" | "rclone");
    match rest.split_once(':') {
        Some((name, _)) if named && !name.is_empty() && !name.contains('/') => {
            &trimmed[..scheme.len() + 1 + lead + name.len()]
        }
        _ => trimmed,
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}
