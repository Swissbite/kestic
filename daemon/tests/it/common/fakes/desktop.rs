// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Session-bus fakes for `org.kde.JobViewServerV2` / `org.kde.JobViewV3` and
//! `org.freedesktop.portal.Inhibit`, plus `LockableSecretStore`, `DesktopFakes`, and `StdFakes`.

use super::system::{FakeNetworkManagerHandle, FakeUPowerHandle};
use super::tray_notify::{NotificationCapture, start_fake_notifications, start_fake_sni_watcher};
use crate::common::isolation::{TestSecretStore, isolated_secret_store};
use kestic_core::model::DestinationId;
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, block_on, interface};

// --- JobViewServerV2 & JobViewV3 Fake ---------------------------------------------------------

/// Destination description fields passed to Plasma JobView (`labelName0`, `label0`, `destUrl`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct JobDestFields {
    pub label_name: Option<String>,
    pub label_value: Option<String>,
    pub dest_url: Option<String>,
}

fn extract_dest_fields(map: &HashMap<String, OwnedVariant>) -> JobDestFields {
    let string = |key: &str| {
        map.get(key)
            .and_then(|v| <&str>::try_from(v).ok())
            .map(ToOwned::to_owned)
    };
    JobDestFields {
        label_name: string("labelName0"),
        label_value: string("label0"),
        dest_url: string("destUrl"),
    }
}

#[derive(Default)]
pub struct FakeJobViewRecorder {
    pub request_count: AtomicU32,
    pub desktop_entry: Mutex<String>,
    pub capabilities: AtomicI32,
    pub updates: Mutex<Vec<(u32, String)>>,
    /// `(processedBytes, totalBytes, speed)` of every `update`, in the order of `updates`.
    pub sizes: Mutex<Vec<(u64, u64, u64)>>,
    /// Destination description fields passed in `requestView` `hints`.
    pub request_dest: Mutex<JobDestFields>,
    /// Destination description fields passed in every `update`, in the order of `updates`.
    pub update_dests: Mutex<Vec<JobDestFields>>,
    pub terminated: AtomicBool,
    /// Every `terminate(error_code, error_message, ..)` call in arrival order.
    pub terminations: Mutex<Vec<(u32, String)>>,
    /// `immediate` hint of the last `requestView`.
    pub immediate: AtomicBool,
    /// D-Bus sender (unique name) of the last `requestView`, `update` and `terminate` call.
    pub request_sender: Mutex<String>,
    pub update_sender: Mutex<String>,
    pub terminate_sender: Mutex<String>,
}

struct FakeJobViewServerV2 {
    recorder: Arc<FakeJobViewRecorder>,
    view_path: OwnedObjectPath,
}

#[interface(name = "org.kde.JobViewServerV2")]
impl FakeJobViewServerV2 {
    // The zbus interface macro passes the message header by value.
    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "requestView")]
    fn request_view(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        desktop_entry: &str,
        capabilities: i32,
        hints: &HashMap<String, OwnedVariant>,
    ) -> OwnedObjectPath {
        if let Some(sender) = hdr.sender() {
            *self.recorder.request_sender.lock().expect("lock") = sender.to_string();
        }
        if let Some(imm) = hints.get("immediate").and_then(|v| bool::try_from(v).ok()) {
            self.recorder.immediate.store(imm, Ordering::SeqCst);
        }
        *self.recorder.request_dest.lock().expect("lock") = extract_dest_fields(hints);
        self.recorder.request_count.fetch_add(1, Ordering::SeqCst);
        *self.recorder.desktop_entry.lock().expect("lock") = desktop_entry.to_string();
        self.recorder
            .capabilities
            .store(capabilities, Ordering::SeqCst);
        self.view_path.clone()
    }
}

struct FakeJobViewV3 {
    recorder: Arc<FakeJobViewRecorder>,
}

#[interface(name = "org.kde.JobViewV3")]
impl FakeJobViewV3 {
    // The zbus interface macro passes the message header by value.
    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "update")]
    fn update(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        properties: &HashMap<String, OwnedVariant>,
    ) {
        if let Some(sender) = hdr.sender() {
            *self.recorder.update_sender.lock().expect("lock") = sender.to_string();
        }
        let pct = properties
            .get("percent")
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        let msg = properties
            .get("infoMessage")
            .and_then(|v| <&str>::try_from(v).ok())
            .unwrap_or("")
            .to_string();
        let number = |key: &str| {
            properties
                .get(key)
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0)
        };
        self.recorder.sizes.lock().expect("lock").push((
            number("processedBytes"),
            number("totalBytes"),
            number("speed"),
        ));
        self.recorder
            .update_dests
            .lock()
            .expect("lock")
            .push(extract_dest_fields(properties));
        self.recorder.updates.lock().expect("lock").push((pct, msg));
    }

    // The zbus interface macro passes the message header by value.
    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "terminate")]
    fn terminate(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        error_code: u32,
        error_message: &str,
        _hints: &HashMap<String, OwnedVariant>,
    ) {
        if let Some(sender) = hdr.sender() {
            *self.recorder.terminate_sender.lock().expect("lock") = sender.to_string();
        }
        self.recorder
            .terminations
            .lock()
            .expect("lock")
            .push((error_code, error_message.to_string()));
        self.recorder.terminated.store(true, Ordering::SeqCst);
    }

    #[zbus(signal, name = "cancelRequested")]
    async fn cancel_requested(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub struct FakeJobViewHandle {
    conn: Connection,
    view_path: OwnedObjectPath,
    pub recorder: Arc<FakeJobViewRecorder>,
}

impl FakeJobViewHandle {
    pub fn start(bus_name: &str) -> Self {
        let recorder = Arc::new(FakeJobViewRecorder::default());
        let view_path = OwnedObjectPath::try_from("/JobViewServer/JobView_1").expect("view path");
        let server_iface = FakeJobViewServerV2 {
            recorder: Arc::clone(&recorder),
            view_path: view_path.clone(),
        };
        let view_iface = FakeJobViewV3 {
            recorder: Arc::clone(&recorder),
        };
        let bus_owned = bus_name.to_string();
        let vp_clone = view_path.clone();
        let conn = block_on(async move {
            zbus::connection::Builder::session()
                .name(bus_owned)
                .serve_at("/JobViewServer", server_iface)
                .serve_at(vp_clone, view_iface)
                .build()
                .await
                .expect("build fake JobViewServer")
        });
        Self {
            conn,
            view_path,
            recorder,
        }
    }

    pub fn emit_cancel_requested(&self) {
        let conn = self.conn.clone();
        let vp = self.view_path.clone();
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeJobViewV3>(vp.as_str())
                .await
                .expect("job view iface");
            let _ = FakeJobViewV3::cancel_requested(iface_ref.signal_emitter()).await;
        });
    }
}

// --- Portal Inhibit Fake ----------------------------------------------------------------------

#[derive(Default)]
pub struct FakePortalRecorder {
    pub inhibit_count: AtomicU32,
    pub last_flags: AtomicU32,
    pub closed_count: AtomicU32,
    pub last_reason: Mutex<String>,
}

struct FakePortalInhibit {
    recorder: Arc<FakePortalRecorder>,
    req_path: OwnedObjectPath,
}

#[interface(name = "org.freedesktop.portal.Inhibit")]
impl FakePortalInhibit {
    fn inhibit(
        &self,
        _window: &str,
        flags: u32,
        options: &HashMap<String, OwnedVariant>,
    ) -> OwnedObjectPath {
        // Count last: tests wait for the count and then read flags and reason.
        self.recorder.last_flags.store(flags, Ordering::SeqCst);
        if let Some(reason) = options.get("reason").and_then(|v| <&str>::try_from(v).ok()) {
            *self.recorder.last_reason.lock().expect("lock") = reason.to_string();
        }
        self.recorder.inhibit_count.fetch_add(1, Ordering::SeqCst);
        self.req_path.clone()
    }
}

struct FakePortalRequest {
    recorder: Arc<FakePortalRecorder>,
}

#[interface(name = "org.freedesktop.portal.Request")]
impl FakePortalRequest {
    fn close(&self) {
        self.recorder.closed_count.fetch_add(1, Ordering::SeqCst);
    }
}

pub struct FakePortalInhibitHandle {
    _conn: Connection,
    pub recorder: Arc<FakePortalRecorder>,
}

impl FakePortalInhibitHandle {
    pub fn start() -> Self {
        let recorder = Arc::new(FakePortalRecorder::default());
        let req_path =
            OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/kestic/1")
                .expect("req path");
        let inhibit = FakePortalInhibit {
            recorder: Arc::clone(&recorder),
            req_path: req_path.clone(),
        };
        let request = FakePortalRequest {
            recorder: Arc::clone(&recorder),
        };
        let conn = block_on(async move {
            zbus::connection::Builder::session()
                .name("org.freedesktop.portal.Desktop")
                .serve_at("/org/freedesktop/portal/desktop", inhibit)
                .serve_at(req_path, request)
                .build()
                .await
                .expect("build fake portal inhibit")
        });
        Self {
            _conn: conn,
            recorder,
        }
    }
}

// --- LockableSecretStore & Bundled Fakes ------------------------------------------------------

/// The isolated test keyring behind a switch: while locked, reads, writes and availability
/// probes fail with `LockedOrPromptRequired`; `unlock_interactive` unlocks it. Counts the
/// availability probes.
pub struct LockableSecretStore {
    inner: TestSecretStore,
    pub locked: Arc<AtomicBool>,
    pub availability_checks: Arc<AtomicUsize>,
}

impl LockableSecretStore {
    pub fn new(locked: bool) -> Self {
        Self {
            inner: isolated_secret_store(),
            locked: Arc::new(AtomicBool::new(locked)),
            availability_checks: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn fail_if_locked(&self) -> Result<(), SecretError> {
        if self.locked.load(Ordering::SeqCst) {
            return Err(SecretError::LockedOrPromptRequired(
                "locked for test".to_string(),
            ));
        }
        Ok(())
    }
}

impl SecretStore for LockableSecretStore {
    fn set_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
        value: &SecretValue,
    ) -> Result<(), SecretError> {
        self.fail_if_locked()?;
        self.inner.set_secret(target_id, kind, value)
    }

    fn get_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        self.fail_if_locked()?;
        self.inner.get_secret(target_id, kind)
    }

    fn delete_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<(), SecretError> {
        self.inner.delete_secret(target_id, kind)
    }

    fn check_availability(&self) -> Result<(), SecretError> {
        self.availability_checks.fetch_add(1, Ordering::SeqCst);
        self.fail_if_locked()?;
        self.inner.check_availability()
    }

    fn unlock_interactive(&self) -> Result<(), SecretError> {
        self.locked.store(false, Ordering::SeqCst);
        Ok(())
    }
}

/// Notifications and StatusNotifierWatcher fakes on the session bus.
pub struct DesktopFakes {
    pub notif: Arc<NotificationCapture>,
    pub sni_conn: Connection,
    /// Connection of the notification server fake, which sends its signals.
    pub notif_conn: Connection,
}

impl DesktopFakes {
    pub fn start() -> Self {
        let (notif_conn, notif) = start_fake_notifications();
        Self {
            notif,
            sni_conn: start_fake_sni_watcher(),
            notif_conn,
        }
    }
}

/// Power and network state of [`StdFakes::start_with`]; the default is AC power at 100 % and an
/// unmetered connection to the known network `Heim`.
#[derive(Clone, Copy)]
pub struct FakeSetup<'a> {
    pub on_battery: bool,
    pub percentage: f64,
    pub connected: bool,
    pub metered: bool,
    pub active_network: Option<&'a str>,
    pub known_networks: &'a [&'a str],
}

impl Default for FakeSetup<'_> {
    fn default() -> Self {
        Self {
            on_battery: false,
            percentage: 100.0,
            connected: true,
            metered: false,
            active_network: Some("Heim"),
            known_networks: &["Heim"],
        }
    }
}

/// The standard fakes needed by daemon tests on the session bus: notifications, a
/// StatusNotifierWatcher, UPower (AC power) and NetworkManager (connected to `Heim`).
pub struct StdFakes {
    pub upower: FakeUPowerHandle,
    pub nm: FakeNetworkManagerHandle,
    pub notif: Arc<NotificationCapture>,
    pub sni_conn: Connection,
    /// Connection of the notification server fake, which sends its signals.
    pub notif_conn: Connection,
}

impl StdFakes {
    /// On AC power at 100 %.
    pub fn start() -> Self {
        Self::start_with(FakeSetup::default())
    }

    pub fn start_with_power(on_battery: bool, percentage: f64) -> Self {
        Self::start_with(FakeSetup {
            on_battery,
            percentage,
            ..FakeSetup::default()
        })
    }

    pub fn start_with(setup: FakeSetup<'_>) -> Self {
        let desktop = DesktopFakes::start();
        Self {
            upower: FakeUPowerHandle::start(setup.on_battery, setup.percentage),
            nm: FakeNetworkManagerHandle::start(
                setup.connected,
                setup.metered,
                setup.active_network,
                setup.known_networks,
            ),
            notif: desktop.notif,
            sni_conn: desktop.sni_conn,
            notif_conn: desktop.notif_conn,
        }
    }
}
