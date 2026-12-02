// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destinations of the generic form: the restic repository URL of a backend without a form of
//! its own (Backblaze B2, Azure, Google Cloud, Swift, rclone) and the environment variables that
//! backend reads. Secret variables are kept only in the password store.

use crate::destination::types;
use crate::destination::types::RequiredProgram;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Repository schemes the generic form accepts.
const SCHEMES: [&str; 5] = ["b2", "azure", "gs", "swift", "rclone"];

/// An environment variable of a generic destination. The value of a secret variable is never
/// stored here, only in the password store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    #[serde(default)]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Why the fields of the generic form are refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GenericInputError {
    /// The repository URL does not start with a known scheme; carries what was entered.
    #[error("unsupported repository scheme in ‘{0}’: expected b2:, azure:, gs:, swift: or rclone:")]
    UnsupportedScheme(String),
    /// Only the scheme is there, no address of the backend after it.
    #[error("the repository URL ‘{0}’ has no address after the scheme")]
    MissingAddress(String),
    /// The address after the scheme starts with `-`, which the backend program would read as one
    /// of its options.
    #[error("the address in the repository URL ‘{0}’ must not start with ‘-’")]
    OptionLikeAddress(String),
    /// The variable name would override Kestic's own environment or is no valid name.
    #[error(
        "environment variable ‘{0}’ is not allowed: names are A-Z, 0-9 and _, and must not \
         override RESTIC_PASSWORD*, RESTIC_REPOSITORY*, RESTIC_KEY_HINT, PATH, HOME, LD_*, \
         XDG_*, DBUS_SESSION_BUS_ADDRESS, GCONV_PATH or TMPDIR"
    )]
    ReservedVariable(String),
    /// The variable name is given more than once.
    #[error("the environment variable ‘{0}’ is given twice")]
    DuplicateVariable(String),
    /// A value is stored for a secret variable; it belongs in the password store only.
    #[error("the value of the secret variable ‘{0}’ belongs in the password store")]
    SecretValueStored(String),
    /// An `rclone:` URL carries a secret parameter (`pass=`, `token=`, …); carries the parameter
    /// name. Secrets belong in a secret variable, which stays in the password store.
    #[error(
        "the rclone URL contains the secret parameter ‘{0}’: enter it as a secret environment \
         variable instead"
    )]
    SecretInUrl(String),
    /// The value contains a NUL byte, which no process environment can hold.
    #[error("the value of the environment variable ‘{0}’ contains a NUL byte")]
    NulInValue(String),
}

/// The scheme of `url` (`b2` for `b2:bucket:path`), if it is one of `SCHEMES`.
pub fn scheme(url: &str) -> Option<&'static str> {
    let (head, _) = url.trim().split_once(':')?;
    SCHEMES.iter().copied().find(|s| *s == head)
}

/// Checks the repository URL: a known scheme followed by the backend's address.
pub fn validate_url(url: &str) -> Result<(), GenericInputError> {
    let trimmed = url.trim();
    if scheme(trimmed).is_none() || trimmed.chars().any(char::is_control) {
        return Err(GenericInputError::UnsupportedScheme(trimmed.to_string()));
    }
    let address = trimmed.split_once(':').map_or("", |(_, rest)| rest.trim());
    if address.is_empty() {
        return Err(GenericInputError::MissingAddress(trimmed.to_string()));
    }
    // restic hands the address to the backend program (`rclone`), which would read a leading `-`
    // as one of its options.
    if address.starts_with('-') {
        return Err(GenericInputError::OptionLikeAddress(trimmed.to_string()));
    }
    // The URL is saved in the configuration and shown in restic's command line.
    if let Some(param) = secret_parameter(trimmed) {
        return Err(GenericInputError::SecretInUrl(param));
    }
    Ok(())
}

/// Checks a variable name: `[A-Z_][A-Z0-9_]*` and none of the names Kestic sets itself
/// (`RESTIC_PASSWORD*`, `RESTIC_REPOSITORY*`, `RESTIC_KEY_HINT`) or that redirect the process or the password
/// command it starts (`PATH`, `HOME`, `LD_*`, `XDG_*`, `DBUS_SESSION_BUS_ADDRESS`, `GCONV_PATH`,
/// `TMPDIR`).
pub fn validate_variable_name(name: &str) -> Result<(), GenericInputError> {
    let mut chars = name.chars();
    let well_formed = chars
        .next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    let reserved = name.starts_with("RESTIC_PASSWORD")
        || name.starts_with("RESTIC_REPOSITORY")
        || name.starts_with("LD_")
        || name.starts_with("XDG_")
        || [
            "RESTIC_KEY_HINT",
            "PATH",
            "HOME",
            "DBUS_SESSION_BUS_ADDRESS",
            "GCONV_PATH",
            "TMPDIR",
        ]
        .contains(&name);
    if !well_formed || reserved {
        return Err(GenericInputError::ReservedVariable(name.to_string()));
    }
    Ok(())
}

/// Names a saved destination may still carry: its configuration loads, the variable never
/// reaches restic, and entering or changing a destination refuses the name.
const REFUSED_ON_INPUT: [&str; 1] = ["RESTIC_KEY_HINT"];

/// Checks the variables: valid names, each name once, a value only for variables that are not
/// secret (and no NUL byte in it, which no process environment can hold).
pub fn validate_env(vars: &[EnvVar]) -> Result<(), GenericInputError> {
    check_env(vars, false)
}

/// [`validate_env`] for a saved configuration: also accepts the names in [`REFUSED_ON_INPUT`].
pub(crate) fn validate_saved_env(vars: &[EnvVar]) -> Result<(), GenericInputError> {
    check_env(vars, true)
}

fn check_env(vars: &[EnvVar], saved: bool) -> Result<(), GenericInputError> {
    let mut seen = std::collections::BTreeSet::new();
    for var in vars {
        if !(saved && REFUSED_ON_INPUT.contains(&var.name.as_str())) {
            validate_variable_name(&var.name)?;
        }
        if !seen.insert(var.name.as_str()) {
            return Err(GenericInputError::DuplicateVariable(var.name.clone()));
        }
        match (&var.value, var.secret) {
            (Some(_), true) => return Err(GenericInputError::SecretValueStored(var.name.clone())),
            (Some(value), false) if value.contains('\0') => {
                return Err(GenericInputError::NulInValue(var.name.clone()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Words in a variable or parameter name that mark it as a secret.
const SECRET_WORDS: [&str; 6] = ["KEY", "SECRET", "TOKEN", "PASS", "SAS", "CREDENTIAL"];

/// Whether «Geheim» is switched on for a new variable: its name contains `KEY`, `SECRET`,
/// `TOKEN`, `PASS` (also `PASSWORD`), `SAS` or `CREDENTIAL`.
pub fn secret_by_default(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    SECRET_WORDS.iter().any(|word| upper.contains(word))
}

/// The first parameter of an `rclone:` connection string (`rclone:remote,param=value:path` or
/// `rclone::backend,param=value:path`) whose name marks a secret, like [`secret_by_default`].
fn secret_parameter(url: &str) -> Option<String> {
    let rest = url.strip_prefix("rclone:")?;
    // Without a path after the remote (`rclone::backend,param=value`), the last colon is the
    // one that opens the remote.
    let remote = rest
        .rsplit_once(':')
        .map(|(remote, _)| remote)
        .filter(|remote| !remote.is_empty())
        .unwrap_or(rest);
    remote
        .split(',')
        .skip(1)
        .filter_map(|param| param.split_once('=').map(|(name, _)| name.trim()))
        // A parameter naming a file (`key_file`, `service_account_file`) holds a path.
        .filter(|name| !name.to_ascii_lowercase().ends_with("_file"))
        .find(|name| secret_by_default(name))
        .map(ToOwned::to_owned)
}

/// Password store kind of the secret variable `name`.
pub fn secret_kind(name: &str) -> String {
    format!("env_{name}")
}

/// The program restic needs for `url` besides itself: `rclone` for the scheme `rclone:`.
pub(super) fn required_program(url: &str) -> Option<RequiredProgram> {
    (scheme(url) == Some("rclone")).then_some(RequiredProgram::Rclone)
}

/// The program `kind` needs that is not in `search_path` (the `PATH` the daemon starts restic
/// with): `ssh` for SFTP, `rclone` for a generic destination with the scheme `rclone:`.
pub fn missing_program(
    kind: &crate::model::DestinationKind,
    search_path: Option<&std::ffi::OsStr>,
) -> Option<RequiredProgram> {
    let program = match kind {
        crate::model::DestinationKind::Generic { url, .. } => required_program(url)?,
        crate::model::DestinationKind::Sftp { .. } => RequiredProgram::Ssh,
        _ => return None,
    };
    Some(program).filter(|p| !types::program_in_path(p.executable(), search_path))
}

/// Variables of which an `azure:` destination needs one: without them restic would log in with
/// the user's Azure CLI login or a managed identity it finds by itself.
const AZURE_CREDENTIALS: [&str; 3] = [
    "AZURE_ACCOUNT_KEY",
    "AZURE_ACCOUNT_SAS",
    AZURE_FORCE_CLI_CREDENTIAL,
];

/// With the value `true`, restic logs in to Azure with the user's Azure CLI login; any other
/// value lets it search for credentials by itself.
const AZURE_FORCE_CLI_CREDENTIAL: &str = "AZURE_FORCE_CLI_CREDENTIAL";

/// Variables of which a `gs:` destination needs one: without them restic would use the user's
/// gcloud login or the metadata server of the machine.
const GS_CREDENTIALS: [&str; 2] = ["GOOGLE_ACCESS_TOKEN", "GOOGLE_APPLICATION_CREDENTIALS"];

/// The value of a secret variable, as far as it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnteredSecret<'a> {
    /// No value.
    Missing,
    /// A value is saved in the password store, but not at hand (editing in the form).
    Saved,
    Value(&'a str),
}

/// The credential variables a destination at `url` lacks, as the text that names them
/// (`AZURE_ACCOUNT_KEY, AZURE_ACCOUNT_SAS, AZURE_FORCE_CLI_CREDENTIAL=true`), when its backend
/// needs one of them entered in the destination and none of them is; `None` otherwise.
/// `secret` gives the value of a secret variable.
pub fn missing_credentials<'a>(
    url: &str,
    env: &[EnvVar],
    secret: impl Fn(&str) -> EnteredSecret<'a>,
) -> Option<String> {
    let names: &[&str] = match scheme(url)? {
        "azure" => &AZURE_CREDENTIALS,
        "gs" => &GS_CREDENTIALS,
        _ => return None,
    };
    let entered = |name: &str| {
        let Some(var) = allowed(env).find(|v| v.name == name) else {
            return false;
        };
        let value = if var.secret {
            secret(name)
        } else {
            var.value
                .as_deref()
                .map_or(EnteredSecret::Missing, EnteredSecret::Value)
        };
        match value {
            EnteredSecret::Missing => false,
            EnteredSecret::Saved => true,
            EnteredSecret::Value(v) if name == AZURE_FORCE_CLI_CREDENTIAL => parses_as_true(v),
            EnteredSecret::Value(v) => !v.trim().is_empty(),
        }
    };
    if names.iter().any(|name| entered(name)) {
        return None;
    }
    let listed: Vec<String> = names
        .iter()
        .map(|name| {
            if *name == AZURE_FORCE_CLI_CREDENTIAL {
                format!("{name}=true")
            } else {
                (*name).to_string()
            }
        })
        .collect();
    Some(listed.join(", "))
}

/// Whether restic reads `value` as true (Go's `strconv.ParseBool`).
fn parses_as_true(value: &str) -> bool {
    ["1", "t", "T", "TRUE", "true", "True"].contains(&value)
}

/// The variables that may reach restic: a hand-edited configuration with a reserved name is
/// refused when loaded, and this filter keeps such a name out of the process even so.
pub(crate) fn allowed(vars: &[EnvVar]) -> impl Iterator<Item = &EnvVar> {
    vars.iter()
        .filter(|v| validate_variable_name(&v.name).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_needs_an_address_after_it() {
        assert_eq!(scheme("b2:bucket:path"), Some("b2"));
        assert_eq!(
            validate_url("rclone:"),
            Err(GenericInputError::MissingAddress("rclone:".to_string()))
        );
        assert!(validate_url("rclone:remote:backup").is_ok());
        assert!(validate_url("rclone:--log-file=/tmp/x").is_err());
        assert!(validate_url("gs:bucket:/\u{0}").is_err());
    }

    #[test]
    fn secret_value_is_not_stored_in_the_variable() {
        let var = EnvVar {
            name: "B2_ACCOUNT_KEY".to_string(),
            secret: true,
            value: Some("x".to_string()),
        };
        assert!(matches!(
            validate_env(&[var]),
            Err(GenericInputError::SecretValueStored(_))
        ));
    }
}
