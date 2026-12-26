// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination backend kinds, provider selection, and location normalization.

use super::destination::generic_location;
use super::ids::ModelError;
use crate::destination::generic::EnvVar;
use crate::destination::{s3, sftp};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Configured restic executable source (glossary: `ResticProvider`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResticProvider {
    /// The system `restic` if it is at least the minimum version, otherwise the app-managed one.
    #[default]
    Automatic,
    /// System `restic` resolved from `$PATH`.
    System,
    /// The restic Kestic downloads to its fixed place `$XDG_DATA_HOME/kestic/restic`. A `path`
    /// elsewhere, written by an older Kestic, becomes [`ResticProvider::Custom`] on loading.
    AppManaged,
    /// User-configured explicit binary path.
    Custom { path: PathBuf },
}

/// Backend specification of a [`Destination`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DestinationKind {
    /// Local directory or mounted external drive.
    Local { path: PathBuf },
    /// restic REST server.
    Rest {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
    },
    /// SFTP server reached with ssh; the login uses an SSH key or the ssh-agent.
    Sftp {
        host: String,
        #[serde(default = "default_sftp_port")]
        port: u16,
        user: String,
        /// Absolute, or relative to the user's home folder on the server.
        path: String,
    },
    /// S3-compatible object storage; the keys are only in the password store.
    S3 {
        /// URL with scheme, e.g. `https://s3.example.com:9000`.
        endpoint: String,
        bucket: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<String>,
    },
    /// A backend of the generic form (B2, Azure, Google Cloud, Swift, rclone): repository URL and
    /// the environment variables it reads; secret values are only in the password store.
    Generic {
        url: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        env: Vec<EnvVar>,
    },
}

fn default_sftp_port() -> u16 {
    sftp::DEFAULT_PORT
}

#[derive(PartialEq, Eq)]
enum LocationKey {
    Local(PathBuf),
    Remote(String),
}

impl DestinationKind {
    /// Whether the destination is reached over the network (all but a local directory or drive):
    /// only then do the network run conditions apply (a local directory or drive needs no network).
    pub(crate) fn is_network(&self) -> bool {
        !matches!(self, Self::Local { .. })
    }

    /// Returns the restic repository URI/path passed via `-r` or `RESTIC_REPOSITORY`.
    /// Translates internationalized (IDN/Umlaut) REST hostnames to Punycode ASCII and
    /// percent-encodes non-ASCII path characters so `restic` and HTTP clients accept them.
    pub fn repository_uri(&self) -> String {
        match self {
            Self::Local { path } => path.to_string_lossy().into_owned(),
            Self::Rest { url, .. } => {
                let normalized =
                    normalize_rest_url_to_ascii(url).unwrap_or_else(|_| url.trim().to_string());
                format!("rest:{normalized}")
            }
            Self::Sftp {
                host,
                port,
                user,
                path,
            } => sftp::repository_uri(host, *port, user, path),
            Self::S3 {
                endpoint,
                bucket,
                path,
                ..
            } => s3::repository_uri(endpoint, bucket, path.as_deref()),
            Self::Generic { url, .. } => url.trim().to_string(),
        }
    }

    /// Whether the connection test of a new repository checks the login with restic first: a
    /// wrong S3 key, backend variable or SSH key would otherwise only show when the repository
    /// is created.
    pub fn probes_login_before_init(&self) -> bool {
        matches!(
            self,
            Self::Sftp { .. } | Self::S3 { .. } | Self::Generic { .. }
        )
    }

    /// Whether only restic itself can tell if the destination is reachable: the generic backends
    /// have no address Kestic could check on its own, and an SFTP server may allow no command
    /// but SFTP.
    pub fn needs_restic_preflight(&self) -> bool {
        matches!(self, Self::Sftp { .. } | Self::Generic { .. })
    }

    /// Whether this destination uses separate REST backend credentials.
    pub(crate) fn uses_rest_credentials(&self) -> bool {
        matches!(self, Self::Rest { username: Some(u), .. } if !u.is_empty())
    }

    /// Normalized comparison key identifying the target repository location regardless of
    /// trailing slashes, `.` / `..` segments, IDN/Punycode equivalence, or URL host casing.
    /// Local paths stay as raw `PathBuf`s so distinct non-UTF-8 symlink targets never collapse.
    fn location_key_with(
        &self,
        normalize_local: impl Fn(&std::path::Path) -> PathBuf,
    ) -> LocationKey {
        match self {
            Self::Local { path } => LocationKey::Local(normalize_local(path)),
            Self::Rest { url, .. } => {
                LocationKey::Remote(format!("rest:{}", normalize_rest_url(url)))
            }
            Self::Sftp {
                host,
                port,
                user,
                path,
            } => LocationKey::Remote(sftp::location_key(host, *port, user, path)),
            Self::S3 {
                endpoint,
                bucket,
                path,
                ..
            } => LocationKey::Remote(s3::location_key(endpoint, bucket, path.as_deref())),
            Self::Generic { url, .. } => {
                LocationKey::Remote(format!("generic:{}", generic_location(url)))
            }
        }
    }

    /// Returns `true` if `self` and `other` point to the same underlying repository location
    /// using pure lexical normalization (no filesystem I/O; use [`Self::same_location_with`] when
    /// disk symlinks must be resolved).
    pub fn same_location(&self, other: &Self) -> bool {
        self.same_location_with(other, normalize_local_path_lexically)
    }

    /// Returns `true` if `self` and `other` point to the same underlying repository location,
    /// using `normalize_local` to normalize [`Self::Local`] paths.
    pub fn same_location_with(
        &self,
        other: &Self,
        normalize_local: impl Fn(&std::path::Path) -> PathBuf,
    ) -> bool {
        self.location_key_with(&normalize_local) == other.location_key_with(&normalize_local)
    }
}

fn apply_lexical_components(mut out: PathBuf, components: &[std::path::Component<'_>]) -> PathBuf {
    for &comp in components {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if matches!(
                    out.components().next_back(),
                    Some(std::path::Component::Normal(_))
                ) {
                    out.pop();
                } else if !out.has_root() {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    out
}

pub(crate) fn normalize_local_path_lexically(path: &std::path::Path) -> PathBuf {
    let raw_components: Vec<std::path::Component<'_>> = path.components().collect();
    apply_lexical_components(PathBuf::new(), &raw_components)
}

fn strip_invisible_url_chars(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{00AD}' // soft hyphen
                    | '\u{200B}' // zero-width space
                    | '\u{200C}' // zero-width non-joiner
                    | '\u{200D}' // zero-width joiner
                    | '\u{200E}' // left-to-right mark
                    | '\u{200F}' // right-to-left mark
                    | '\u{2060}' // word joiner
                    | '\u{FEFF}' // BOM / zero-width no-break space
            )
        })
        .collect()
}

/// Normalizes an `http://` or `https://` REST URL into RFC-3986 ASCII:
/// internationalized (Umlaut/Unicode) domain labels are converted to Punycode (`xn--...`)
/// and non-ASCII path/query characters are percent-encoded.
pub fn normalize_rest_url_to_ascii(raw: &str) -> Result<String, ModelError> {
    let cleaned = strip_invisible_url_chars(raw);
    let trimmed = cleaned.as_str();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty() || (!lower.starts_with("http://") && !lower.starts_with("https://")) {
        return Err(ModelError::InvalidDestination(
            "REST destination URL must start with http:// or https://".to_string(),
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|err| {
        ModelError::InvalidDestination(format!("invalid REST destination URL: {err}"))
    })?;
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(ModelError::InvalidDestination(
            "REST destination URL must include a host".to_string(),
        ));
    }
    let mut formatted = parsed.to_string();
    if parsed.path() == "/"
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && !trimmed.ends_with('/')
        && formatted.ends_with('/')
    {
        formatted.pop();
    }
    Ok(formatted)
}

/// Refuses a REST address with a user name or password in it: both would stand in `config.toml`
/// and in restic's arguments. An address that does not parse passes here;
/// `Destination::validate` refuses it.
pub fn refuse_rest_login(url: &str) -> Result<(), ModelError> {
    let cleaned = strip_invisible_url_chars(url);
    match url::Url::parse(cleaned.trim()) {
        Ok(parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            Err(ModelError::LoginInRestAddress)
        }
        _ => Ok(()),
    }
}

fn normalize_rest_url(raw: &str) -> String {
    if let Ok(ascii) = normalize_rest_url_to_ascii(raw) {
        return ascii.trim_end_matches('/').to_string();
    }
    let trimmed = raw.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return trimmed.trim_end_matches('/').to_string();
    };
    let (authority, path_part) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let normalized_authority = match authority.rsplit_once('@') {
        Some((userinfo, host)) => format!("{userinfo}@{}", host.to_ascii_lowercase()),
        None => authority.to_ascii_lowercase(),
    };
    let normalized_path = path_part.trim_end_matches('/');
    format!(
        "{}://{}{}",
        scheme.to_ascii_lowercase(),
        normalized_authority,
        normalized_path
    )
}
