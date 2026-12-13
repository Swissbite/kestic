// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! XDG Desktop Portal `org.freedesktop.portal.FileChooser` client for multi-folder selection.

use super::daemon_call::Lane;
use super::qobject;
use cxx_qt_lib::QString;
use kestic_core::destination::local::local_path_from_dialog_url;
use kestic_core::excludes::normalize_folder_rule;
use std::collections::{HashMap, HashSet};
use std::env;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Proxy, Variant};

const PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_FILE_CHOOSER_IFACE: &str = "org.freedesktop.portal.FileChooser";
const PORTAL_REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

static HANDLE_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

/// Outcome of requesting multi-folder selection via the XDG Desktop Portal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PortalOutcome {
    Selected(Vec<String>),
    Cancelled,
    Fallback,
}

fn next_handle_token() -> String {
    let seq = HANDLE_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("kestic_{}_{}", std::process::id(), seq)
}

fn parse_portal_response(
    response_code: u32,
    results: &HashMap<String, OwnedVariant>,
    home_dir: Option<&Path>,
) -> PortalOutcome {
    match response_code {
        0 => {
            let uris: Vec<String> = results
                .get("uris")
                .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
                .unwrap_or_default();
            let raw_paths: Vec<String> = uris
                .iter()
                .filter_map(|uri| local_path_from_dialog_url(uri).ok())
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            PortalOutcome::Selected(merge_exclude_folders(&[], &raw_paths, home_dir))
        }
        1 => PortalOutcome::Cancelled,
        _ => PortalOutcome::Fallback,
    }
}

/// Calls `org.freedesktop.portal.FileChooser.OpenFile` with `directory = true` and
/// `multiple = true` on `conn`.
pub(crate) async fn choose_folders_on_connection(
    conn: &Connection,
    title: &str,
    current_folder: Option<&str>,
    home_dir: Option<&Path>,
) -> PortalOutcome {
    let Ok(rule) = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(PORTAL_REQUEST_IFACE)
        .member("Response")
        .build()
    else {
        return PortalOutcome::Fallback;
    };

    let Ok(mut stream) = MessageStream::for_match_rule(rule, conn, None).await else {
        return PortalOutcome::Fallback;
    };

    let Ok(proxy) = Proxy::new(
        conn,
        PORTAL_BUS_NAME,
        PORTAL_OBJECT_PATH,
        PORTAL_FILE_CHOOSER_IFACE,
    )
    .await
    else {
        return PortalOutcome::Fallback;
    };

    let token = next_handle_token();
    let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
    options.insert("handle_token", Variant::from(token.as_str()));
    options.insert("directory", Variant::from(true));
    options.insert("multiple", Variant::from(true));
    let folder_bytes = current_folder
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut bytes = s.as_bytes().to_vec();
            bytes.push(0);
            bytes
        });
    if let Some(ref bytes) = folder_bytes {
        options.insert("current_folder", Variant::from(bytes.as_slice()));
    }

    let Ok(req_path) = proxy
        .call::<_, _, OwnedObjectPath>("OpenFile", &("", title, options))
        .await
    else {
        return PortalOutcome::Fallback;
    };

    while let Some(msg) = stream.next().await {
        let Ok(msg) = msg else {
            continue;
        };
        if msg.header().path() != Some(&req_path.as_ref()) {
            continue;
        }
        let Ok((code, results)) = msg
            .body()
            .deserialize::<(u32, HashMap<String, OwnedVariant>)>()
        else {
            return PortalOutcome::Fallback;
        };
        return parse_portal_response(code, &results, home_dir);
    }

    PortalOutcome::Fallback
}

/// Normalizes and deduplicates `candidates` against `existing`, preserving order.
pub(crate) fn merge_exclude_folders(
    existing: &[String],
    candidates: &[String],
    home_dir: Option<&Path>,
) -> Vec<String> {
    let mut out = Vec::with_capacity(existing.len() + candidates.len());
    let mut seen = HashSet::with_capacity(existing.len() + candidates.len());

    for item in existing {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_folder_rule(trimmed, home_dir);
        let key = if norm.is_empty() {
            trimmed.to_string()
        } else {
            norm
        };
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    }

    for item in candidates {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_folder_rule(trimmed, home_dir);
        let value = if norm.is_empty() {
            trimmed.to_string()
        } else {
            norm
        };
        if seen.insert(value.clone()) {
            out.push(value);
        }
    }

    out
}

fn portal_outcome_json(outcome: PortalOutcome) -> String {
    match outcome {
        PortalOutcome::Selected(folders) => serde_json::json!({
            "outcome": "selected",
            "folders": folders,
        })
        .to_string(),
        PortalOutcome::Cancelled => serde_json::json!({
            "outcome": "cancelled",
            "folders": [],
        })
        .to_string(),
        PortalOutcome::Fallback => serde_json::json!({
            "outcome": "fallback",
            "folders": [],
        })
        .to_string(),
    }
}

impl qobject::KesticApp {
    /// Opens the XDG Desktop Portal `FileChooser.OpenFile` (`directory: true`, `multiple: true`)
    /// asynchronously and emits `daemonCallDone(request, true, json)` with
    /// `{"outcome": "selected"|"cancelled"|"fallback", "folders": [...]}`.
    pub(super) fn choose_exclude_folders(
        self: Pin<&mut Self>,
        title: &QString,
        current_folder: &QString,
    ) -> i32 {
        let title = title.to_string();
        let current_folder = current_folder.to_string();
        self.run_background_request(Lane::Alone, move || {
            let home = env::var_os("HOME").map(PathBuf::from);
            let outcome = zbus::block_on(async move {
                let Ok(conn) = Connection::session().await else {
                    return PortalOutcome::Fallback;
                };
                choose_folders_on_connection(
                    &conn,
                    &title,
                    Some(current_folder.as_str()),
                    home.as_deref(),
                )
                .await
            });
            (true, portal_outcome_json(outcome))
        })
    }

    /// Normalizes and deduplicates `candidates_json` against `existing_json` (JSON arrays of
    /// strings), returning the merged JSON array.
    pub(super) fn merge_exclude_folders(
        &self,
        existing_json: &QString,
        candidates_json: &QString,
    ) -> QString {
        let existing: Vec<String> =
            serde_json::from_str(&existing_json.to_string()).unwrap_or_default();
        let candidates: Vec<String> =
            serde_json::from_str(&candidates_json.to_string()).unwrap_or_default();
        let home = env::var_os("HOME").map(PathBuf::from);
        let merged = merge_exclude_folders(&existing, &candidates, home.as_deref());
        QString::from(&serde_json::to_string(&merged).unwrap_or_else(|_| "[]".to_string()))
    }
}

#[cfg(test)]
mod tests;
