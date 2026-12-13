// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! XDG Desktop Portal `org.freedesktop.portal.FileChooser` client for multi-folder selection.

use super::daemon_call::Lane;
use super::qobject;
use cxx_qt_lib::QString;
use kestic_core::destination::local::local_path_from_dialog_url;
use kestic_core::excludes::merge_exclude_folders;
use kestic_core::mount::current_home_dir;
use kestic_core::sync::LockUnpoisoned;
use std::collections::HashMap;
use std::future::poll_fn;
use std::path::Path;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use zbus::export::ordered_stream::{self, OrderedStreamExt};
use zbus::message::Type as MessageType;
use zbus::names::BusName;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

const PORTAL_BUS_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const DBUS_BUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_IFACE: &str = "org.freedesktop.DBus";

static HANDLE_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

#[zbus::proxy(
    interface = "org.freedesktop.portal.FileChooser",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait FileChooser {
    fn open_file(
        &self,
        parent_window: &str,
        title: &str,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Request",
    default_service = "org.freedesktop.portal.Desktop"
)]
trait PortalRequest {
    fn close(&self) -> zbus::Result<()>;
}

/// Cancellation token for an in-flight portal `FileChooser` request.
#[derive(Default)]
pub(crate) struct PortalCancel {
    cancelled: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl PortalCancel {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(waker) = self.waker.lock_unpoisoned().take() {
            waker.wake();
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    async fn wait(&self) {
        poll_fn(|cx| {
            if self.is_cancelled() {
                return Poll::Ready(());
            }
            *self.waker.lock_unpoisoned() = Some(cx.waker().clone());
            if self.is_cancelled() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
}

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

/// Resolves a backup's `sourcePath` to an existing directory for the portal's `current_folder`
/// option; returns `None` when `raw` is empty or contains NUL bytes, or falls back to
/// `home_dir` if `raw` is relative or has no existing ancestor directory.
pub(crate) fn resolve_portal_current_folder(raw: &str, home_dir: Option<&Path>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let path = Path::new(trimmed);
    if path.is_absolute()
        && let Some(existing) = path.ancestors().find(|p| p.is_dir())
    {
        return Some(existing.to_string_lossy().into_owned());
    }
    home_dir
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned())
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
                .filter(|uri| {
                    uri.get(..7)
                        .is_some_and(|s| s.eq_ignore_ascii_case("file://"))
                })
                .filter_map(|uri| local_path_from_dialog_url(uri).ok())
                .filter(|p| p.is_absolute())
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            PortalOutcome::Selected(merge_exclude_folders(&[], &raw_paths, home_dir))
        }
        1 => PortalOutcome::Cancelled,
        _ => PortalOutcome::Fallback,
    }
}

fn portal_owner_changed_away(msg: &zbus::Message, tracked_owner: Option<&str>) -> bool {
    let header = msg.header();
    let is_name_owner_changed = header
        .interface()
        .is_some_and(|iface| iface.as_str() == DBUS_IFACE)
        && header
            .member()
            .is_some_and(|member| member.as_str() == "NameOwnerChanged");
    if !is_name_owner_changed {
        return false;
    }
    let Ok((name, old_owner, new_owner)) = msg.body().deserialize::<(String, String, String)>()
    else {
        return false;
    };
    if name != PORTAL_BUS_NAME {
        return false;
    }
    tracked_owner.is_some_and(|tracked| {
        old_owner == tracked && (new_owner.is_empty() || new_owner != tracked)
    })
}

async fn portal_owner(conn: &Connection) -> Option<String> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    let bus_name = BusName::try_from(PORTAL_BUS_NAME).ok()?;
    dbus.get_name_owner(bus_name)
        .await
        .ok()
        .map(|owner| owner.to_string())
}

async fn close_portal_request(conn: &Connection, req_path: &OwnedObjectPath) {
    if let Ok(proxy) = PortalRequestProxy::builder(conn)
        .path(req_path.as_str())
        .build()
        .await
    {
        let _ = proxy.close().await;
    }
}

/// Calls `org.freedesktop.portal.FileChooser.OpenFile` with `directory = true` and
/// `multiple = true` on `conn`.
pub(crate) async fn choose_folders_on_connection(
    conn: &Connection,
    title: &str,
    current_folder: Option<&str>,
    home_dir: Option<&Path>,
    cancel: Option<&PortalCancel>,
) -> PortalOutcome {
    if cancel.is_some_and(PortalCancel::is_cancelled) {
        return PortalOutcome::Cancelled;
    }

    let Ok(resp_rule) = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(PORTAL_REQUEST_IFACE)
        .member("Response")
        .build()
    else {
        return PortalOutcome::Fallback;
    };
    let Ok(owner_rule) = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender(DBUS_BUS_NAME)
        .interface(DBUS_IFACE)
        .member("NameOwnerChanged")
        .arg(0, PORTAL_BUS_NAME)
        .build()
    else {
        return PortalOutcome::Fallback;
    };

    let Ok(resp_stream) = MessageStream::for_match_rule(resp_rule, conn, None).await else {
        return PortalOutcome::Fallback;
    };
    let Ok(owner_stream) = MessageStream::for_match_rule(owner_rule, conn, None).await else {
        return PortalOutcome::Fallback;
    };

    let Ok(proxy) = FileChooserProxy::new(conn).await else {
        return PortalOutcome::Fallback;
    };

    let pre_owner = portal_owner(conn).await;

    let token = next_handle_token();
    let mut options: HashMap<&str, Variant<'_>> = HashMap::new();
    options.insert("handle_token", Variant::from(token.as_str()));
    options.insert("directory", Variant::from(true));
    options.insert("multiple", Variant::from(true));
    let folder_bytes = current_folder
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0') && Path::new(s).is_absolute())
        .map(|s| {
            let mut bytes = s.as_bytes().to_vec();
            bytes.push(0);
            bytes
        });
    if let Some(ref bytes) = folder_bytes {
        options.insert("current_folder", Variant::from(bytes.as_slice()));
    }

    let Ok(req_path) = proxy.open_file("", title, options).await else {
        return PortalOutcome::Fallback;
    };

    if cancel.is_some_and(PortalCancel::is_cancelled) {
        close_portal_request(conn, &req_path).await;
        return PortalOutcome::Cancelled;
    }

    let post_owner = portal_owner(conn).await;
    let mut messages = ordered_stream::join(resp_stream, owner_stream);
    if post_owner.is_none() || (pre_owner.is_some() && pre_owner != post_owner) {
        while let Some(msg) = poll_fn(|cx| {
            let mut next_fut = pin!(messages.next());
            match next_fut.as_mut().poll(cx) {
                Poll::Ready(item) => Poll::Ready(item),
                Poll::Pending => Poll::Ready(None),
            }
        })
        .await
        {
            if let Ok(msg) = msg
                && msg.header().path() == Some(&req_path.as_ref())
                && let Ok((code, results)) = msg
                    .body()
                    .deserialize::<(u32, HashMap<String, OwnedVariant>)>()
            {
                return parse_portal_response(code, &results, home_dir);
            }
        }
        return PortalOutcome::Fallback;
    }

    loop {
        let next_msg = {
            let mut msg_fut = pin!(messages.next());
            let mut cancel_fut = pin!(async {
                match cancel {
                    Some(c) => c.wait().await,
                    None => poll_fn(|_| Poll::<()>::Pending).await,
                }
            });
            poll_fn(|cx| {
                if cancel_fut.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(None);
                }
                match msg_fut.as_mut().poll(cx) {
                    Poll::Ready(item) => Poll::Ready(Some(item)),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await
        };

        let Some(stream_item) = next_msg else {
            close_portal_request(conn, &req_path).await;
            return PortalOutcome::Cancelled;
        };
        let Some(msg) = stream_item else {
            break;
        };
        let Ok(msg) = msg else {
            continue;
        };
        if portal_owner_changed_away(&msg, post_owner.as_deref()) {
            return PortalOutcome::Fallback;
        }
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
        let cancel = PortalCancel::new();
        let cancel_on_forget = Arc::clone(&cancel);
        self.run_session_bus_request(
            Lane::Alone,
            move || cancel_on_forget.cancel(),
            move |conn| async move {
                let Some(conn) = conn else {
                    return (true, portal_outcome_json(PortalOutcome::Fallback));
                };
                let home = current_home_dir();
                let resolved_folder =
                    resolve_portal_current_folder(&current_folder, home.as_deref());
                let outcome = choose_folders_on_connection(
                    &conn,
                    &title,
                    resolved_folder.as_deref(),
                    home.as_deref(),
                    Some(&cancel),
                )
                .await;
                (true, portal_outcome_json(outcome))
            },
        )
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
        let home = current_home_dir();
        let merged = merge_exclude_folders(&existing, &candidates, home.as_deref());
        QString::from(&serde_json::to_string(&merged).unwrap_or_else(|_| "[]".to_string()))
    }
}

#[cfg(test)]
mod tests;
