// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Domain identifiers and model validation errors.

use crate::destination::generic::GenericInputError;
use crate::destination::local::NotALocalPath;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeSet;
use std::fmt;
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
define_entity_id!(
    OfferToken,
    "Dedicated ephemeral 8-char Base32 token identifying an old-daily-key removal offer."
);

impl std::borrow::Borrow<str> for OfferToken {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}
