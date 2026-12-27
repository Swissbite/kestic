// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Session-bus fakes for `org.freedesktop.Notifications`, `org.kde.StatusNotifierWatcher`, and
//! `com.canonical.dbusmenu` inspection helpers.

use kestic_test_support::wait::{poll_within, try_poll_every};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::{Connection, OwnedVariant, Structure, Variant, block_on, interface};

/// Captured call to `org.freedesktop.Notifications.Notify`.
#[derive(Debug, Clone)]
pub struct CapturedNotification {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub desktop_entry: Option<String>,
    pub event_id: Option<String>,
    pub urgency: Option<u8>,
    /// The `resident` hint, if sent.
    pub resident: Option<bool>,
    /// `expire_timeout` in milliseconds: -1 server default, 0 never.
    pub expire_timeout: i32,
    /// Action keys and labels, alternating as on the wire.
    pub actions: Vec<String>,
    /// The id the fake returned for this notification.
    pub id: u32,
    /// Unique bus name of the connection that sent it.
    pub sender: String,
}

/// Thread-safe store of captured `Notify` calls.
#[derive(Default)]
pub struct NotificationCapture {
    pub calls: Mutex<Vec<CapturedNotification>>,
    counter: AtomicU32,
}

impl NotificationCapture {
    pub fn snapshot(&self) -> Vec<CapturedNotification> {
        self.calls.lock().expect("lock notifications").clone()
    }

    pub fn clear(&self) {
        self.calls.lock().expect("lock notifications").clear();
    }
}

/// All captured notifications carrying the KNotification event id `event`.
pub fn notifications_for(capture: &NotificationCapture, event: &str) -> Vec<CapturedNotification> {
    capture
        .snapshot()
        .into_iter()
        .filter(|n| n.event_id.as_deref() == Some(event))
        .collect()
}

/// Waits until at least `min` notifications with `event` were captured and returns them all.
pub fn wait_for_notifications(
    capture: &NotificationCapture,
    event: &str,
    min: usize,
    timeout: Duration,
) -> Vec<CapturedNotification> {
    try_poll_every(timeout, Duration::from_millis(40), || {
        let items = notifications_for(capture, event);
        (items.len() >= min).then_some(items)
    })
    .unwrap_or_else(|| {
        panic!(
            "timed out waiting for {min} `{event}` notification(s); captured: {:?}",
            capture.snapshot()
        )
    })
}

struct FakeNotificationsServer {
    capture: Arc<NotificationCapture>,
}

#[interface(name = "org.freedesktop.Notifications")]
impl FakeNotificationsServer {
    // The zbus interface macro passes the message header by value.
    #[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
    fn notify(
        &self,
        app_name: &str,
        _replaces_id: u32,
        _app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: &HashMap<String, OwnedVariant>,
        expire_timeout: i32,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> u32 {
        let sender = header
            .sender()
            .map_or_else(String::new, ToString::to_string);
        let id = self.capture.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let desktop_entry = hints
            .get("desktop-entry")
            .and_then(|v| <&str>::try_from(v).ok())
            .map(ToOwned::to_owned);
        let event_id = hints
            .get("x-kde-eventId")
            .and_then(|v| <&str>::try_from(v).ok())
            .map(ToOwned::to_owned);
        let urgency = hints.get("urgency").and_then(|v| u8::try_from(v).ok());
        let resident = hints.get("resident").and_then(|v| bool::try_from(v).ok());

        self.capture
            .calls
            .lock()
            .expect("lock notifications")
            .push(CapturedNotification {
                app_name: app_name.to_string(),
                summary: summary.to_string(),
                body: body.to_string(),
                desktop_entry,
                event_id,
                urgency,
                resident,
                expire_timeout,
                actions,
                id,
                sender,
            });
        id
    }

    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".to_string(), "actions".to_string()]
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "FakePlasmaNotifications".to_string(),
            "KesticTest".to_string(),
            "1.0".to_string(),
            "1.2".to_string(),
        )
    }
}

/// Sends `ActionInvoked(id, key)` for `notification` from `conn` to the connection that sent it,
/// as Plasma does when the button `key` is clicked.
pub fn invoke_notification_action(
    conn: &Connection,
    notification: &CapturedNotification,
    key: &str,
) {
    block_on(conn.emit_signal(
        Some(notification.sender.as_str()),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "ActionInvoked",
        &(notification.id, key),
    ))
    .expect("emit ActionInvoked");
}

/// Starts `org.freedesktop.Notifications` fake on the current session bus.
pub fn start_fake_notifications() -> (Connection, Arc<NotificationCapture>) {
    let capture = Arc::new(NotificationCapture::default());
    let iface = FakeNotificationsServer {
        capture: Arc::clone(&capture),
    };
    let conn = block_on(async move {
        zbus::connection::Builder::session()
            .name("org.freedesktop.Notifications")
            .serve_at("/org/freedesktop/Notifications", iface)
            .build()
            .await
            .expect("build fake org.freedesktop.Notifications")
    });
    (conn, capture)
}

#[derive(Default)]
struct FakeSniWatcher {
    registered_items: Mutex<Vec<String>>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl FakeSniWatcher {
    #[zbus(name = "RegisterStatusNotifierItem")]
    fn register_status_notifier_item(&self, service: &str) {
        self.registered_items
            .lock()
            .expect("lock sni items")
            .push(service.to_string());
    }

    #[zbus(name = "RegisterStatusNotifierHost")]
    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property, name = "RegisteredStatusNotifierItems")]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.registered_items
            .lock()
            .expect("lock sni items")
            .clone()
    }

    #[zbus(property, name = "IsStatusNotifierHostRegistered")]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property, name = "ProtocolVersion")]
    fn protocol_version(&self) -> i32 {
        0
    }
}

/// Starts `org.kde.StatusNotifierWatcher` fake on the current session bus.
pub fn start_fake_sni_watcher() -> Connection {
    let watcher = FakeSniWatcher::default();
    block_on(async move {
        zbus::connection::Builder::session()
            .name("org.kde.StatusNotifierWatcher")
            .serve_at("/StatusNotifierWatcher", watcher)
            .build()
            .await
            .expect("build fake StatusNotifierWatcher")
    })
}

/// Waits until at least one `StatusNotifierItem` is registered on `FakeSniWatcher` and returns its bus name.
pub fn wait_for_sni_service(watcher_conn: &Connection, timeout: Duration) -> String {
    wait_for_sni_service_at(watcher_conn, 0, timeout)
}

/// Waits until `registered_status_notifier_items().len() > index` and returns that item's bus name.
pub fn wait_for_sni_service_at(
    watcher_conn: &Connection,
    index: usize,
    timeout: Duration,
) -> String {
    poll_within(
        timeout,
        &format!("StatusNotifierItem registration at index {index}"),
        || {
            let items = block_on(async {
                let iface = watcher_conn
                    .object_server()
                    .interface::<_, FakeSniWatcher>("/StatusNotifierWatcher")
                    .await
                    .expect("get FakeSniWatcher interface");
                iface.get().await.registered_status_notifier_items()
            });
            items.into_iter().nth(index)
        },
    )
}

/// Reads a string property from `org.kde.StatusNotifierItem` on `sni_service`.
pub fn read_sni_string_prop(conn: &Connection, sni_service: &str, prop: &str) -> String {
    block_on(async {
        let reply = conn
            .call_method(
                Some(sni_service),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", prop),
            )
            .await
            .expect("call Properties.Get on StatusNotifierItem");
        let val: OwnedVariant = reply.body().deserialize().expect("deserialize SNI variant");
        <&str>::try_from(&val)
            .expect("SNI property must be string")
            .to_string()
    })
}

type SniToolTipTuple = (String, Vec<(i32, i32, Vec<u8>)>, String, String);
type DbusMenuLayoutNode = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// Reads the `ToolTip` `(title, description)` from `org.kde.StatusNotifierItem`.
pub fn read_sni_tooltip(conn: &Connection, sni_service: &str) -> (String, String) {
    block_on(async {
        let reply = conn
            .call_method(
                Some(sni_service),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", "ToolTip"),
            )
            .await
            .expect("call Properties.Get(ToolTip) on StatusNotifierItem");
        let val: OwnedVariant = reply
            .body()
            .deserialize()
            .expect("deserialize ToolTip variant");
        let (_icon_name, _pixmap, title, description): SniToolTipTuple =
            (&*val).try_into().expect("decode SNI ToolTip tuple");
        (title, description)
    })
}

/// Flattened `com.canonical.dbusmenu` item from `GetLayout`.
#[derive(Debug, Clone)]
pub struct TrayMenuEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    /// dbusmenu `type`: `separator`, or empty for a standard item.
    pub kind: String,
}

/// Calls `com.canonical.dbusmenu.AboutToShow(0)` followed by `GetLayout(0, -1, [])` on `/MenuBar`.
pub fn fetch_dbusmenu_items(conn: &Connection, sni_service: &str) -> Vec<TrayMenuEntry> {
    block_on(async {
        let menu_path = "/MenuBar";
        let _about: bool = conn
            .call_method(
                Some(sni_service),
                menu_path,
                Some("com.canonical.dbusmenu"),
                "AboutToShow",
                &(0i32,),
            )
            .await
            .expect("call com.canonical.dbusmenu.AboutToShow")
            .body()
            .deserialize()
            .expect("deserialize AboutToShow");

        let reply = conn
            .call_method(
                Some(sni_service),
                menu_path,
                Some("com.canonical.dbusmenu"),
                "GetLayout",
                &(0i32, -1i32, Vec::<&str>::new()),
            )
            .await
            .expect("call com.canonical.dbusmenu.GetLayout");

        let (_revision, root): (u32, DbusMenuLayoutNode) =
            reply.body().deserialize().expect("deserialize GetLayout");
        let mut out = Vec::new();
        collect_menu_tuple(root.0, &root.1, &root.2, &mut out);
        out
    })
}

/// Triggers `com.canonical.dbusmenu.Event(item_id, "clicked", 0, 0)` on `/MenuBar`.
pub fn click_dbusmenu_item(conn: &Connection, sni_service: &str, item_id: i32) {
    block_on(async {
        conn.call_method(
            Some(sni_service),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            "Event",
            &(item_id, "clicked", Variant::from(0i32), 0u32),
        )
        .await
        .expect("call com.canonical.dbusmenu.Event");
    });
}

fn unwrap_variant_str(v: &Variant<'_>) -> Option<String> {
    match v {
        Variant::Variant(inner) => unwrap_variant_str(inner),
        _ => <&str>::try_from(v).ok().map(ToOwned::to_owned),
    }
}

fn unwrap_variant_bool(v: &Variant<'_>) -> Option<bool> {
    match v {
        Variant::Variant(inner) => unwrap_variant_bool(inner),
        _ => bool::try_from(v).ok(),
    }
}

fn collect_menu_tuple(
    id: i32,
    props: &HashMap<String, OwnedVariant>,
    children: &[OwnedVariant],
    out: &mut Vec<TrayMenuEntry>,
) {
    let label = props
        .get("label")
        .and_then(|v| unwrap_variant_str(v))
        .unwrap_or_default();
    let enabled = props
        .get("enabled")
        .and_then(|v| unwrap_variant_bool(v))
        .unwrap_or(true);
    let kind = props
        .get("type")
        .and_then(|v| unwrap_variant_str(v))
        .unwrap_or_default();

    if id != 0 {
        out.push(TrayMenuEntry {
            id,
            label,
            enabled,
            kind,
        });
    }

    for child in children {
        collect_menu_variant(child, out);
    }
}

fn collect_menu_variant(node: &Variant<'_>, out: &mut Vec<TrayMenuEntry>) {
    let inner = match node {
        Variant::Variant(v) => &**v,
        other => other,
    };
    let Ok(s) = <&Structure>::try_from(inner) else {
        return;
    };
    let fields = s.fields();
    if fields.len() < 3 {
        return;
    }

    let id = i32::try_from(&fields[0]).unwrap_or(0);
    let mut label = String::new();
    let mut enabled = true;
    let mut kind = String::new();

    if let Variant::Dict(dict) = &fields[1] {
        for (k, v) in dict.iter() {
            if let Ok(key) = <&str>::try_from(k) {
                match key {
                    "label" => {
                        if let Some(s_val) = unwrap_variant_str(v) {
                            label = s_val;
                        }
                    }
                    "enabled" => {
                        if let Some(b_val) = unwrap_variant_bool(v) {
                            enabled = b_val;
                        }
                    }
                    "type" => {
                        if let Some(s_val) = unwrap_variant_str(v) {
                            kind = s_val;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if id != 0 {
        out.push(TrayMenuEntry {
            id,
            label,
            enabled,
            kind,
        });
    }

    if let Variant::Array(children) = &fields[2] {
        for child in children.iter() {
            collect_menu_variant(child, out);
        }
    }
}
