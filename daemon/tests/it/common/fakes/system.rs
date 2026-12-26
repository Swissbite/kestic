// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Session-bus fakes for `org.freedesktop.UPower`, `org.freedesktop.NetworkManager`, and
//! `org.freedesktop.login1`.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::io::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, Fd, OwnedObjectPath, OwnedVariant, Variant, block_on, interface};

// --- UPower Fake ------------------------------------------------------------------------------

#[derive(Default)]
pub struct FakeUPowerState {
    pub on_battery: bool,
    pub percentage: f64,
}

pub struct FakeUPower {
    state: Arc<Mutex<FakeUPowerState>>,
}

#[interface(name = "org.freedesktop.UPower")]
impl FakeUPower {
    #[zbus(property, name = "OnBattery")]
    fn on_battery(&self) -> bool {
        self.state.lock().expect("lock upower").on_battery
    }
}

pub struct FakeUPowerDevice {
    state: Arc<Mutex<FakeUPowerState>>,
}

#[interface(name = "org.freedesktop.UPower.Device")]
impl FakeUPowerDevice {
    #[zbus(property, name = "Percentage")]
    fn percentage(&self) -> f64 {
        self.state.lock().expect("lock upower").percentage
    }
}

pub struct FakeUPowerHandle {
    conn: Connection,
    state: Arc<Mutex<FakeUPowerState>>,
}

impl FakeUPowerHandle {
    pub fn start(on_battery: bool, percentage: f64) -> Self {
        let state = Arc::new(Mutex::new(FakeUPowerState {
            on_battery,
            percentage,
        }));
        let root = FakeUPower {
            state: Arc::clone(&state),
        };
        let dev = FakeUPowerDevice {
            state: Arc::clone(&state),
        };
        let conn = block_on(async move {
            zbus::connection::Builder::session()
                .name("org.freedesktop.UPower")
                .serve_at("/org/freedesktop/UPower", root)
                .serve_at("/org/freedesktop/UPower/devices/DisplayDevice", dev)
                .build()
                .await
                .expect("build fake UPower")
        });
        Self { conn, state }
    }

    pub fn set_on_battery(&self, on_battery: bool, percentage: f64) {
        {
            let mut s = self.state.lock().expect("lock upower");
            s.on_battery = on_battery;
            s.percentage = percentage;
        }
        let conn = self.conn.clone();
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeUPower>("/org/freedesktop/UPower")
                .await
                .expect("upower iface");
            let mut changed = HashMap::new();
            let val = Variant::from(on_battery);
            changed.insert("OnBattery", val);
            let _ = iface_ref
                .signal_emitter()
                .emit(
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &("org.freedesktop.UPower", changed, Vec::<&str>::new()),
                )
                .await;
        });
    }
}

// --- NetworkManager Fake ----------------------------------------------------------------------

#[derive(Default)]
pub struct FakeNmState {
    pub connectivity: u32,
    pub state: u32,
    pub metered: u32,
    pub active_connections: Vec<OwnedObjectPath>,
}

pub struct FakeNetworkManager {
    state: Arc<Mutex<FakeNmState>>,
}

#[interface(name = "org.freedesktop.NetworkManager")]
impl FakeNetworkManager {
    #[zbus(property, name = "Connectivity")]
    fn connectivity(&self) -> u32 {
        self.state.lock().expect("lock nm").connectivity
    }

    #[zbus(property, name = "State")]
    fn state(&self) -> u32 {
        self.state.lock().expect("lock nm").state
    }

    #[zbus(property, name = "Metered")]
    fn metered(&self) -> u32 {
        self.state.lock().expect("lock nm").metered
    }

    #[zbus(property, name = "ActiveConnections")]
    fn active_connections(&self) -> Vec<OwnedObjectPath> {
        self.state
            .lock()
            .expect("lock nm")
            .active_connections
            .clone()
    }

    #[zbus(signal, name = "StateChanged")]
    async fn nm_state_changed(emitter: &SignalEmitter<'_>, state: u32) -> zbus::Result<()>;
}

pub struct FakeNmActiveConn {
    id: Arc<Mutex<String>>,
}

#[interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl FakeNmActiveConn {
    #[zbus(property, name = "Id")]
    fn id(&self) -> String {
        self.id.lock().expect("lock nm active id").clone()
    }
}

pub struct FakeNmSettings {
    paths: Vec<OwnedObjectPath>,
}

#[interface(name = "org.freedesktop.NetworkManager.Settings")]
impl FakeNmSettings {
    #[zbus(name = "ListConnections")]
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        self.paths.clone()
    }
}

pub struct FakeNmSavedConn {
    id: String,
    conn_type: &'static str,
}

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl FakeNmSavedConn {
    #[zbus(name = "GetSettings")]
    fn get_settings(&self) -> HashMap<String, HashMap<String, OwnedVariant>> {
        let mut conn_map = HashMap::new();
        conn_map.insert(
            "id".to_string(),
            Variant::from(self.id.as_str())
                .try_to_owned()
                .expect("owned"),
        );
        conn_map.insert(
            "type".to_string(),
            Variant::from(self.conn_type).try_to_owned().expect("owned"),
        );
        let mut root = HashMap::new();
        root.insert("connection".to_string(), conn_map);
        root
    }
}

/// Saved wired profile the fake NetworkManager always lists (never an allowed network).
pub const FAKE_NM_WIRED_ID: &str = "Kabelgebundene Verbindung 1";
/// Loopback profile the fake NetworkManager always lists (never an allowed network).
pub const FAKE_NM_LOOPBACK_ID: &str = "lo";

pub struct FakeNetworkManagerHandle {
    conn: Connection,
    state: Arc<Mutex<FakeNmState>>,
    active_id: Arc<Mutex<String>>,
    active_path: OwnedObjectPath,
}

impl FakeNetworkManagerHandle {
    pub fn start(
        connected: bool,
        metered: bool,
        active_network: Option<&str>,
        known_networks: &[&str],
    ) -> Self {
        let active_path =
            OwnedObjectPath::try_from("/org/freedesktop/NetworkManager/ActiveConnection/1")
                .expect("active path");
        let active_id_str = active_network.unwrap_or("").to_string();
        let active_connections = if active_network.is_some() {
            vec![active_path.clone()]
        } else {
            Vec::new()
        };

        let state = Arc::new(Mutex::new(FakeNmState {
            connectivity: if connected { 4 } else { 1 },
            state: if connected { 70 } else { 20 },
            metered: if metered { 1 } else { 2 },
            active_connections,
        }));
        let active_id = Arc::new(Mutex::new(active_id_str));

        let nm_iface = FakeNetworkManager {
            state: Arc::clone(&state),
        };
        let active_iface = FakeNmActiveConn {
            id: Arc::clone(&active_id),
        };

        // Known Wi-Fi networks plus the non-Wi-Fi profiles NetworkManager always lists
        // (wired, loopback): only the Wi-Fi ones may be offered as allowed networks.
        let saved: Vec<(String, &'static str)> = known_networks
            .iter()
            .map(|s| (s.to_string(), "802-11-wireless"))
            .chain([
                (FAKE_NM_WIRED_ID.to_string(), "802-3-ethernet"),
                (FAKE_NM_LOOPBACK_ID.to_string(), "loopback"),
            ])
            .collect();
        let mut saved_paths = Vec::new();
        for (idx, _) in saved.iter().enumerate() {
            let p = OwnedObjectPath::try_from(format!(
                "/org/freedesktop/NetworkManager/Settings/{idx}"
            ))
            .expect("saved path");
            saved_paths.push(p);
        }
        let settings_iface = FakeNmSettings {
            paths: saved_paths.clone(),
        };
        let known_owned: Vec<(OwnedObjectPath, (String, &'static str))> =
            saved_paths.into_iter().zip(saved).collect();
        let ap_clone = active_path.clone();

        let conn = block_on(async move {
            let mut builder = zbus::connection::Builder::session()
                .name("org.freedesktop.NetworkManager")
                .serve_at("/org/freedesktop/NetworkManager", nm_iface)
                .serve_at(ap_clone, active_iface)
                .serve_at("/org/freedesktop/NetworkManager/Settings", settings_iface);
            for (path, (id, conn_type)) in known_owned {
                builder = builder.serve_at(path, FakeNmSavedConn { id, conn_type });
            }
            builder.build().await.expect("build fake NetworkManager")
        });

        Self {
            conn,
            state,
            active_id,
            active_path,
        }
    }

    pub fn update(&self, connected: bool, metered: bool, active_network: Option<&str>) {
        let new_state = if connected { 70 } else { 20 };
        let new_conn = if connected { 4 } else { 1 };
        let new_metered = if metered { 1 } else { 2 };
        {
            let mut s = self.state.lock().expect("lock nm");
            s.connectivity = new_conn;
            s.state = new_state;
            s.metered = new_metered;
            s.active_connections = if active_network.is_some() {
                vec![self.active_path.clone()]
            } else {
                Vec::new()
            };
        }
        *self.active_id.lock().expect("lock nm active id") =
            active_network.unwrap_or("").to_string();

        let conn = self.conn.clone();
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeNetworkManager>("/org/freedesktop/NetworkManager")
                .await
                .expect("nm iface");
            let _ =
                FakeNetworkManager::nm_state_changed(iface_ref.signal_emitter(), new_state).await;
        });
    }
}

// --- systemd-logind Fake ----------------------------------------------------------------------

struct LogindRecorder {
    inhibit_calls: Mutex<Vec<(String, String, String, String)>>,
    peer_sockets: Mutex<Vec<UnixStream>>,
}

struct FakeLogindManager {
    recorder: Arc<LogindRecorder>,
}

#[interface(name = "org.freedesktop.login1.Manager")]
impl FakeLogindManager {
    #[zbus(name = "Inhibit")]
    fn inhibit(
        &self,
        what: &str,
        who: &str,
        why: &str,
        mode: &str,
    ) -> zbus::fdo::Result<Fd<'static>> {
        self.recorder.inhibit_calls.lock().expect("lock").push((
            what.to_string(),
            who.to_string(),
            why.to_string(),
            mode.to_string(),
        ));
        let (peer_end, client_end) =
            UnixStream::pair().map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let _ = peer_end.set_nonblocking(true);
        self.recorder
            .peer_sockets
            .lock()
            .expect("lock")
            .push(peer_end);
        let owned: OwnedFd = client_end.into();
        Ok(Fd::from(owned))
    }

    #[zbus(signal, name = "PrepareForSleep")]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

pub struct FakeLogindHandle {
    conn: Connection,
    recorder: Arc<LogindRecorder>,
}

impl FakeLogindHandle {
    pub fn start() -> Self {
        let recorder = Arc::new(LogindRecorder {
            inhibit_calls: Mutex::new(Vec::new()),
            peer_sockets: Mutex::new(Vec::new()),
        });
        let iface = FakeLogindManager {
            recorder: Arc::clone(&recorder),
        };
        let conn = block_on(async move {
            zbus::connection::Builder::session()
                .name("org.freedesktop.login1")
                .serve_at("/org/freedesktop/login1", iface)
                .build()
                .await
                .expect("build fake logind")
        });
        Self { conn, recorder }
    }

    pub fn inhibit_call_count(&self) -> usize {
        self.recorder.inhibit_calls.lock().expect("lock").len()
    }

    /// Returns every recorded `Inhibit(what, who, why, mode)` call in arrival order.
    pub fn inhibit_calls(&self) -> Vec<(String, String, String, String)> {
        self.recorder.inhibit_calls.lock().expect("lock").clone()
    }

    /// Returns how many previously acquired inhibitor FDs are still held open by clients.
    pub fn open_inhibitor_count(&self) -> usize {
        let mut peers = self.recorder.peer_sockets.lock().expect("lock");
        let mut open = 0usize;
        let mut buf = [0u8; 8];
        peers.retain_mut(|sock| match sock.read(&mut buf) {
            Ok(0) => false,
            Ok(_) => {
                open += 1;
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                open += 1;
                true
            }
            Err(_) => false,
        });
        open
    }

    pub fn emit_prepare_for_sleep(&self, start: bool) {
        let conn = self.conn.clone();
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeLogindManager>("/org/freedesktop/login1")
                .await
                .expect("logind iface");
            let _ = FakeLogindManager::prepare_for_sleep(iface_ref.signal_emitter(), start).await;
        });
    }
}
