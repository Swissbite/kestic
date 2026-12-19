// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Rust state and helpers for `DestinationDraft.qml`, `DestinationTypeChooser.qml`, and
//! `DestinationDetailsForm.qml`.

use crate::models::qobject;
use cxx_qt_lib::QString;
use kestic_core::destination::sftp;
use serde::{Deserialize, Serialize};
use std::pin::Pin;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct EnvVarDraft {
    pub name: String,
    pub secret: bool,
    pub value: String,
    pub secret_touched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct DestinationPrefill {
    pub kind: String,
    pub type_card: String,
    pub setup_mode: String,
    pub name: String,
    pub location: String,
    pub username: String,
    pub endpoint: String,
    pub bucket: String,
    pub s3_path: String,
    pub region: String,
    pub host: String,
    pub port: String,
    pub sftp_path: String,
    pub env: Vec<EnvVarDraft>,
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
    pub(crate) destination_id: QString,
    pub(crate) kind: QString,
    pub(crate) type_card: QString,
    pub(crate) setup_mode: QString,
    pub(crate) forced_connect_mode: bool,
    pub(crate) name: QString,
    pub(crate) last_auto_name: QString,
    pub(crate) drive_label: QString,
    pub(crate) location: QString,
    pub(crate) username: QString,
    pub(crate) rest_password: QString,
    pub(crate) endpoint: QString,
    pub(crate) bucket: QString,
    pub(crate) s3_path: QString,
    pub(crate) region: QString,
    pub(crate) access_key_id: QString,
    pub(crate) secret_access_key: QString,
    pub(crate) host: QString,
    pub(crate) port: QString,
    pub(crate) sftp_path: QString,
    pub(crate) repo_password: QString,
    pub(crate) repo_password_confirm: QString,
    pub(crate) as_recovery_passphrase: bool,
    pub(crate) connection_verified: bool,
    pub(crate) test_feedback: QString,
    pub(crate) test_feedback_ok: bool,
    pub(crate) test_note: QString,
    pub(crate) test_note_confirmed: bool,
    pub(crate) env_json: QString,
    pub(crate) stored_secret_names_json: QString,
}

impl Default for DestinationDraftStateRust {
    fn default() -> Self {
        Self {
            destination_id: QString::default(),
            kind: QString::from("local"),
            type_card: QString::from("folder"),
            setup_mode: QString::from("init"),
            forced_connect_mode: false,
            name: QString::default(),
            last_auto_name: QString::default(),
            drive_label: QString::default(),
            location: QString::default(),
            username: QString::default(),
            rest_password: QString::default(),
            endpoint: QString::default(),
            bucket: QString::default(),
            s3_path: QString::default(),
            region: QString::default(),
            access_key_id: QString::default(),
            secret_access_key: QString::default(),
            host: QString::default(),
            port: QString::from("22"),
            sftp_path: QString::default(),
            repo_password: QString::default(),
            repo_password_confirm: QString::default(),
            as_recovery_passphrase: false,
            connection_verified: false,
            test_feedback: QString::default(),
            test_feedback_ok: false,
            test_note: QString::default(),
            test_note_confirmed: false,
            env_json: QString::from("[]"),
            stored_secret_names_json: QString::from("[]"),
        }
    }
}

fn parse_env(json: &QString) -> Vec<EnvVarDraft> {
    serde_json::from_str(&json.to_string()).unwrap_or_default()
}

fn parse_stored_names(json: &QString) -> Vec<String> {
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
        let end = bracketed.find(']').unwrap_or(bracketed.len());
        bracketed[..end].to_string()
    } else {
        let end = rest.find([':', '/']).unwrap_or(rest.len());
        rest[..end].to_string()
    }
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

impl qobject::DestinationDraftState {
    pub(crate) fn choose_card(mut self: Pin<&mut Self>, card: &QString) {
        let card_str = card.to_string();
        self.as_mut().set_type_card(QString::from(&card_str));
        if card_str == "rclone" {
            self.as_mut().choose_generic(&QString::from("rclone"));
        } else {
            let kind = match card_str.as_str() {
                "rest" => "rest",
                "sftp" => "sftp",
                "cloud" => "s3",
                _ => "local",
            };
            self.as_mut().set_kind(QString::from(kind));
            self.as_mut().set_connection_verified(false);
        }
    }

    pub(crate) fn choose_generic(mut self: Pin<&mut Self>, scheme: &QString) {
        let scheme_str = scheme.to_string();
        let prefix = format!("{scheme_str}:");
        self.as_mut().set_kind(QString::from("generic"));
        if !self.location().to_string().starts_with(&prefix) {
            self.as_mut().set_location(QString::from(&prefix));
        }
        self.as_mut().set_connection_verified(false);
    }

    pub(crate) fn cloud_service(&self) -> QString {
        if self.kind().to_string() != "generic" {
            return QString::from("s3");
        }
        let loc = self.location().to_string();
        match loc.find(':') {
            Some(pos) if pos > 0 => QString::from(&loc[..pos]),
            _ => QString::default(),
        }
    }

    pub(crate) fn service_label_code(&self) -> QString {
        let loc = self.location().to_string();
        let scheme = loc.split(':').next().unwrap_or("");
        QString::from(match scheme {
            "b2" => "backblaze_b2",
            "azure" => "azure",
            "gs" => "google_cloud",
            "swift" => "swift",
            _ => "rclone",
        })
    }

    pub(crate) fn has_any_input(&self, env_count: i32) -> bool {
        has_any_input_rust(self, env_count)
    }

    pub(crate) fn fields_json(&self) -> QString {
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
        QString::from(&serde_json::Value::Object(map).to_string())
    }

    pub(crate) fn backend_secrets_json(&self) -> QString {
        let kind = self.kind().to_string();
        match kind.as_str() {
            "s3" => QString::from(
                &serde_json::json!({
                    "s3_access_key_id": self.access_key_id().to_string().trim(),
                    "s3_secret_access_key": self.secret_access_key().to_string().trim(),
                })
                .to_string(),
            ),
            "rest" => QString::from(
                &serde_json::json!({
                    "rest_password": self.rest_password().to_string(),
                })
                .to_string(),
            ),
            "generic" => {
                let mut env_map = serde_json::Map::new();
                for v in parse_env(self.env_json()) {
                    if v.secret && !v.value.is_empty() {
                        env_map.insert(v.name.trim().to_string(), v.value.into());
                    }
                }
                QString::from(&serde_json::json!({ "env": env_map }).to_string())
            }
            _ => QString::from("{}"),
        }
    }

    pub(crate) fn connection_key(&self) -> QString {
        let env = env_fields_of(&parse_env(self.env_json()))
            .into_iter()
            .map(|v| {
                serde_json::json!({
                    "name": v.name,
                    "secret": v.secret,
                    "value": v.value,
                })
            })
            .collect::<Vec<_>>();
        QString::from(
            &serde_json::json!([
                self.kind().to_string(),
                self.location().to_string().trim(),
                self.username().to_string().trim(),
                self.endpoint().to_string().trim(),
                self.bucket().to_string().trim(),
                self.s3_path().to_string().trim(),
                self.region().to_string().trim(),
                self.host().to_string().trim(),
                self.port().to_string().trim(),
                self.sftp_path().to_string().trim(),
                env,
            ])
            .to_string(),
        )
    }

    pub(crate) fn env_checks_json(&self) -> QString {
        let stored = parse_stored_names(self.stored_secret_names_json());
        let dest_id = self.destination_id().to_string();
        let checks: Vec<_> = parse_env(self.env_json())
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
        QString::from(&serde_json::Value::Array(checks).to_string())
    }

    pub(crate) fn suggested_name(&self) -> QString {
        let drive = self.drive_label().to_string();
        if self.type_card().to_string() == "drive" && !drive.trim().is_empty() {
            return QString::from(drive.trim());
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
        QString::from(&suggested)
    }

    pub(crate) fn update_prefilled_name(mut self: Pin<&mut Self>) {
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
            self.as_mut().set_last_auto_name(QString::from(&suggested));
            self.as_mut().set_name(QString::from(&suggested));
        }
    }

    pub(crate) fn effective_test_mode(&self, expert_mode: bool) -> QString {
        if !self.destination_id().is_empty() || expert_mode {
            return self.setup_mode().clone();
        }
        if *self.forced_connect_mode() {
            return QString::from("connect");
        }
        if self.setup_mode().to_string() == "connect" && !self.repo_password().is_empty() {
            return QString::from("connect");
        }
        QString::from("probe")
    }

    pub(crate) fn test_input(&self) -> QString {
        QString::from(
            &serde_json::json!([
                self.connection_key().to_string(),
                self.setup_mode().to_string(),
                self.repo_password().to_string(),
                self.backend_secrets_json().to_string(),
            ])
            .to_string(),
        )
    }

    pub(crate) fn clear_secrets(mut self: Pin<&mut Self>) {
        self.as_mut().set_repo_password(QString::default());
        self.as_mut().set_rest_password(QString::default());
        self.as_mut().set_access_key_id(QString::default());
        self.as_mut().set_secret_access_key(QString::default());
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
        self.as_mut().set_stored_secret_names_json(QString::from(
            &serde_json::to_string(&new_stored).unwrap_or_else(|_| "[]".to_string()),
        ));
        self.as_mut().set_env_json(QString::from(
            &serde_json::to_string(&cleared_env).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    pub(crate) fn load_from_row_json(mut self: Pin<&mut Self>, row_json: &QString) {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct RowData {
            kind_name: String,
            name: String,
            location: String,
            username: String,
            kind_json: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct KindDetail {
            endpoint: String,
            bucket: String,
            path: String,
            host: String,
            port: Option<u16>,
            region: String,
            env: Vec<EnvVarDraft>,
        }
        let data: RowData = serde_json::from_str(&row_json.to_string()).unwrap_or_default();
        let detail: KindDetail = serde_json::from_str(&data.kind_json).unwrap_or_default();
        self.as_mut().set_kind(QString::from(&data.kind_name));
        self.as_mut().set_name(QString::from(&data.name));
        let loc = if data.kind_name == "s3" || data.kind_name == "sftp" {
            ""
        } else {
            data.location.as_str()
        };
        self.as_mut().set_location(QString::from(loc));
        self.as_mut().set_username(QString::from(&data.username));
        self.as_mut().set_endpoint(QString::from(&detail.endpoint));
        self.as_mut().set_bucket(QString::from(&detail.bucket));
        self.as_mut()
            .set_s3_path(QString::from(if data.kind_name == "s3" {
                detail.path.as_str()
            } else {
                ""
            }));
        self.as_mut()
            .set_sftp_path(QString::from(if data.kind_name == "sftp" {
                detail.path.as_str()
            } else {
                ""
            }));
        self.as_mut().set_host(QString::from(&detail.host));
        self.as_mut()
            .set_port(QString::from(&detail.port.unwrap_or(22).to_string()));
        self.as_mut().set_region(QString::from(&detail.region));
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
        self.as_mut().set_stored_secret_names_json(QString::from(
            &serde_json::to_string(&stored).unwrap_or_else(|_| "[]".to_string()),
        ));
        self.as_mut().set_env_json(QString::from(
            &serde_json::to_string(&env_rows).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    pub(crate) fn prefill_json(&self) -> QString {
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
        QString::from(&serde_json::to_string(&prefill).unwrap_or_else(|_| "{}".to_string()))
    }

    pub(crate) fn load_prefill_json(mut self: Pin<&mut Self>, prefill_json: &QString) {
        let data: DestinationPrefill =
            serde_json::from_str(&prefill_json.to_string()).unwrap_or_default();
        self.as_mut().set_kind(QString::from(&data.kind));
        self.as_mut().set_type_card(QString::from(&data.type_card));
        self.as_mut()
            .set_setup_mode(QString::from(&data.setup_mode));
        self.as_mut().set_name(QString::from(&data.name));
        self.as_mut().set_location(QString::from(&data.location));
        self.as_mut().set_username(QString::from(&data.username));
        self.as_mut().set_endpoint(QString::from(&data.endpoint));
        self.as_mut().set_bucket(QString::from(&data.bucket));
        self.as_mut().set_s3_path(QString::from(&data.s3_path));
        self.as_mut().set_region(QString::from(&data.region));
        self.as_mut().set_host(QString::from(&data.host));
        self.as_mut().set_port(QString::from(&data.port));
        self.as_mut().set_sftp_path(QString::from(&data.sftp_path));
        self.as_mut()
            .set_stored_secret_names_json(QString::from("[]"));
        let env_rows: Vec<EnvVarDraft> = data
            .env
            .into_iter()
            .map(|v| EnvVarDraft {
                secret_touched: true,
                ..v
            })
            .collect();
        self.as_mut().set_env_json(QString::from(
            &serde_json::to_string(&env_rows).unwrap_or_else(|_| "[]".to_string()),
        ));
        self.as_mut().set_connection_verified(false);
    }
}

#[cfg(test)]
mod tests;
