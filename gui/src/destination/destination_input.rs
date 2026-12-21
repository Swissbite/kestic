// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Fields of the destination form: the destination they make and its connection test.

use crate::i18n::{dbus_error_text, i18n, tr, tr_text};
use crate::ui_texts::GuiText;
use kestic_core::destination::generic::{EnteredSecret, EnvVar, GenericInputError};
use kestic_core::destination::local::NotALocalPath;
use kestic_core::destination::{generic, sftp};
use kestic_core::model::{Destination, DestinationId, DestinationKind, ModelError};
use kestic_daemon::dbus_api::{BackendSecrets, ConnectionTestResultDto, KesticDbusError};
use kestic_i18n::codes::{ConnectionTestCode, ServiceErrorCode};
use kestic_i18n::messages::{
    Message, REST_ADDRESS_WITH_LOGIN, SFTP_PATH_WITH_PARENT, connection_test_text,
    sftp_not_writable_message,
};
use std::path::PathBuf;

#[derive(serde::Deserialize)]
struct DestinationFieldsInput {
    #[serde(default)]
    id: Option<String>,
    kind: String,
    name: String,
    location: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    bucket: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    region: String,
    /// SFTP server; `path` and `username` hold the path and the user.
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: Option<u16>,
    /// Variables of the generic form; the value of a secret one goes in `backendSecretsJson()`.
    #[serde(default)]
    env: Vec<EnvFieldInput>,
}

#[derive(serde::Deserialize)]
struct EnvFieldInput {
    name: String,
    #[serde(default)]
    secret: bool,
    /// For a secret variable only in the check of the credential variables
    /// ([`generic_credentials_error`]); it never goes into the destination.
    #[serde(default)]
    value: String,
    /// A secret variable left empty while editing keeps its saved value.
    #[serde(default)]
    saved: bool,
}

impl EnvFieldInput {
    fn into_env_var(self) -> EnvVar {
        EnvVar {
            name: self.name.trim().to_string(),
            secret: self.secret,
            value: (!self.secret).then_some(self.value),
        }
    }
}

/// Failed connection test with `code` and its detail.
fn failed_test(code: ConnectionTestCode, detail: String) -> ConnectionTestResultDto {
    ConnectionTestResultDto {
        ok: false,
        error_kind: Some(code),
        detail,
        notes: Vec::new(),
        program: None,
        host_key: None,
        detected_mode: None,
    }
}

/// Why the fields of the destination form do not make a [`Destination`].
pub(crate) enum DestinationInputError {
    /// A refusal with its own text: a network address of the file dialog as path
    /// (`not_a_local_path`), an unknown scheme or a refused variable of the generic form.
    Coded(ConnectionTestCode, String),
    Invalid(String),
}

impl DestinationInputError {
    /// Message in the GUI language.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Coded(code, detail) => tr_text(&code.text(detail)),
            Self::Invalid(err) => err.clone(),
        }
    }
}

fn input_error(err: ModelError) -> DestinationInputError {
    match err {
        ModelError::NotALocalPath(NotALocalPath(address)) => {
            DestinationInputError::Coded(ConnectionTestCode::NotALocalPath, address)
        }
        ModelError::Generic(generic) => generic_error(generic),
        ModelError::LoginInRestAddress => {
            DestinationInputError::Invalid(tr(&Message::new(REST_ADDRESS_WITH_LOGIN)))
        }
        ModelError::ParentSegmentInSftpPath => {
            DestinationInputError::Invalid(tr(&Message::new(SFTP_PATH_WITH_PARENT)))
        }
        other => DestinationInputError::Invalid(other.to_string()),
    }
}

fn generic_error(err: GenericInputError) -> DestinationInputError {
    match err {
        GenericInputError::UnsupportedScheme(url) => {
            DestinationInputError::Coded(ConnectionTestCode::UnsupportedScheme, url)
        }
        GenericInputError::SecretInUrl(param) => {
            DestinationInputError::Coded(ConnectionTestCode::SecretInUrl, param)
        }
        GenericInputError::ReservedVariable(name) if name.is_empty() => {
            DestinationInputError::Invalid(i18n("Enter a name for every variable.").to_string())
        }
        GenericInputError::ReservedVariable(name) => {
            DestinationInputError::Coded(ConnectionTestCode::ReservedVariable, name)
        }
        GenericInputError::MissingAddress(_) => DestinationInputError::Invalid(
            i18n("Enter the address of the storage after the scheme.").to_string(),
        ),
        GenericInputError::OptionLikeAddress(_) => DestinationInputError::Invalid(
            i18n("The address after the scheme must not start with ‘-’.").to_string(),
        ),
        GenericInputError::DuplicateVariable(name) => {
            DestinationInputError::Invalid(i18n("The variable ‘%1’ is given twice.").subs(&[&name]))
        }
        GenericInputError::NulInValue(name) => DestinationInputError::Invalid(
            i18n("The value of ‘%1’ contains a character that cannot be passed on.").subs(&[&name]),
        ),
        other @ GenericInputError::SecretValueStored(_) => {
            DestinationInputError::Invalid(other.to_string())
        }
    }
}

/// Why `core` refuses the repository URL of the generic form, as on saving; `None` when it is
/// accepted. The form keeps «Test Connection», and so adding the destination, locked while there
/// is one.
pub(crate) fn generic_url_error(url: &str) -> Option<DestinationInputError> {
    generic::validate_url(url).err().map(generic_error)
}

/// Why `core` refuses the address of the REST form as entered: a user name or password in it;
/// `None` when it has none. The form keeps «Test Connection», and so adding or saving the
/// destination, locked while there is one.
pub(crate) fn rest_url_error(url: &str) -> Option<DestinationInputError> {
    kestic_core::model::refuse_rest_login(url)
        .err()
        .map(input_error)
}

/// Why `core` refuses the variables of the generic form (`env_json`: the `env` list of
/// `fieldsJson()`); `None` when they are accepted.
pub(crate) fn generic_env_error(env_json: &str) -> Option<DestinationInputError> {
    let fields: Vec<EnvFieldInput> = match serde_json::from_str(env_json) {
        Ok(f) => f,
        Err(e) => return Some(DestinationInputError::Invalid(e.to_string())),
    };
    let env: Vec<EnvVar> = fields
        .into_iter()
        .map(EnvFieldInput::into_env_var)
        .collect();
    generic::validate_env(&env).err().map(generic_error)
}

/// Why the generic form lacks a credential variable its backend needs (an `azure:` or `gs:`
/// destination, see [`kestic_core::destination::generic::missing_credentials`]), naming the variables;
/// `env_json` holds the variables with the values of the secret ones as typed. `None` when one
/// is entered or the backend needs none.
pub(crate) fn generic_credentials_error(
    url: &str,
    env_json: &str,
) -> Option<DestinationInputError> {
    let fields: Vec<EnvFieldInput> = serde_json::from_str(env_json).ok()?;
    let secrets: Vec<(String, EnvFieldInput)> = fields
        .into_iter()
        .map(|f| (f.name.trim().to_string(), f))
        .collect();
    let env: Vec<EnvVar> = secrets
        .iter()
        .map(|(name, f)| EnvVar {
            name: name.clone(),
            secret: f.secret,
            value: (!f.secret).then(|| f.value.clone()),
        })
        .collect();
    generic::missing_credentials(url, &env, |name| {
        match secrets.iter().find(|(n, _)| n == name) {
            Some((_, f)) if !f.value.is_empty() => EnteredSecret::Value(&f.value),
            Some((_, f)) if f.saved => EnteredSecret::Saved,
            _ => EnteredSecret::Missing,
        }
    })
    .map(|variables| {
        DestinationInputError::Coded(ConnectionTestCode::CredentialsNotEntered, variables)
    })
}

/// The destination and its backend credentials from the form, or the result of a test that
/// the form's input already fails.
pub(crate) fn connection_test_input(
    fields_json: &str,
    backend_secrets_json: &str,
) -> Result<(Destination, BackendSecrets), ConnectionTestResultDto> {
    let dest = match destination_from_fields(None, fields_json) {
        Ok(d) => d,
        Err(DestinationInputError::Coded(code, detail)) => {
            return Err(failed_test(code, detail));
        }
        Err(DestinationInputError::Invalid(err)) => {
            let detail = if err.is_empty() {
                GuiText::FillRequiredFields.text()
            } else {
                err
            };
            return Err(failed_test(ConnectionTestCode::InvalidInput, detail));
        }
    };
    let backend = BackendSecrets::parse(backend_secrets_json)
        .map_err(|err| failed_test(ConnectionTestCode::InvalidInput, err))?;
    Ok((dest, backend))
}

/// The result of the daemon's connection test as the form shows it: `Err` from the bus (no
/// connection) or from the daemon becomes a failed test.
pub(crate) fn connection_test_outcome(
    answer: Result<Result<ConnectionTestResultDto, KesticDbusError>, String>,
) -> ConnectionTestResultDto {
    match answer {
        Ok(Ok(res)) => res,
        // Already translated: the text of the D-Bus error name.
        Ok(Err(err)) => failed_test(ConnectionTestCode::Internal, dbus_error_text(&err)),
        Err(err) => failed_test(ConnectionTestCode::DaemonUnreachable, err),
    }
}

/// Text shown for a connection test result in the GUI language; SFTP `not_writable` failures show
/// the Synology shared-folder hint.
pub(crate) fn connection_test_message_text(res: &ConnectionTestResultDto, is_sftp: bool) -> String {
    if !res.ok && is_sftp && res.error_kind == Some(ConnectionTestCode::NotWritable) {
        return tr(&sftp_not_writable_message());
    }
    tr_text(&connection_test_text(res.ok, res.error_kind, &res.detail))
}

/// Text shown for a failed destination save/update call in the GUI language; SFTP `NotWritable`
/// shows the Synology shared-folder hint.
pub(crate) fn destination_action_error_text(err: &KesticDbusError, is_sftp: bool) -> String {
    if is_sftp && err.code() == ServiceErrorCode::NotWritable {
        return tr(&sftp_not_writable_message());
    }
    dbus_error_text(err)
}

fn non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// The S3 and SFTP fields of the destination form as QML has them (`fieldChecks` in
/// `DestinationDraft.qml`).
#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct FieldsToCheck {
    endpoint: String,
    bucket: String,
    s3_path: String,
    region: String,
    host: String,
    port: String,
    username: String,
    sftp_path: String,
}

/// Which S3 and SFTP fields `core` accepts, each as a boolean of the same name, for the form's
/// messages next to the fields; unreadable input accepts nothing. `sftpPathError` holds the
/// message for a `..` folder in the SFTP path in the GUI language, else is empty.
pub(crate) fn field_checks(fields_json: &str) -> serde_json::Value {
    use kestic_core::destination::{s3, sftp};
    let f: FieldsToCheck = serde_json::from_str(fields_json).unwrap_or_default();
    let s3_path = f.s3_path.trim();
    let sftp_path_error = sftp::refuse_parent_segments(&f.sftp_path)
        .err()
        .map(|err| input_error(err).text());
    serde_json::json!({
        "endpoint": s3::normalized_endpoint(&f.endpoint).is_ok(),
        "bucket": s3::is_valid_bucket_name(f.bucket.trim()),
        "s3Path": s3_path.is_empty() || s3::check_path(s3_path).is_ok(),
        "region": s3::validate_region(Some(&f.region)).is_ok(),
        "host": sftp::is_valid_host(&f.host),
        "port": sftp::parse_port(&f.port).is_some(),
        "username": sftp::is_valid_user(&f.username),
        "sftpPath": sftp::check_path(&f.sftp_path).is_ok() && sftp_path_error.is_none(),
        "sftpPathError": sftp_path_error.unwrap_or_default(),
    })
}

/// The `revision` an edit page adds to the form fields (empty without one).
pub(crate) fn revision_of_fields(fields_json: &str) -> String {
    #[derive(serde::Deserialize)]
    struct WithRevision {
        #[serde(default)]
        revision: String,
    }
    serde_json::from_str::<WithRevision>(fields_json).map_or_else(|_| String::new(), |f| f.revision)
}

/// [`destination_from_fields`] with the error as text in the GUI language.
pub(crate) fn build_destination(
    existing_id: Option<&str>,
    fields_json: &str,
) -> Result<Destination, String> {
    destination_from_fields(existing_id, fields_json).map_err(|e| e.text())
}

/// Destination from the fields of the destination form (`fieldsJson()` in QML).
fn destination_from_fields(
    existing_id: Option<&str>,
    fields_json: &str,
) -> Result<Destination, DestinationInputError> {
    let fields: DestinationFieldsInput = serde_json::from_str(fields_json)
        .map_err(|e| DestinationInputError::Invalid(e.to_string()))?;
    let trimmed_loc = fields.location.trim();
    let trimmed_name = fields.name.trim();
    let trimmed_user = fields.username.trim();
    let dest_kind = match fields.kind.as_str() {
        "rest" => DestinationKind::Rest {
            url: trimmed_loc.to_string(),
            username: (!trimmed_user.is_empty()).then(|| trimmed_user.to_string()),
        },
        "sftp" => DestinationKind::Sftp {
            host: fields.host.trim().to_string(),
            port: fields.port.unwrap_or(sftp::DEFAULT_PORT),
            user: trimmed_user.to_string(),
            path: fields.path.trim().to_string(),
        },
        "s3" => DestinationKind::S3 {
            endpoint: fields.endpoint.trim().to_string(),
            bucket: fields.bucket.trim().to_string(),
            path: non_empty(&fields.path),
            region: non_empty(&fields.region),
        },
        "generic" => DestinationKind::Generic {
            url: trimmed_loc.to_string(),
            env: fields
                .env
                .into_iter()
                .map(EnvFieldInput::into_env_var)
                .collect(),
        },
        _ => DestinationKind::Local {
            path: PathBuf::from(trimmed_loc),
        },
    };
    let id_opt = existing_id
        .filter(|s| !s.is_empty())
        .or_else(|| fields.id.as_deref().filter(|s| !s.is_empty()));
    let dest = if let Some(raw_id) = id_opt {
        let id = DestinationId::parse(raw_id)
            .map_err(|e| DestinationInputError::Invalid(e.to_string()))?;
        Destination::with_id(id, trimmed_name, dest_kind).map_err(input_error)?
    } else {
        Destination::new(trimmed_name, dest_kind).map_err(input_error)?
    };
    dest.validate_input().map_err(input_error)?;
    Ok(dest)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct EnvVarDraft {
    #[serde(deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    secret: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    value: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    secret_touched: bool,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(<Option<T> as serde::Deserialize>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_null_string_with<'de, D>(deserializer: D, default: &str) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(
        <Option<String> as serde::Deserialize>::deserialize(deserializer)?
            .unwrap_or_else(|| default.to_string()),
    )
}

fn deserialize_null_kind<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    deserialize_null_string_with(d, "local")
}

fn deserialize_null_type_card<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    deserialize_null_string_with(d, "folder")
}

fn deserialize_null_setup_mode<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    deserialize_null_string_with(d, "init")
}

fn deserialize_null_port<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    deserialize_null_string_with(d, "22")
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DestinationPrefill {
    #[serde(deserialize_with = "deserialize_null_kind")]
    kind: String,
    #[serde(deserialize_with = "deserialize_null_type_card")]
    type_card: String,
    #[serde(deserialize_with = "deserialize_null_setup_mode")]
    setup_mode: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    location: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    username: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    endpoint: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    bucket: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    s3_path: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    region: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    host: String,
    #[serde(deserialize_with = "deserialize_null_port")]
    port: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    sftp_path: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    env: Vec<EnvVarDraft>,
}

impl Default for DestinationPrefill {
    fn default() -> Self {
        Self {
            kind: "local".to_string(),
            type_card: "folder".to_string(),
            setup_mode: "init".to_string(),
            name: String::new(),
            location: String::new(),
            username: String::new(),
            endpoint: String::new(),
            bucket: String::new(),
            s3_path: String::new(),
            region: String::new(),
            host: String::new(),
            port: "22".to_string(),
            sftp_path: String::new(),
            env: Vec::new(),
        }
    }
}

pub struct DestinationDraftStateRust {
    pub(crate) destination_id: cxx_qt_lib::QString,
    pub(crate) kind: cxx_qt_lib::QString,
    pub(crate) type_card: cxx_qt_lib::QString,
    pub(crate) setup_mode: cxx_qt_lib::QString,
    pub(crate) forced_connect_mode: bool,
    pub(crate) name: cxx_qt_lib::QString,
    pub(crate) last_auto_name: cxx_qt_lib::QString,
    pub(crate) drive_label: cxx_qt_lib::QString,
    pub(crate) location: cxx_qt_lib::QString,
    pub(crate) username: cxx_qt_lib::QString,
    pub(crate) rest_password: cxx_qt_lib::QString,
    pub(crate) endpoint: cxx_qt_lib::QString,
    pub(crate) bucket: cxx_qt_lib::QString,
    pub(crate) s3_path: cxx_qt_lib::QString,
    pub(crate) region: cxx_qt_lib::QString,
    pub(crate) access_key_id: cxx_qt_lib::QString,
    pub(crate) secret_access_key: cxx_qt_lib::QString,
    pub(crate) host: cxx_qt_lib::QString,
    pub(crate) port: cxx_qt_lib::QString,
    pub(crate) sftp_path: cxx_qt_lib::QString,
    pub(crate) repo_password: cxx_qt_lib::QString,
    pub(crate) repo_password_confirm: cxx_qt_lib::QString,
    pub(crate) as_recovery_passphrase: bool,
    pub(crate) connection_verified: bool,
    pub(crate) test_feedback: cxx_qt_lib::QString,
    pub(crate) test_feedback_ok: bool,
    pub(crate) test_note: cxx_qt_lib::QString,
    pub(crate) test_note_confirmed: bool,
    pub(crate) env_json: cxx_qt_lib::QString,
    pub(crate) stored_secret_names_json: cxx_qt_lib::QString,
    pub(crate) has_any_input: bool,
    pub(crate) test_input: cxx_qt_lib::QString,
    pub(crate) connection_key: cxx_qt_lib::QString,
    pub(crate) env_checks_json: cxx_qt_lib::QString,
    pub(crate) service_label_code: cxx_qt_lib::QString,
    pub(crate) cloud_service: cxx_qt_lib::QString,
}

impl Default for DestinationDraftStateRust {
    fn default() -> Self {
        let mut s = Self {
            destination_id: cxx_qt_lib::QString::default(),
            kind: cxx_qt_lib::QString::from("local"),
            type_card: cxx_qt_lib::QString::from("folder"),
            setup_mode: cxx_qt_lib::QString::from("init"),
            forced_connect_mode: false,
            name: cxx_qt_lib::QString::default(),
            last_auto_name: cxx_qt_lib::QString::default(),
            drive_label: cxx_qt_lib::QString::default(),
            location: cxx_qt_lib::QString::default(),
            username: cxx_qt_lib::QString::default(),
            rest_password: cxx_qt_lib::QString::default(),
            endpoint: cxx_qt_lib::QString::default(),
            bucket: cxx_qt_lib::QString::default(),
            s3_path: cxx_qt_lib::QString::default(),
            region: cxx_qt_lib::QString::default(),
            access_key_id: cxx_qt_lib::QString::default(),
            secret_access_key: cxx_qt_lib::QString::default(),
            host: cxx_qt_lib::QString::default(),
            port: cxx_qt_lib::QString::from("22"),
            sftp_path: cxx_qt_lib::QString::default(),
            repo_password: cxx_qt_lib::QString::default(),
            repo_password_confirm: cxx_qt_lib::QString::default(),
            as_recovery_passphrase: false,
            connection_verified: false,
            test_feedback: cxx_qt_lib::QString::default(),
            test_feedback_ok: false,
            test_note: cxx_qt_lib::QString::default(),
            test_note_confirmed: false,
            env_json: cxx_qt_lib::QString::from("[]"),
            stored_secret_names_json: cxx_qt_lib::QString::from("[]"),
            has_any_input: false,
            test_input: cxx_qt_lib::QString::default(),
            connection_key: cxx_qt_lib::QString::default(),
            env_checks_json: cxx_qt_lib::QString::from("[]"),
            service_label_code: cxx_qt_lib::QString::from("rclone"),
            cloud_service: cxx_qt_lib::QString::from("s3"),
        };
        s.connection_key = cxx_qt_lib::QString::from(&compute_connection_key(&s));
        s.test_input =
            cxx_qt_lib::QString::from(&compute_test_input(&s, &s.connection_key.to_string()));
        s
    }
}

fn parse_env(json: &cxx_qt_lib::QString) -> Vec<EnvVarDraft> {
    serde_json::from_str(&json.to_string()).unwrap_or_default()
}

fn parse_stored_names(json: &cxx_qt_lib::QString) -> Vec<String> {
    serde_json::from_str(&json.to_string()).unwrap_or_default()
}

fn host_from_url(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &raw[8..]
    } else if lower.starts_with("http://") {
        &raw[7..]
    } else {
        return String::new();
    };
    if let Some(bracketed) = rest.strip_prefix('[') {
        if let Some(close) = bracketed.find(']') {
            let before = &bracketed[..close];
            if !before.contains('/') {
                return before.to_string();
            }
        }
        let end = bracketed.find([':', '/']).unwrap_or(bracketed.len());
        return bracketed[..end].to_string();
    }
    let end = rest.find([':', '/']).unwrap_or(rest.len());
    rest[..end].to_string()
}

fn type_card_for_prefill(kind: &str, location: &str) -> String {
    match kind {
        "local" => "folder".to_string(),
        "s3" => "cloud".to_string(),
        "generic" => {
            if location.trim().starts_with("rclone:") {
                "rclone".to_string()
            } else {
                "cloud".to_string()
            }
        }
        other => other.to_string(),
    }
}

fn has_any_input_rust(draft: &DestinationDraftStateRust, env_count: i32) -> bool {
    let port = draft.port.to_string();
    let port_trimmed = port.trim();
    !draft.name.to_string().trim().is_empty()
        || !draft.location.to_string().trim().is_empty()
        || !draft.username.to_string().trim().is_empty()
        || !draft.rest_password.to_string().is_empty()
        || !draft.endpoint.to_string().trim().is_empty()
        || !draft.bucket.to_string().trim().is_empty()
        || !draft.s3_path.to_string().trim().is_empty()
        || !draft.region.to_string().trim().is_empty()
        || !draft.access_key_id.to_string().is_empty()
        || !draft.secret_access_key.to_string().is_empty()
        || !draft.host.to_string().trim().is_empty()
        || (!port_trimmed.is_empty() && port_trimmed != "22")
        || !draft.sftp_path.to_string().trim().is_empty()
        || !draft.repo_password.to_string().is_empty()
        || !draft.repo_password_confirm.to_string().is_empty()
        || env_count > 0
        || !parse_env(&draft.env_json).is_empty()
}

fn env_fields_of(env: &[EnvVarDraft]) -> Vec<EnvVarDraft> {
    env.iter()
        .map(|v| EnvVarDraft {
            name: v.name.trim().to_string(),
            secret: v.secret,
            value: if v.secret {
                String::new()
            } else {
                v.value.clone()
            },
            secret_touched: v.secret_touched,
        })
        .collect()
}

fn compute_connection_key(draft: &DestinationDraftStateRust) -> String {
    let env = env_fields_of(&parse_env(&draft.env_json))
        .into_iter()
        .map(|v| {
            serde_json::json!({
                "name": v.name,
                "secret": v.secret,
                "value": v.value,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!([
        draft.kind.to_string(),
        draft.location.to_string().trim(),
        draft.username.to_string().trim(),
        draft.endpoint.to_string().trim(),
        draft.bucket.to_string().trim(),
        draft.s3_path.to_string().trim(),
        draft.region.to_string().trim(),
        draft.host.to_string().trim(),
        draft.port.to_string().trim(),
        draft.sftp_path.to_string().trim(),
        env,
    ])
    .to_string()
}

fn compute_backend_secrets_json(draft: &DestinationDraftStateRust) -> String {
    match draft.kind.to_string().as_str() {
        "s3" => serde_json::json!({
            "s3_access_key_id": draft.access_key_id.to_string().trim(),
            "s3_secret_access_key": draft.secret_access_key.to_string().trim(),
        })
        .to_string(),
        "rest" => serde_json::json!({
            "rest_password": draft.rest_password.to_string(),
        })
        .to_string(),
        "generic" => {
            let mut env_map = serde_json::Map::new();
            for v in parse_env(&draft.env_json) {
                if v.secret && !v.value.is_empty() {
                    env_map.insert(v.name.trim().to_string(), v.value.into());
                }
            }
            serde_json::json!({ "env": env_map }).to_string()
        }
        _ => "{}".to_string(),
    }
}

fn compute_test_input(draft: &DestinationDraftStateRust, conn_key: &str) -> String {
    serde_json::json!([
        conn_key,
        draft.setup_mode.to_string(),
        draft.repo_password.to_string(),
        compute_backend_secrets_json(draft),
    ])
    .to_string()
}

fn compute_env_checks_json(draft: &DestinationDraftStateRust) -> String {
    let stored = parse_stored_names(&draft.stored_secret_names_json);
    let dest_id = draft.destination_id.to_string();
    let checks: Vec<_> = parse_env(&draft.env_json)
        .into_iter()
        .map(|v| {
            let name = v.name.trim().to_string();
            let saved = v.secret
                && v.value.is_empty()
                && !dest_id.is_empty()
                && stored.iter().any(|s| s == &name);
            serde_json::json!({
                "name": name,
                "secret": v.secret,
                "value": v.value,
                "saved": saved,
            })
        })
        .collect();
    serde_json::Value::Array(checks).to_string()
}

fn compute_cloud_service(draft: &DestinationDraftStateRust) -> String {
    if draft.kind.to_string() != "generic" {
        return "s3".to_string();
    }
    let loc = draft.location.to_string();
    match loc.find(':') {
        Some(pos) if pos > 0 => loc[..pos].to_string(),
        _ => String::new(),
    }
}

fn compute_service_label_code(draft: &DestinationDraftStateRust) -> &'static str {
    let loc = draft.location.to_string();
    match loc.split(':').next().unwrap_or("") {
        "b2" => "backblaze_b2",
        "azure" => "azure",
        "gs" => "google_cloud",
        "swift" => "swift",
        _ => "rclone",
    }
}

use crate::models::qobject;

impl qobject::DestinationDraftState {
    pub(crate) fn recompute(mut self: std::pin::Pin<&mut Self>, env_count: i32) {
        let has_input = has_any_input_rust(&self, env_count);
        let conn_key = compute_connection_key(&self);
        let test_in = compute_test_input(&self, &conn_key);
        let env_checks = compute_env_checks_json(&self);
        let cloud_svc = compute_cloud_service(&self);
        let svc_label = compute_service_label_code(&self);

        if *self.has_any_input() != has_input {
            self.as_mut().set_has_any_input(has_input);
        }
        if self.connection_key().to_string() != conn_key {
            self.as_mut()
                .set_connection_key(cxx_qt_lib::QString::from(&conn_key));
        }
        if self.test_input().to_string() != test_in {
            self.as_mut()
                .set_test_input(cxx_qt_lib::QString::from(&test_in));
        }
        if self.env_checks_json().to_string() != env_checks {
            self.as_mut()
                .set_env_checks_json(cxx_qt_lib::QString::from(&env_checks));
        }
        if self.cloud_service().to_string() != cloud_svc {
            self.as_mut()
                .set_cloud_service(cxx_qt_lib::QString::from(&cloud_svc));
        }
        if self.service_label_code().to_string() != svc_label {
            self.as_mut()
                .set_service_label_code(cxx_qt_lib::QString::from(svc_label));
        }
    }

    pub(crate) fn choose_card(mut self: std::pin::Pin<&mut Self>, card: &cxx_qt_lib::QString) {
        let card_str = card.to_string();
        self.as_mut()
            .set_type_card(cxx_qt_lib::QString::from(&card_str));
        if card_str == "rclone" {
            self.as_mut()
                .choose_generic(&cxx_qt_lib::QString::from("rclone"));
        } else {
            let kind = match card_str.as_str() {
                "rest" => "rest",
                "sftp" => "sftp",
                "cloud" => "s3",
                _ => "local",
            };
            self.as_mut().set_kind(cxx_qt_lib::QString::from(kind));
            self.as_mut().set_connection_verified(false);
            self.as_mut().recompute(0);
        }
    }

    pub(crate) fn choose_generic(mut self: std::pin::Pin<&mut Self>, scheme: &cxx_qt_lib::QString) {
        let scheme_str = scheme.to_string();
        let prefix = format!("{scheme_str}:");
        self.as_mut().set_kind(cxx_qt_lib::QString::from("generic"));
        if !self.location().to_string().starts_with(&prefix) {
            self.as_mut()
                .set_location(cxx_qt_lib::QString::from(&prefix));
        }
        self.as_mut().set_connection_verified(false);
        self.as_mut().recompute(0);
    }

    pub(crate) fn fields_json(&self) -> cxx_qt_lib::QString {
        let kind = self.kind().to_string();
        let path = if kind == "sftp" {
            self.sftp_path().to_string().trim().to_string()
        } else {
            self.s3_path().to_string().trim().to_string()
        };
        let port = sftp::parse_port(&self.port().to_string()).unwrap_or(sftp::DEFAULT_PORT);
        let env = if kind == "generic" {
            env_fields_of(&parse_env(self.env_json()))
        } else {
            Vec::new()
        };
        let mut map = serde_json::Map::new();
        map.insert("kind".into(), kind.into());
        map.insert("name".into(), self.name().to_string().trim().into());
        map.insert("location".into(), self.location().to_string().trim().into());
        map.insert("username".into(), self.username().to_string().trim().into());
        map.insert("endpoint".into(), self.endpoint().to_string().trim().into());
        map.insert("bucket".into(), self.bucket().to_string().trim().into());
        map.insert("path".into(), path.into());
        map.insert("region".into(), self.region().to_string().trim().into());
        map.insert("host".into(), self.host().to_string().trim().into());
        map.insert("port".into(), serde_json::Value::from(port));
        map.insert(
            "env".into(),
            serde_json::to_value(
                env.into_iter()
                    .map(|v| {
                        serde_json::json!({
                            "name": v.name,
                            "secret": v.secret,
                            "value": v.value,
                        })
                    })
                    .collect::<Vec<_>>(),
            )
            .unwrap_or(serde_json::Value::Array(Vec::new())),
        );
        let dest_id = self.destination_id().to_string();
        if !dest_id.is_empty() {
            map.insert("id".into(), dest_id.into());
        }
        cxx_qt_lib::QString::from(&serde_json::Value::Object(map).to_string())
    }

    pub(crate) fn backend_secrets_json(&self) -> cxx_qt_lib::QString {
        cxx_qt_lib::QString::from(&compute_backend_secrets_json(self))
    }

    pub(crate) fn suggested_name(&self) -> cxx_qt_lib::QString {
        let drive = self.drive_label().to_string();
        if self.type_card().to_string() == "drive" && !drive.trim().is_empty() {
            return cxx_qt_lib::QString::from(drive.trim());
        }
        let kind = self.kind().to_string();
        let loc = self.location().to_string();
        let suggested = match kind.as_str() {
            "local" => {
                let trimmed = loc.trim().trim_end_matches('/');
                trimmed
                    .rsplit_once('/')
                    .map_or(trimmed, |(_, tail)| tail)
                    .to_string()
            }
            "sftp" => self.host().to_string().trim().to_string(),
            "rest" => host_from_url(loc.trim()),
            "s3" => {
                let bucket = self.bucket().to_string();
                if !bucket.trim().is_empty() {
                    bucket.trim().to_string()
                } else {
                    host_from_url(self.endpoint().to_string().trim())
                }
            }
            "generic" => {
                if self.type_card().to_string() == "rclone" {
                    let trimmed = loc.trim();
                    let rest = trimmed
                        .get(..7)
                        .filter(|p| p.eq_ignore_ascii_case("rclone:"))
                        .map_or(trimmed, |_| &trimmed[7..]);
                    rest.split(':').next().unwrap_or("").to_string()
                } else {
                    host_from_url(loc.trim())
                }
            }
            _ => String::new(),
        };
        cxx_qt_lib::QString::from(&suggested)
    }

    pub(crate) fn update_prefilled_name(mut self: std::pin::Pin<&mut Self>) {
        if !self.destination_id().is_empty() {
            return;
        }
        let suggested = self.as_ref().suggested_name().to_string();
        if suggested.is_empty() {
            return;
        }
        let cur_name = self.name().to_string();
        let last_auto = self.last_auto_name().to_string();
        if cur_name.is_empty() || cur_name == last_auto {
            self.as_mut()
                .set_last_auto_name(cxx_qt_lib::QString::from(&suggested));
            self.as_mut()
                .set_name(cxx_qt_lib::QString::from(&suggested));
        }
    }

    pub(crate) fn effective_test_mode(&self, expert_mode: bool) -> cxx_qt_lib::QString {
        if !self.destination_id().is_empty() || expert_mode {
            return self.setup_mode().clone();
        }
        if *self.forced_connect_mode() {
            return cxx_qt_lib::QString::from("connect");
        }
        if self.setup_mode().to_string() == "connect" && !self.repo_password().is_empty() {
            return cxx_qt_lib::QString::from("connect");
        }
        cxx_qt_lib::QString::from("probe")
    }

    pub(crate) fn clear_secrets(mut self: std::pin::Pin<&mut Self>) {
        self.as_mut()
            .set_repo_password(cxx_qt_lib::QString::default());
        self.as_mut()
            .set_rest_password(cxx_qt_lib::QString::default());
        self.as_mut()
            .set_access_key_id(cxx_qt_lib::QString::default());
        self.as_mut()
            .set_secret_access_key(cxx_qt_lib::QString::default());
        let current_env = parse_env(self.env_json());
        let old_stored = parse_stored_names(self.stored_secret_names_json());
        let new_stored: Vec<String> = current_env
            .iter()
            .filter_map(|v| {
                let name = v.name.trim().to_string();
                let keep =
                    v.secret && (!v.value.is_empty() || old_stored.iter().any(|s| s == &name));
                keep.then_some(name)
            })
            .collect();
        let cleared_env: Vec<EnvVarDraft> = current_env
            .into_iter()
            .map(|v| EnvVarDraft {
                name: v.name,
                secret: v.secret,
                value: if v.secret { String::new() } else { v.value },
                secret_touched: true,
            })
            .collect();
        self.as_mut()
            .set_stored_secret_names_json(cxx_qt_lib::QString::from(
                &serde_json::to_string(&new_stored).unwrap_or_else(|_| "[]".to_string()),
            ));
        self.as_mut().set_env_json(cxx_qt_lib::QString::from(
            &serde_json::to_string(&cleared_env).unwrap_or_else(|_| "[]".to_string()),
        ));
        self.as_mut().recompute(0);
    }

    pub(crate) fn load_from_row_json(
        mut self: std::pin::Pin<&mut Self>,
        row_json: &cxx_qt_lib::QString,
    ) {
        #[derive(serde::Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct RowData {
            #[serde(deserialize_with = "deserialize_null_default")]
            kind_name: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            name: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            location: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            username: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            kind_json: String,
        }
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct KindDetail {
            #[serde(deserialize_with = "deserialize_null_default")]
            endpoint: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            bucket: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            path: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            host: String,
            port: Option<u16>,
            #[serde(deserialize_with = "deserialize_null_default")]
            region: String,
            #[serde(deserialize_with = "deserialize_null_default")]
            env: Vec<EnvVarDraft>,
        }
        let data: RowData = serde_json::from_str(&row_json.to_string()).unwrap_or_default();
        let detail: KindDetail = serde_json::from_str(&data.kind_json).unwrap_or_default();
        self.as_mut()
            .set_kind(cxx_qt_lib::QString::from(&data.kind_name));
        self.as_mut()
            .set_name(cxx_qt_lib::QString::from(&data.name));
        let loc = if data.kind_name == "s3" || data.kind_name == "sftp" {
            ""
        } else {
            data.location.as_str()
        };
        self.as_mut().set_location(cxx_qt_lib::QString::from(loc));
        self.as_mut()
            .set_username(cxx_qt_lib::QString::from(&data.username));
        self.as_mut()
            .set_endpoint(cxx_qt_lib::QString::from(&detail.endpoint));
        self.as_mut()
            .set_bucket(cxx_qt_lib::QString::from(&detail.bucket));
        self.as_mut()
            .set_s3_path(cxx_qt_lib::QString::from(if data.kind_name == "s3" {
                detail.path.as_str()
            } else {
                ""
            }));
        self.as_mut()
            .set_sftp_path(cxx_qt_lib::QString::from(if data.kind_name == "sftp" {
                detail.path.as_str()
            } else {
                ""
            }));
        self.as_mut()
            .set_host(cxx_qt_lib::QString::from(&detail.host));
        let port = detail.port.filter(|&p| p != 0).unwrap_or(22);
        self.as_mut()
            .set_port(cxx_qt_lib::QString::from(&port.to_string()));
        self.as_mut()
            .set_region(cxx_qt_lib::QString::from(&detail.region));
        let stored: Vec<String> = detail
            .env
            .iter()
            .filter(|v| v.secret)
            .map(|v| v.name.clone())
            .collect();
        let env_rows: Vec<EnvVarDraft> = detail
            .env
            .into_iter()
            .map(|v| EnvVarDraft {
                name: v.name,
                secret: v.secret,
                value: if v.secret { String::new() } else { v.value },
                secret_touched: true,
            })
            .collect();
        self.as_mut()
            .set_stored_secret_names_json(cxx_qt_lib::QString::from(
                &serde_json::to_string(&stored).unwrap_or_else(|_| "[]".to_string()),
            ));
        self.as_mut().set_env_json(cxx_qt_lib::QString::from(
            &serde_json::to_string(&env_rows).unwrap_or_else(|_| "[]".to_string()),
        ));
        self.as_mut().set_connection_verified(false);
        self.as_mut().recompute(0);
    }

    pub(crate) fn prefill_json(&self) -> cxx_qt_lib::QString {
        let kind = self.kind().to_string();
        let location = self.location().to_string().trim().to_string();
        let prefill = DestinationPrefill {
            type_card: type_card_for_prefill(&kind, &location),
            kind,
            setup_mode: self.setup_mode().to_string(),
            name: self.name().to_string().trim().to_string(),
            location,
            username: self.username().to_string().trim().to_string(),
            endpoint: self.endpoint().to_string().trim().to_string(),
            bucket: self.bucket().to_string().trim().to_string(),
            s3_path: self.s3_path().to_string().trim().to_string(),
            region: self.region().to_string().trim().to_string(),
            host: self.host().to_string().trim().to_string(),
            port: self.port().to_string().trim().to_string(),
            sftp_path: self.sftp_path().to_string().trim().to_string(),
            env: env_fields_of(&parse_env(self.env_json())),
        };
        cxx_qt_lib::QString::from(
            &serde_json::to_string(&prefill).unwrap_or_else(|_| "{}".to_string()),
        )
    }

    pub(crate) fn load_prefill_json(
        mut self: std::pin::Pin<&mut Self>,
        prefill_json: &cxx_qt_lib::QString,
    ) {
        let data: DestinationPrefill =
            serde_json::from_str(&prefill_json.to_string()).unwrap_or_default();
        self.as_mut()
            .set_kind(cxx_qt_lib::QString::from(&data.kind));
        self.as_mut()
            .set_type_card(cxx_qt_lib::QString::from(&data.type_card));
        self.as_mut()
            .set_name(cxx_qt_lib::QString::from(&data.name));
        self.as_mut()
            .set_location(cxx_qt_lib::QString::from(&data.location));
        self.as_mut()
            .set_username(cxx_qt_lib::QString::from(&data.username));
        self.as_mut()
            .set_endpoint(cxx_qt_lib::QString::from(&data.endpoint));
        self.as_mut()
            .set_bucket(cxx_qt_lib::QString::from(&data.bucket));
        self.as_mut()
            .set_s3_path(cxx_qt_lib::QString::from(&data.s3_path));
        self.as_mut()
            .set_region(cxx_qt_lib::QString::from(&data.region));
        self.as_mut()
            .set_host(cxx_qt_lib::QString::from(&data.host));
        self.as_mut()
            .set_port(cxx_qt_lib::QString::from(&data.port));
        self.as_mut()
            .set_sftp_path(cxx_qt_lib::QString::from(&data.sftp_path));
        self.as_mut()
            .set_stored_secret_names_json(cxx_qt_lib::QString::from("[]"));
        let env_rows: Vec<EnvVarDraft> = data
            .env
            .into_iter()
            .map(|v| EnvVarDraft {
                secret_touched: true,
                ..v
            })
            .collect();
        self.as_mut().set_env_json(cxx_qt_lib::QString::from(
            &serde_json::to_string(&env_rows).unwrap_or_else(|_| "[]".to_string()),
        ));
        // Set setup_mode after location fields so location change signals cannot reset it.
        self.as_mut()
            .set_setup_mode(cxx_qt_lib::QString::from(&data.setup_mode));
        self.as_mut().set_connection_verified(false);
        self.as_mut().recompute(0);
    }
}

#[cfg(test)]
mod tests;
