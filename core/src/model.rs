// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Core domain model and glossary types.

pub use crate::backup::input::*;
use crate::destination::generic::{EnvVar, GenericInputError};
pub use crate::destination::input::*;
use crate::destination::local::NotALocalPath;
use crate::destination::{credentials, generic, local, s3, sftp};
pub use crate::excludes::*;
use crate::mount::normalize_lexical_path;
pub use crate::retention::*;
pub use crate::run::model::*;
use crate::snapshot::{BACKUP_TAG_PREFIX, META_TAG_PREFIX};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::ops::Not;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use thiserror::Error;

/// Base32 lowercase alphabet (`[a-z2-7]`, RFC 4648 without padding).
const BASE32_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Fixed character length for Kestic Base32 identifiers.
const ID_LEN: usize = 8;

/// Validation errors for domain identifiers and model invariants.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ModelError {
    #[error("invalid identifier '{0}': expected 8 characters in [a-z2-7]")]
    InvalidId(String),
    #[error("failed to obtain system entropy for ID generation: {0}")]
    Entropy(String),
    #[error("invalid destination configuration: {0}")]
    InvalidDestination(String),
    /// A network address (e.g. `smb://…`) given as the path of a local destination.
    #[error("invalid destination configuration: {0}")]
    NotALocalPath(#[from] NotALocalPath),
    #[error("invalid backup configuration: {0}")]
    InvalidBackup(String),
    /// The repository URL or a variable of a generic destination is refused.
    #[error("invalid destination configuration: {0}")]
    Generic(#[from] GenericInputError),
    /// A REST address with a user name or password in it.
    #[error("{}", kestic_i18n::messages::REST_ADDRESS_WITH_LOGIN)]
    LoginInRestAddress,
    /// An SFTP path with a `..` folder in it.
    #[error("{}", kestic_i18n::messages::SFTP_PATH_WITH_PARENT)]
    ParentSegmentInSftpPath,
    #[error("invalid run state: {0}")]
    InvalidRunState(String),
}

fn is_valid_base32_id(raw: &str) -> bool {
    raw.len() == ID_LEN && raw.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
}

fn generate_base32_id() -> Result<String, ModelError> {
    let mut buf = [0u8; ID_LEN];
    getrandom::fill(&mut buf).map_err(|err| ModelError::Entropy(err.to_string()))?;
    let mut out = String::with_capacity(ID_LEN);
    for byte in buf {
        out.push(BASE32_ALPHABET[(byte & 0x1f) as usize] as char);
    }
    Ok(out)
}

macro_rules! define_entity_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// Generates a new random 8-character Base32 identifier (`[a-z2-7]{8}`).
            pub fn generate() -> Result<Self, ModelError> {
                Ok(Self(generate_base32_id()?))
            }

            /// Generates a new random identifier guaranteed not to be in `existing`.
            pub fn generate_unique<'a>(
                existing: impl IntoIterator<Item = &'a Self>,
            ) -> Result<Self, ModelError> {
                let taken: BTreeSet<&str> = existing.into_iter().map(|id| id.as_str()).collect();
                for _ in 0..64 {
                    let candidate = Self::generate()?;
                    if !taken.contains(candidate.as_str()) {
                        return Ok(candidate);
                    }
                }
                unreachable!("collision across 64 40-bit Base32 samples is practically impossible")
            }

            /// Parses and validates an 8-character Base32 identifier.
            pub fn parse(raw: impl Into<String>) -> Result<Self, ModelError> {
                let raw = raw.into();
                if is_valid_base32_id(&raw) {
                    Ok(Self(raw))
                } else {
                    Err(ModelError::InvalidId(raw))
                }
            }

            /// Returns the identifier as `&str`.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = ModelError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let raw = String::deserialize(deserializer)?;
                Self::parse(raw).map_err(serde::de::Error::custom)
            }
        }
    };
}

define_entity_id!(
    DestinationId,
    "Stable 8-char Base32 identifier for a [`Destination`] (`F15`)."
);
define_entity_id!(
    BackupId,
    "Stable 8-char Base32 identifier for a [`Backup`] (`F15`, tag `kestic:<backup-id>`)."
);
define_entity_id!(RunId, "Unique 8-char Base32 identifier for a [`Run`].");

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
    fn is_network(&self) -> bool {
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

/// Run conditions as they apply to a destination of `kind`: a local directory or drive needs
/// no network, so its network conditions are dropped (a local directory or drive needs no network).
impl RunConditions {
    pub fn for_destination(mut self, kind: &DestinationKind) -> Self {
        if !kind.is_network() {
            self.require_network = false;
            self.skip_on_metered_network = false;
            self.allowed_networks.clear();
        }
        self
    }
}

/// Secret Service reference keys for a [`Destination`] (never plaintext values).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationSecretRefs {
    /// Reference key for the repository password in [`crate::secrets::SecretStore`].
    pub repo_password_ref: String,
    /// Optional reference key for REST server password in [`crate::secrets::SecretStore`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest_password_ref: Option<String>,
    /// Reference key for the S3 access key ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) s3_access_key_ref: Option<String>,
    /// Reference key for the S3 secret access key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) s3_secret_key_ref: Option<String>,
    /// Reference keys of the secret variables of a generic destination, by variable name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) env_refs: std::collections::BTreeMap<String, String>,
}

impl DestinationSecretRefs {
    /// Derives canonical Secret Service reference keys for a destination of `kind`.
    pub fn for_destination(id: &DestinationId, kind: &DestinationKind) -> Self {
        let slot_ref = |wanted: &str| {
            kind.backend_secret_slots()
                .iter()
                .any(|s| s.kind == wanted)
                .then(|| format!("kestic:dest:{id}:{wanted}"))
        };
        Self {
            repo_password_ref: format!("kestic:dest:{id}:repo"),
            rest_password_ref: slot_ref(credentials::SECRET_KIND_REST),
            s3_access_key_ref: slot_ref(credentials::SECRET_KIND_S3_ACCESS_KEY),
            s3_secret_key_ref: slot_ref(credentials::SECRET_KIND_S3_SECRET_KEY),
            env_refs: match kind {
                DestinationKind::Generic { env, .. } => env
                    .iter()
                    .filter(|v| v.secret)
                    .map(|v| {
                        let kind = generic::secret_kind(&v.name);
                        (v.name.clone(), format!("kestic:dest:{id}:{kind}"))
                    })
                    .collect(),
                _ => std::collections::BTreeMap::new(),
            },
        }
    }
}

/// ISO weekday for calendar schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday = 1,
    Tuesday = 2,
    Wednesday = 3,
    Thursday = 4,
    Friday = 5,
    Saturday = 6,
    Sunday = 7,
}

impl Weekday {
    pub fn from_iso_number(day: u8) -> Result<Self, ModelError> {
        match day {
            1 => Ok(Self::Monday),
            2 => Ok(Self::Tuesday),
            3 => Ok(Self::Wednesday),
            4 => Ok(Self::Thursday),
            5 => Ok(Self::Friday),
            6 => Ok(Self::Saturday),
            7 => Ok(Self::Sunday),
            other => Err(ModelError::InvalidBackup(format!(
                "weekday must be 1..=7, got {other}"
            ))),
        }
    }

    pub fn iso_number(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_jiff(w: jiff::civil::Weekday) -> Self {
        match w {
            jiff::civil::Weekday::Monday => Self::Monday,
            jiff::civil::Weekday::Tuesday => Self::Tuesday,
            jiff::civil::Weekday::Wednesday => Self::Wednesday,
            jiff::civil::Weekday::Thursday => Self::Thursday,
            jiff::civil::Weekday::Friday => Self::Friday,
            jiff::civil::Weekday::Saturday => Self::Saturday,
            jiff::civil::Weekday::Sunday => Self::Sunday,
        }
    }
}

/// Ordinal weekday within a month for monthly maintenance schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NthWeekday {
    First,
    Second,
    Third,
    Fourth,
    Last,
}

/// Calendar schedule for `prune` / `check` destination maintenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MaintenanceEntrySchedule {
    ManualOnly,
    Daily {
        hour: u8,
        minute: u8,
    },
    Weekly {
        weekday: Weekday,
        hour: u8,
        minute: u8,
    },
    Monthly {
        nth: NthWeekday,
        weekday: Weekday,
        hour: u8,
        minute: u8,
    },
}

impl MaintenanceEntrySchedule {
    fn default_prune() -> Self {
        Self::Weekly {
            weekday: Weekday::Sunday,
            hour: 12,
            minute: 0,
        }
    }

    fn default_check() -> Self {
        Self::Monthly {
            nth: NthWeekday::First,
            weekday: Weekday::Sunday,
            hour: 12,
            minute: 0,
        }
    }

    fn validate(&self) -> Result<(), ModelError> {
        let (hour, minute) = match *self {
            Self::ManualOnly => return Ok(()),
            Self::Daily { hour, minute }
            | Self::Weekly { hour, minute, .. }
            | Self::Monthly { hour, minute, .. } => (hour, minute),
        };
        if hour >= 24 || minute >= 60 {
            return Err(ModelError::InvalidDestination(format!(
                "invalid maintenance time {hour:02}:{minute:02}"
            )));
        }
        Ok(())
    }
}

/// Maintenance schedule on a [`Destination`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSchedule {
    pub prune: MaintenanceEntrySchedule,
    pub check: MaintenanceEntrySchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune_interval_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_interval_days: Option<u32>,
}

impl Default for MaintenanceSchedule {
    fn default() -> Self {
        Self {
            prune: MaintenanceEntrySchedule::default_prune(),
            check: MaintenanceEntrySchedule::default_check(),
            prune_interval_days: None,
            check_interval_days: None,
        }
    }
}

impl MaintenanceSchedule {
    pub fn validate(&self) -> Result<(), ModelError> {
        self.prune.validate()?;
        self.check.validate()?;
        Ok(())
    }
}

/// The location part of a generic repository URL for comparing: without trailing slashes,
/// except one right after a colon, where `remote:/` (the root) and `remote:` (the remote's own
/// folder) are different folders.
fn generic_location(url: &str) -> String {
    let url = url.trim();
    let trimmed = url.trim_end_matches('/');
    if trimmed.ends_with(':') && trimmed.len() < url.len() {
        format!("{trimmed}/")
    } else {
        trimmed.to_string()
    }
}

/// Recorded active recovery kit metadata (the key created or connected as the destination's kit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveRecoveryKit {
    pub key_id: String,
    /// `created` of the recovery key as `key list` printed it when the kit was made.
    pub created: Option<String>,
    /// `userName@hostName` of the recovery key, for the role check before a later removal.
    pub user_host: Option<String>,
}

/// Cohesive recovery-kit state recorded on a [`Destination`].
///
/// Always carries at least an `active` kit or a `pending_removal` key (an empty state is
/// represented as `Destination::recovery_kit == None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryKitState {
    pub active: Option<ActiveRecoveryKit>,
    pub pending_removal: Option<PendingKeyRemoval>,
}

impl RecoveryKitState {
    /// Builds a state containing only an active recovery kit.
    pub fn active(
        key_id: impl Into<String>,
        created: Option<String>,
        user_host: Option<String>,
    ) -> Self {
        Self {
            active: Some(ActiveRecoveryKit {
                key_id: key_id.into(),
                created,
                user_host,
            }),
            pending_removal: None,
        }
    }

    /// Builds a state containing only a key pending removal (e.g. an aborted first kit flow).
    pub fn pending_only(pending: PendingKeyRemoval) -> Self {
        Self {
            active: None,
            pending_removal: Some(pending),
        }
    }

    /// Validates recovery kit invariants: non-empty state, non-blank identifiers/metadata, and
    /// distinct active vs. pending-removal key IDs.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.active.is_none() && self.pending_removal.is_none() {
            return Err(ModelError::InvalidDestination(
                "recovery_kit must have an active kit or a pending removal".to_string(),
            ));
        }
        if let Some(active) = &self.active {
            if active.key_id.trim().is_empty() {
                return Err(ModelError::InvalidDestination(
                    "recovery kit key_id must not be empty".to_string(),
                ));
            }
            if active
                .created
                .as_deref()
                .is_some_and(|s| s.trim().is_empty())
            {
                return Err(ModelError::InvalidDestination(
                    "recovery kit created timestamp must not be empty".to_string(),
                ));
            }
            if active
                .user_host
                .as_deref()
                .is_some_and(|s| s.trim().is_empty())
            {
                return Err(ModelError::InvalidDestination(
                    "recovery kit user_host must not be empty".to_string(),
                ));
            }
        }
        if let Some(pending) = &self.pending_removal {
            if pending.key_id.trim().is_empty() {
                return Err(ModelError::InvalidDestination(
                    "pending recovery key removal key_id must not be empty".to_string(),
                ));
            }
            if pending.user_host.trim().is_empty() {
                return Err(ModelError::InvalidDestination(
                    "pending recovery key removal user_host must not be empty".to_string(),
                ));
            }
            if pending.created.trim().is_empty() {
                return Err(ModelError::InvalidDestination(
                    "pending recovery key removal created must not be empty".to_string(),
                ));
            }
        }
        if let (Some(active), Some(pending)) = (&self.active, &self.pending_removal)
            && active.key_id.trim() == pending.key_id.trim()
        {
            return Err(ModelError::InvalidDestination(
                "recovery kit active key_id must not equal pending_removal key_id".to_string(),
            ));
        }
        Ok(())
    }
}

/// Validation strictness for destination fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DestinationValidationMode {
    /// Load-time / persisted rules: keeps legacy saved configs readable.
    Persisted,
    /// Strict entry rules for newly entered, added, or edited destinations.
    Input,
}

fn validate_destination_fields(
    name: &str,
    kind: &DestinationKind,
    mode: DestinationValidationMode,
) -> Result<(), ModelError> {
    if name.trim().is_empty() {
        return Err(ModelError::InvalidDestination(
            "destination name must not be empty".to_string(),
        ));
    }
    match kind {
        DestinationKind::Local { path } => {
            if path.as_os_str().is_empty() {
                return Err(ModelError::InvalidDestination(
                    "local destination path must not be empty".to_string(),
                ));
            }
            // restic gets the path as text: another path would be written to.
            let Some(text) = path.to_str().filter(|t| !t.contains('\0')) else {
                return Err(ModelError::InvalidDestination(format!(
                    "local destination path must be valid UTF-8 without NUL characters: ‘{}’",
                    path.display()
                )));
            };
            if local::kio_address_scheme(text).is_some() {
                return Err(NotALocalPath(local::address_for_display(text)).into());
            }
            if !path.is_absolute() {
                return Err(ModelError::InvalidDestination(format!(
                    "local destination path must be absolute: ‘{}’",
                    path.display()
                )));
            }
        }
        DestinationKind::Rest { url, .. } => {
            normalize_rest_url_to_ascii(url)?;
            if mode == DestinationValidationMode::Input {
                refuse_rest_login(url)?;
            }
        }
        DestinationKind::Sftp {
            host,
            port,
            user,
            path,
        } => {
            sftp::validate(host, *port, user, path)?;
            if mode == DestinationValidationMode::Input {
                sftp::refuse_parent_segments(path)?;
            }
        }
        DestinationKind::S3 {
            endpoint,
            bucket,
            path,
            region,
        } => {
            s3::validate(endpoint, bucket, path.as_deref())?;
            s3::validate_region(region.as_deref())?;
        }
        DestinationKind::Generic { url, env } => {
            generic::validate_url(url)?;
            match mode {
                DestinationValidationMode::Persisted => generic::validate_saved_env(env)?,
                DestinationValidationMode::Input => generic::validate_env(env)?,
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_destination_input_fields(
    name: &str,
    kind: &DestinationKind,
) -> Result<(), ModelError> {
    validate_destination_fields(name, kind, DestinationValidationMode::Input)
}

/// Configured backup repository (glossary: `Destination`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub id: DestinationId,
    pub name: String,
    pub kind: DestinationKind,
    pub secrets: DestinationSecretRefs,
    /// Cohesive recovery-kit state (active kit and/or key pending removal).
    pub recovery_kit: Option<RecoveryKitState>,
    /// An old everyday key that still has to be removed after the repository password was changed.
    pub daily_key_pending_removal: Option<PendingKeyRemoval>,
    /// Server-owned flag set when connecting to a read-only or append-only repository.
    pub read_only: bool,
    /// Server-owned flag set when a read-only destination's password has edge whitespace and must
    /// reach restic via `RESTIC_PASSWORD`.
    pub password_via_env: bool,
    pub maintenance: MaintenanceSchedule,
}

/// Flat TOML / D-Bus JSON representation of [`Destination`] for deserialization, preserving
/// existing `config.toml` keys and wire compatibility.
#[derive(Deserialize)]
struct DestinationWire {
    id: DestinationId,
    name: String,
    kind: DestinationKind,
    secrets: DestinationSecretRefs,
    #[serde(default)]
    recovery_kit_key_id: Option<String>,
    #[serde(default)]
    recovery_kit_created: Option<String>,
    #[serde(default)]
    recovery_kit_user_host: Option<String>,
    #[serde(default)]
    recovery_kit_pending_removal: Option<PendingKeyRemoval>,
    #[serde(default)]
    daily_key_pending_removal: Option<PendingKeyRemoval>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    password_via_env: bool,
    #[serde(default)]
    maintenance: MaintenanceSchedule,
}

/// Borrowed flat TOML / D-Bus JSON view of [`Destination`] for zero-allocation serialization.
#[derive(Serialize)]
struct DestinationWireRef<'a> {
    id: &'a DestinationId,
    name: &'a str,
    kind: &'a DestinationKind,
    secrets: &'a DestinationSecretRefs,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_key_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_created: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_user_host: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_kit_pending_removal: Option<&'a PendingKeyRemoval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    daily_key_pending_removal: Option<&'a PendingKeyRemoval>,
    #[serde(skip_serializing_if = "Not::not")]
    read_only: bool,
    #[serde(skip_serializing_if = "Not::not")]
    password_via_env: bool,
    maintenance: &'a MaintenanceSchedule,
}

impl Serialize for Destination {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let active = self.recovery_kit.as_ref().and_then(|s| s.active.as_ref());
        let pending = self
            .recovery_kit
            .as_ref()
            .and_then(|s| s.pending_removal.as_ref());
        let wire = DestinationWireRef {
            id: &self.id,
            name: &self.name,
            kind: &self.kind,
            secrets: &self.secrets,
            recovery_kit_key_id: active.map(|a| a.key_id.as_str()),
            recovery_kit_created: active.and_then(|a| a.created.as_deref()),
            recovery_kit_user_host: active.and_then(|a| a.user_host.as_deref()),
            recovery_kit_pending_removal: pending,
            daily_key_pending_removal: self.daily_key_pending_removal.as_ref(),
            read_only: self.read_only,
            password_via_env: self.password_via_env,
            maintenance: &self.maintenance,
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Destination {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = DestinationWire::deserialize(deserializer)?;
        let active = match wire.recovery_kit_key_id {
            Some(key_id) => Some(ActiveRecoveryKit {
                key_id,
                created: wire.recovery_kit_created,
                user_host: wire.recovery_kit_user_host,
            }),
            None => {
                if wire.recovery_kit_created.is_some() || wire.recovery_kit_user_host.is_some() {
                    return Err(serde::de::Error::custom(
                        "recovery_kit_created and recovery_kit_user_host require recovery_kit_key_id",
                    ));
                }
                None
            }
        };
        let recovery_kit = if active.is_some() || wire.recovery_kit_pending_removal.is_some() {
            let state = RecoveryKitState {
                active,
                pending_removal: wire.recovery_kit_pending_removal,
            };
            state.validate().map_err(serde::de::Error::custom)?;
            Some(state)
        } else {
            None
        };
        if let Some(daily) = &wire.daily_key_pending_removal {
            daily
                .validate("pending daily key removal")
                .map_err(serde::de::Error::custom)?;
            if let Some(active) = recovery_kit.as_ref().and_then(|s| s.active.as_ref())
                && active.key_id.trim() == daily.key_id.trim()
            {
                return Err(serde::de::Error::custom(
                    "recovery kit active key_id must not equal daily_key_pending_removal key_id",
                ));
            }
        }
        Ok(Self {
            id: wire.id,
            name: wire.name,
            kind: wire.kind,
            secrets: wire.secrets,
            recovery_kit,
            daily_key_pending_removal: wire.daily_key_pending_removal,
            read_only: wire.read_only,
            password_via_env: wire.password_via_env,
            maintenance: wire.maintenance,
        })
    }
}

/// A key that is due for removal, with the data its role is checked against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingKeyRemoval {
    pub key_id: String,
    pub user_host: String,
    pub created: String,
}

impl PendingKeyRemoval {
    /// Validates that key ID, user/host, and creation timestamp are non-blank.
    pub fn validate(&self, label: &str) -> Result<(), ModelError> {
        if self.key_id.trim().is_empty() {
            return Err(ModelError::InvalidDestination(format!(
                "{label} key_id must not be empty"
            )));
        }
        if self.user_host.trim().is_empty() {
            return Err(ModelError::InvalidDestination(format!(
                "{label} user_host must not be empty"
            )));
        }
        if self.created.trim().is_empty() {
            return Err(ModelError::InvalidDestination(format!(
                "{label} created must not be empty"
            )));
        }
        Ok(())
    }
}

/// The recorded recovery key ID that counts as a kit: an empty or blank entry is no kit.
pub(crate) fn recorded_kit_key(recovery_kit_key_id: Option<&str>) -> Option<&str> {
    recovery_kit_key_id.filter(|id| !id.trim().is_empty())
}

impl Destination {
    /// The recorded active recovery kit entry, if non-blank.
    pub fn active_recovery_kit(&self) -> Option<&ActiveRecoveryKit> {
        self.recovery_kit
            .as_ref()
            .and_then(|state| state.active.as_ref())
            .filter(|active| !active.key_id.trim().is_empty())
    }

    /// The ID of the recovery key whose kit was recorded, if the destination has a kit.
    pub fn recovery_kit_key(&self) -> Option<&str> {
        recorded_kit_key(
            self.recovery_kit
                .as_ref()
                .and_then(|state| state.active.as_ref())
                .map(|active| active.key_id.as_str()),
        )
    }

    /// The recovery key still pending removal, if any.
    pub fn pending_kit_removal(&self) -> Option<&PendingKeyRemoval> {
        self.recovery_kit
            .as_ref()
            .and_then(|state| state.pending_removal.as_ref())
    }

    /// Whether a recovery kit is recorded for this destination.
    pub fn has_recovery_kit(&self) -> bool {
        self.recovery_kit_key().is_some()
    }

    /// Records `active` as the active recovery kit, optionally updating `pending_removal`
    /// (preserves any existing `pending_removal` when `pending` is `None`).
    pub fn set_active_recovery_kit(
        &mut self,
        active: ActiveRecoveryKit,
        pending: Option<PendingKeyRemoval>,
    ) {
        let existing_pending = self
            .recovery_kit
            .take()
            .and_then(|state| state.pending_removal);
        self.recovery_kit = Some(RecoveryKitState {
            active: Some(active),
            pending_removal: pending.or(existing_pending),
        });
    }

    /// Records `pending` as a key due for removal, preserving any active recovery kit.
    pub fn set_pending_kit_removal(&mut self, pending: PendingKeyRemoval) {
        let active = self.recovery_kit.take().and_then(|state| state.active);
        self.recovery_kit = Some(RecoveryKitState {
            active,
            pending_removal: Some(pending),
        });
    }

    /// Clears `pending_removal`, collapsing `recovery_kit` to `None` when no active kit remains.
    pub fn clear_pending_kit_removal(&mut self) {
        if let Some(state) = &mut self.recovery_kit {
            state.pending_removal = None;
            if state.active.is_none() {
                self.recovery_kit = None;
            }
        }
    }

    /// Forgets the recovery kit and everything recorded with it.
    pub fn clear_recovery_kit(&mut self) {
        self.recovery_kit = None;
        self.daily_key_pending_removal = None;
    }

    /// Takes the recovery kit and everything recorded with it from `other`.
    pub fn take_recovery_kit_from(&mut self, other: &Destination) {
        self.recovery_kit = other.recovery_kit.clone();
        self.daily_key_pending_removal = other.daily_key_pending_removal.clone();
    }
}

impl Destination {
    /// Creates a new validated [`Destination`] with a freshly generated [`DestinationId`].
    pub fn new(name: impl Into<String>, kind: DestinationKind) -> Result<Self, ModelError> {
        let id = DestinationId::generate()?;
        Self::with_id(id, name, kind)
    }

    /// Creates a validated [`Destination`] with a pre-assigned [`DestinationId`].
    pub fn with_id(
        id: DestinationId,
        name: impl Into<String>,
        kind: DestinationKind,
    ) -> Result<Self, ModelError> {
        let name = name.into();
        let dest = Self {
            secrets: DestinationSecretRefs::for_destination(&id, &kind),
            id,
            name,
            kind,
            recovery_kit: None,
            daily_key_pending_removal: None,
            read_only: false,
            password_via_env: false,
            maintenance: MaintenanceSchedule::default(),
        };
        dest.validate()?;
        Ok(dest)
    }

    fn validate_with_mode(&self, mode: DestinationValidationMode) -> Result<(), ModelError> {
        validate_destination_fields(&self.name, &self.kind, mode)?;
        if self.secrets.repo_password_ref.trim().is_empty() {
            return Err(ModelError::InvalidDestination(
                "repo_password_ref must not be empty".to_string(),
            ));
        }
        if let Some(kit) = &self.recovery_kit {
            kit.validate()?;
        }
        if let Some(daily) = &self.daily_key_pending_removal {
            daily.validate("pending daily key removal")?;
            if let Some(kit_id) = self.recovery_kit_key()
                && kit_id.trim() == daily.key_id.trim()
            {
                return Err(ModelError::InvalidDestination(
                    "recovery kit active key_id must not equal daily_key_pending_removal key_id"
                        .to_string(),
                ));
            }
        }
        self.maintenance.validate()?;
        Ok(())
    }

    /// Validates persisted invariants on this destination (load-time rules, secrets reference,
    /// cohesive `RecoveryKitState`, and maintenance schedule).
    pub fn validate(&self) -> Result<(), ModelError> {
        self.validate_with_mode(DestinationValidationMode::Persisted)
    }

    /// Validates persisted invariants plus the strict entry rules for a destination that is
    /// entered, added, or changed (no login in REST URL, no `..` in SFTP path, no reserved
    /// variable names in Generic env).
    pub fn validate_input(&self) -> Result<(), ModelError> {
        self.validate_with_mode(DestinationValidationMode::Input)
    }
}

/// Backup definition: Source -> Destination pair (glossary: `Backup`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    pub id: BackupId,
    pub name: String,
    pub source: Source,
    pub destination_id: DestinationId,
    #[serde(default)]
    pub excludes: ExcludeRules,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default)]
    pub run_conditions: RunConditions,
    #[serde(default)]
    pub retention: RetentionPolicy,
    /// Optional per-backup override for missed-slot overdue threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overdue_threshold: Option<u32>,
    /// The backup of another computer this one was taken over from; its ID stays listed as
    /// adoptable elsewhere, but not on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_from: Option<BackupId>,
}

fn validate_source_path(path: &Path) -> Result<(), ModelError> {
    if path.as_os_str().is_empty() {
        return Err(ModelError::InvalidBackup(
            "backup source path must not be empty".to_string(),
        ));
    }
    let Some(utf8) = path.to_str() else {
        return Err(ModelError::InvalidBackup(
            "backup source path must be valid UTF-8".to_string(),
        ));
    };
    if utf8.contains('\0') {
        return Err(ModelError::InvalidBackup(
            "backup source path must not contain NUL".to_string(),
        ));
    }
    if !path.is_absolute() {
        return Err(ModelError::InvalidBackup(format!(
            "backup source path must be absolute: '{}'",
            path.display()
        )));
    }
    Ok(())
}

impl Backup {
    /// Creates a new validated [`Backup`] with a fresh random [`BackupId`].
    pub fn new(
        name: impl Into<String>,
        source: Source,
        destination_id: DestinationId,
    ) -> Result<Self, ModelError> {
        let id = BackupId::generate()?;
        Self::with_id(id, name, source, destination_id)
    }

    /// Creates a validated [`Backup`] with a pre-assigned [`BackupId`].
    pub fn with_id(
        id: BackupId,
        name: impl Into<String>,
        source: Source,
        destination_id: DestinationId,
    ) -> Result<Self, ModelError> {
        let backup = Self {
            id,
            name: name.into(),
            source,
            destination_id,
            excludes: ExcludeRules::default(),
            schedule: Schedule::default(),
            run_conditions: RunConditions::default(),
            retention: RetentionPolicy::default(),
            overdue_threshold: None,
            adopted_from: None,
        };
        backup.validate()?;
        Ok(backup)
    }

    /// Effective overdue threshold in missed slots (`>= 1`), falling back to `global_default`.
    pub(crate) fn effective_overdue_threshold(&self, global_default: u32) -> u32 {
        self.overdue_threshold.unwrap_or(global_default).max(1)
    }

    /// Renames the backup while keeping its [`BackupId`] immutable.
    pub fn rename(&mut self, name: impl Into<String>) -> Result<(), ModelError> {
        let next = name.into();
        if next.trim().is_empty() {
            return Err(ModelError::InvalidBackup(
                "backup name must not be empty".to_string(),
            ));
        }
        self.name = next;
        Ok(())
    }

    /// Updates the backup source while keeping its [`BackupId`] immutable.
    pub fn set_source(&mut self, source: Source) -> Result<(), ModelError> {
        validate_source_path(&source.path)?;
        self.source = source;
        Ok(())
    }

    /// Assigns this backup to another [`DestinationId`], keeping `self.id` stable.
    pub(crate) fn reassign_destination(&mut self, destination_id: DestinationId) {
        self.destination_id = destination_id;
    }

    /// Returns the restic snapshot tag identifying this backup (`kestic:<backup-id>`).
    pub fn tag(&self) -> String {
        format!("{BACKUP_TAG_PREFIX}{}", self.id)
    }

    /// Returns the restic metadata snapshot tag (`kestic-meta:<backup-id>`).
    pub fn meta_tag(&self) -> String {
        format!("{META_TAG_PREFIX}{}", self.id)
    }

    /// Validates invariants on this backup definition.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.name.trim().is_empty() {
            return Err(ModelError::InvalidBackup(
                "backup name must not be empty".to_string(),
            ));
        }
        validate_source_path(&self.source.path)?;
        if matches!(self.overdue_threshold, Some(0)) {
            return Err(ModelError::InvalidBackup(
                "overdue_threshold must be at least 1".to_string(),
            ));
        }
        self.schedule.validate()?;
        self.excludes.validate()?;
        self.retention.validate()?;
        Ok(())
    }
}

/// Relationship between two nested source paths on the same destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NestedRelationship {
    /// Candidate source is a subdirectory of `other_backup` (`candidate` inside `other`).
    ContainedIn,
    /// Candidate source encloses `other_backup` (`other` inside `candidate`).
    Contains,
    /// Identical normalized source path.
    SamePath,
}

/// Warning entry for nested sources on the same destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedSourceConflict {
    pub other_backup_id: BackupId,
    pub other_backup_name: String,
    pub other_source_path: PathBuf,
    pub relationship: NestedRelationship,
}

fn classify_component_nesting(a: &Path, b: &Path) -> Option<NestedRelationship> {
    let na = normalize_lexical_path(a);
    let nb = normalize_lexical_path(b);
    let ca: Vec<_> = na.components().collect();
    let cb: Vec<_> = nb.components().collect();
    if ca.is_empty() || cb.is_empty() {
        return None;
    }
    if ca == cb {
        Some(NestedRelationship::SamePath)
    } else if ca.starts_with(&cb) {
        Some(NestedRelationship::ContainedIn)
    } else if cb.starts_with(&ca) {
        Some(NestedRelationship::Contains)
    } else {
        None
    }
}

/// Checks whether `candidate_path` on `candidate_dest` nests with any existing backup
/// (excluding `candidate_id` if editing an existing backup).
pub fn check_nested_sources_for_candidate(
    candidate_id: Option<&BackupId>,
    candidate_path: &Path,
    candidate_dest: &DestinationId,
    backups: &[Backup],
) -> Vec<NestedSourceConflict> {
    let mut conflicts = Vec::new();
    for other in backups {
        if candidate_id == Some(&other.id) {
            continue;
        }
        if &other.destination_id != candidate_dest {
            continue;
        }
        if let Some(rel) = classify_component_nesting(candidate_path, &other.source.path) {
            conflicts.push(NestedSourceConflict {
                other_backup_id: other.id.clone(),
                other_backup_name: other.name.clone(),
                other_source_path: other.source.path.clone(),
                relationship: rel,
            });
        }
    }
    conflicts
}

/// Computes all nested-source conflicts across `backups` (bidirectional: both sides get a warning,
/// strictly per destination and using component-wise path matching).
pub fn find_nested_source_warnings(
    backups: &[Backup],
) -> HashMap<BackupId, Vec<NestedSourceConflict>> {
    let mut map: HashMap<BackupId, Vec<NestedSourceConflict>> = HashMap::new();
    for b in backups {
        let conflicts = check_nested_sources_for_candidate(
            Some(&b.id),
            &b.source.path,
            &b.destination_id,
            backups,
        );
        if !conflicts.is_empty() {
            map.insert(b.id.clone(), conflicts);
        }
    }
    map
}
