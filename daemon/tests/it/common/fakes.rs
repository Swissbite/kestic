// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reusable D-Bus system fakes on isolated session buses (`AC-M1-Q-1`, `M3-S03`, `M3-S04`,
//! `M3-S09`, `M3-S12`, `M3-S13`):
//! - `org.freedesktop.UPower` + `DisplayDevice`
//! - `org.freedesktop.NetworkManager` + `Active` + `Settings`
//! - `org.freedesktop.login1` (`Inhibit` delay pipe FD + `PrepareForSleep`)
//! - `org.freedesktop.UDisks2` (`ObjectManager` `GetManagedObjects` with block devices, filesystems
//!   and drives; `InterfacesAdded`)
//! - `org.kde.JobViewServerV2` / `org.kde.JobViewV3` + `org.freedesktop.portal.Inhibit`

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::io::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering},
};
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
            Ok(0) => false, // client closed FD -> EOF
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

// --- UDisks2 Fake -----------------------------------------------------------------------------

/// A filesystem on a drive, as UDisks2 lists it in `GetManagedObjects`.
#[derive(Debug, Clone)]
pub struct FakeUDisks2Filesystem {
    /// Last segment of the block device object path (`sdb1`).
    pub device_name: String,
    /// Filesystem label (`IdLabel`); empty for none.
    pub label: String,
    pub uuid: String,
    /// Mount points; empty when not mounted.
    pub mount_points: Vec<String>,
    /// Last segment of the drive object path.
    pub drive_name: String,
    /// `org.freedesktop.UDisks2.Block.Size`.
    pub size_bytes: u64,
    /// `org.freedesktop.UDisks2.Drive.Removable` (USB sticks, SD cards).
    pub removable: bool,
    /// `org.freedesktop.UDisks2.Drive.ConnectionBus` (`usb`, `ata`, `nvme` or empty).
    pub connection_bus: String,
}

fn owned(value: &Variant<'_>) -> OwnedVariant {
    value.try_to_owned().expect("owned variant")
}

/// NUL-terminated bytes, as UDisks2 sends paths (`ay`).
fn nul_terminated(text: &str) -> Vec<u8> {
    text.bytes().chain(std::iter::once(0)).collect()
}

type FakeObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

impl FakeUDisks2Filesystem {
    fn block_path(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!(
            "/org/freedesktop/UDisks2/block_devices/{}",
            self.device_name
        ))
        .expect("block device path")
    }

    fn drive_path(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!(
            "/org/freedesktop/UDisks2/drives/{}",
            self.drive_name
        ))
        .expect("drive path")
    }

    fn insert_into(&self, objects: &mut FakeObjects) {
        let mut block = HashMap::new();
        block.insert(
            "Device".to_string(),
            owned(&Variant::from(nul_terminated(&format!(
                "/dev/{}",
                self.device_name
            )))),
        );
        block.insert(
            "IdLabel".to_string(),
            owned(&Variant::from(self.label.as_str())),
        );
        block.insert(
            "IdUUID".to_string(),
            owned(&Variant::from(self.uuid.as_str())),
        );
        block.insert(
            "Drive".to_string(),
            owned(&Variant::from(self.drive_path().into_inner())),
        );
        block.insert("HintIgnore".to_string(), owned(&Variant::from(false)));
        block.insert("Size".to_string(), owned(&Variant::from(self.size_bytes)));
        let mut filesystem = HashMap::new();
        let mount_points: Vec<Vec<u8>> = self
            .mount_points
            .iter()
            .map(|m| nul_terminated(m))
            .collect();
        filesystem.insert(
            "MountPoints".to_string(),
            owned(&Variant::from(mount_points)),
        );
        let mut block_ifaces = HashMap::new();
        block_ifaces.insert("org.freedesktop.UDisks2.Block".to_string(), block);
        block_ifaces.insert("org.freedesktop.UDisks2.Filesystem".to_string(), filesystem);
        objects.insert(self.block_path(), block_ifaces);

        let mut drive = HashMap::new();
        drive.insert(
            "Removable".to_string(),
            owned(&Variant::from(self.removable)),
        );
        drive.insert("MediaRemovable".to_string(), owned(&Variant::from(false)));
        drive.insert(
            "ConnectionBus".to_string(),
            owned(&Variant::from(self.connection_bus.as_str())),
        );
        let mut drive_ifaces = HashMap::new();
        drive_ifaces.insert("org.freedesktop.UDisks2.Drive".to_string(), drive);
        objects.insert(self.drive_path(), drive_ifaces);
    }
}

#[derive(Default)]
struct FakeUDisks2State {
    filesystems: Vec<FakeUDisks2Filesystem>,
    /// `(can_power_off, ejectable)` per `drive_name`; defaults to `(true, false)`.
    drive_caps: HashMap<String, (bool, bool)>,
    /// `cleartext_device_name -> backing_device_name` for unlocked LUKS devices.
    crypto_backing: HashMap<String, String>,
    /// `device_name -> UDisks2 error name` (e.g. `"org.freedesktop.UDisks2.Error.DeviceBusy"`).
    unmount_errors: HashMap<String, String>,
    /// Recorded method calls in order (`Unmount:<dev>`, `Lock:<dev>`, `PowerOff:<drive>`, `Eject:<drive>`).
    calls: Vec<String>,
    /// Whether any UDisks2 method call passed `force = true`.
    force_seen: bool,
}

fn check_no_force(state: &mut FakeUDisks2State, options: &HashMap<String, OwnedVariant>) {
    if options
        .get("force")
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
    {
        state.force_seen = true;
    }
}

#[derive(Default)]
struct FakeUDisks2Manager {
    state: Arc<Mutex<FakeUDisks2State>>,
}

#[interface(name = "org.freedesktop.DBus.ObjectManager")]
impl FakeUDisks2Manager {
    fn get_managed_objects(&self) -> FakeObjects {
        let mut objects = HashMap::new();
        let state = self.state.lock().expect("udisks2 state");
        for fs in &state.filesystems {
            fs.insert_into(&mut objects);
            if let Some(backing) = state.crypto_backing.get(&fs.device_name)
                && let Some(block_ifaces) = objects.get_mut(&fs.block_path())
                && let Some(block) = block_ifaces.get_mut("org.freedesktop.UDisks2.Block")
            {
                let backing_path = OwnedObjectPath::try_from(format!(
                    "/org/freedesktop/UDisks2/block_devices/{backing}"
                ))
                .expect("backing path");
                let root_path = OwnedObjectPath::try_from("/").expect("root path");
                block.insert(
                    "CryptoBackingDevice".to_string(),
                    owned(&Variant::from(backing_path.into_inner())),
                );
                block.insert(
                    "Drive".to_string(),
                    owned(&Variant::from(root_path.into_inner())),
                );
            }
            if let Some((cleartext, _)) = state
                .crypto_backing
                .iter()
                .find(|(_, b)| *b == &fs.device_name)
                && let Some(block_ifaces) = objects.get_mut(&fs.block_path())
            {
                let mut enc = HashMap::new();
                let cleartext_path = OwnedObjectPath::try_from(format!(
                    "/org/freedesktop/UDisks2/block_devices/{cleartext}"
                ))
                .expect("cleartext path");
                enc.insert(
                    "CleartextDevice".to_string(),
                    owned(&Variant::from(cleartext_path.into_inner())),
                );
                block_ifaces.insert("org.freedesktop.UDisks2.Encrypted".to_string(), enc);
            }
            let (can_power_off, ejectable) = state
                .drive_caps
                .get(&fs.drive_name)
                .copied()
                .unwrap_or((true, false));
            if let Some(drive_ifaces) = objects.get_mut(&fs.drive_path())
                && let Some(drive) = drive_ifaces.get_mut("org.freedesktop.UDisks2.Drive")
            {
                drive.insert(
                    "CanPowerOff".to_string(),
                    owned(&Variant::from(can_power_off)),
                );
                drive.insert("Ejectable".to_string(), owned(&Variant::from(ejectable)));
            }
        }
        objects
    }

    #[zbus(signal, name = "InterfacesAdded")]
    async fn interfaces_added(
        emitter: &SignalEmitter<'_>,
        object_path: OwnedObjectPath,
        interfaces_and_properties: HashMap<String, HashMap<String, OwnedVariant>>,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "InterfacesRemoved")]
    async fn interfaces_removed(
        emitter: &SignalEmitter<'_>,
        object_path: OwnedObjectPath,
        interfaces: Vec<String>,
    ) -> zbus::Result<()>;
}

struct FakeUDisks2FilesystemIface {
    device_name: String,
    state: Arc<Mutex<FakeUDisks2State>>,
}

#[interface(name = "org.freedesktop.UDisks2.Filesystem")]
impl FakeUDisks2FilesystemIface {
    fn unmount(&self, options: HashMap<String, OwnedVariant>) -> zbus::fdo::Result<()> {
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(format!("Unmount:{}", self.device_name));
        if let Some(err_name) = state.unmount_errors.get(&self.device_name).cloned() {
            return Err(zbus::fdo::Error::Failed(err_name));
        }
        if let Some(fs) = state
            .filesystems
            .iter_mut()
            .find(|fs| fs.device_name == self.device_name)
        {
            if fs.mount_points.is_empty() {
                return Err(zbus::fdo::Error::Failed(
                    "org.freedesktop.UDisks2.Error.NotMounted".to_string(),
                ));
            }
            fs.mount_points.clear();
            Ok(())
        } else {
            Err(zbus::fdo::Error::Failed(
                "org.freedesktop.UDisks2.Error.NotMounted".to_string(),
            ))
        }
    }
}

struct FakeUDisks2EncryptedIface {
    device_name: String,
    state: Arc<Mutex<FakeUDisks2State>>,
}

#[interface(name = "org.freedesktop.UDisks2.Encrypted")]
impl FakeUDisks2EncryptedIface {
    fn lock(&self, options: HashMap<String, OwnedVariant>) -> zbus::fdo::Result<()> {
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(format!("Lock:{}", self.device_name));
        state
            .crypto_backing
            .retain(|_, backing| backing != &self.device_name);
        Ok(())
    }
}

struct FakeUDisks2DriveIface {
    drive_name: String,
    state: Arc<Mutex<FakeUDisks2State>>,
}

#[interface(name = "org.freedesktop.UDisks2.Drive")]
impl FakeUDisks2DriveIface {
    fn power_off(&self, options: HashMap<String, OwnedVariant>) -> zbus::fdo::Result<()> {
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(format!("PowerOff:{}", self.drive_name));
        state
            .filesystems
            .retain(|fs| fs.drive_name != self.drive_name);
        Ok(())
    }

    fn eject(&self, options: HashMap<String, OwnedVariant>) -> zbus::fdo::Result<()> {
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(format!("Eject:{}", self.drive_name));
        state
            .filesystems
            .retain(|fs| fs.drive_name != self.drive_name);
        Ok(())
    }
}

pub struct FakeUDisks2Handle {
    conn: Connection,
    state: Arc<Mutex<FakeUDisks2State>>,
}

impl FakeUDisks2Handle {
    pub fn start() -> Self {
        let state = Arc::new(Mutex::new(FakeUDisks2State::default()));
        let manager = FakeUDisks2Manager {
            state: Arc::clone(&state),
        };
        let conn = block_on(async move {
            zbus::connection::Builder::session()
                .name("org.freedesktop.UDisks2")
                .serve_at("/org/freedesktop/UDisks2", manager)
                .build()
                .await
                .expect("build fake UDisks2")
        });
        Self { conn, state }
    }

    fn serve_filesystem_objects(&self, device_name: &str, drive_name: &str) {
        let conn = self.conn.clone();
        let state = Arc::clone(&self.state);
        let block_path = format!("/org/freedesktop/UDisks2/block_devices/{device_name}");
        let drive_path = format!("/org/freedesktop/UDisks2/drives/{drive_name}");
        let dev = device_name.to_string();
        let drv = drive_name.to_string();
        block_on(async move {
            let server = conn.object_server();
            let _ = server
                .at(
                    block_path.as_str(),
                    FakeUDisks2FilesystemIface {
                        device_name: dev.clone(),
                        state: Arc::clone(&state),
                    },
                )
                .await;
            let _ = server
                .at(
                    block_path.as_str(),
                    FakeUDisks2EncryptedIface {
                        device_name: dev,
                        state: Arc::clone(&state),
                    },
                )
                .await;
            let _ = server
                .at(
                    drive_path.as_str(),
                    FakeUDisks2DriveIface {
                        drive_name: drv,
                        state,
                    },
                )
                .await;
        });
    }

    /// Lists `filesystem` in `GetManagedObjects` from now on (no signal).
    pub fn add_filesystem(&self, filesystem: FakeUDisks2Filesystem) {
        let dev = filesystem.device_name.clone();
        let drv = filesystem.drive_name.clone();
        self.state
            .lock()
            .expect("udisks2 state")
            .filesystems
            .push(filesystem);
        self.serve_filesystem_objects(&dev, &drv);
    }

    /// Removes the block device named `device_name` from `GetManagedObjects` (no signal).
    pub fn remove_filesystem(&self, device_name: &str) {
        self.state
            .lock()
            .expect("udisks2 state")
            .filesystems
            .retain(|fs| fs.device_name != device_name);
    }

    /// Configures `(can_power_off, ejectable)` for `drive_name`.
    pub fn set_drive_capabilities(&self, drive_name: &str, can_power_off: bool, ejectable: bool) {
        self.state
            .lock()
            .expect("udisks2 state")
            .drive_caps
            .insert(drive_name.to_string(), (can_power_off, ejectable));
    }

    /// Marks `cleartext_device` as backed by LUKS container `backing_device`.
    pub fn set_crypto_backing(&self, cleartext_device: &str, backing_device: &str) {
        self.state
            .lock()
            .expect("udisks2 state")
            .crypto_backing
            .insert(cleartext_device.to_string(), backing_device.to_string());
    }

    /// Configures `Unmount` on `device_name` to fail with `error_name`.
    pub fn set_unmount_error(&self, device_name: &str, error_name: Option<&str>) {
        let mut state = self.state.lock().expect("udisks2 state");
        match error_name {
            Some(err) => {
                state
                    .unmount_errors
                    .insert(device_name.to_string(), err.to_string());
            }
            None => {
                state.unmount_errors.remove(device_name);
            }
        }
    }

    /// Returns the recorded UDisks2 method calls (`Unmount:...`, `Lock:...`, `PowerOff:...`, `Eject:...`).
    pub fn recorded_calls(&self) -> Vec<String> {
        self.state.lock().expect("udisks2 state").calls.clone()
    }

    /// Returns whether any UDisks2 method call passed `force: true`.
    pub fn force_seen(&self) -> bool {
        self.state.lock().expect("udisks2 state").force_seen
    }

    /// Adds/replaces `filesystem` in `GetManagedObjects` and emits `InterfacesAdded`.
    pub fn mount_filesystem(&self, filesystem: FakeUDisks2Filesystem) {
        let device_name = filesystem.device_name.clone();
        let uuid = filesystem.uuid.clone();
        let mount_point = filesystem.mount_points.first().cloned().unwrap_or_default();
        self.remove_filesystem(&device_name);
        self.add_filesystem(filesystem);
        self.emit_mount_added(&device_name, &uuid, &mount_point);
    }

    /// Removes `device_name` from `GetManagedObjects` and emits `InterfacesRemoved`.
    pub fn unmount_filesystem(&self, device_name: &str) {
        self.remove_filesystem(device_name);
        self.emit_mount_removed(device_name);
    }

    /// Emits `count` back-to-back `InterfacesAdded` signals for the same mount event.
    pub fn emit_mount_burst(&self, device_name: &str, uuid: &str, mount_point: &str, count: usize) {
        for _ in 0..count {
            self.emit_mount_added(device_name, uuid, mount_point);
        }
    }

    pub fn emit_mount_removed(&self, device_name: &str) {
        let conn = self.conn.clone();
        let path = OwnedObjectPath::try_from(format!(
            "/org/freedesktop/UDisks2/block_devices/{device_name}"
        ))
        .expect("block device path");
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeUDisks2Manager>("/org/freedesktop/UDisks2")
                .await
                .expect("udisks2 iface");
            let ifaces = vec![
                "org.freedesktop.UDisks2.Block".to_string(),
                "org.freedesktop.UDisks2.Filesystem".to_string(),
            ];
            let _ =
                FakeUDisks2Manager::interfaces_removed(iface_ref.signal_emitter(), path, ifaces)
                    .await;
        });
    }

    pub fn emit_mount_added(&self, device_name: &str, uuid: &str, mount_point: &str) {
        let conn = self.conn.clone();
        let path = OwnedObjectPath::try_from(format!(
            "/org/freedesktop/UDisks2/block_devices/{device_name}"
        ))
        .expect("block device path");
        let uuid_owned = uuid.to_string();
        let mp_bytes: Vec<u8> = mount_point
            .as_bytes()
            .iter()
            .copied()
            .chain(std::iter::once(0))
            .collect();
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeUDisks2Manager>("/org/freedesktop/UDisks2")
                .await
                .expect("udisks2 iface");
            let mut block_props = HashMap::new();
            block_props.insert(
                "IdUUID".to_string(),
                Variant::from(uuid_owned.as_str())
                    .try_to_owned()
                    .expect("owned"),
            );
            let mut fs_props = HashMap::new();
            let mp_array = vec![mp_bytes];
            fs_props.insert(
                "MountPoints".to_string(),
                Variant::from(mp_array).try_to_owned().expect("owned"),
            );
            let mut ifaces = HashMap::new();
            ifaces.insert("org.freedesktop.UDisks2.Block".to_string(), block_props);
            ifaces.insert("org.freedesktop.UDisks2.Filesystem".to_string(), fs_props);
            let _ = FakeUDisks2Manager::interfaces_added(iface_ref.signal_emitter(), path, ifaces)
                .await;
        });
    }
}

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
