// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Session-bus fake for `org.freedesktop.UDisks2` (`ObjectManager`, `Block`, `Filesystem`,
//! `Encrypted`, and `Drive`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::names::InterfaceName;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant, block_on, interface};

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
    /// `<Method>:<target>` -> UDisks2/D-Bus error name (e.g. `Unmount:sdb1`, `Lock:sdb1`, `PowerOff:drive_sdb1`, `Eject:drive_sdb1`).
    method_errors: HashMap<String, String>,
    /// `<Method>:<target>` (or `"GetManagedObjects"`) -> artificial delay before handling.
    method_delays: HashMap<String, Duration>,
    /// Recorded method calls in order (`Unmount:<dev>`, `Lock:<dev>`, `PowerOff:<drive>`, `Eject:<drive>`).
    calls: Vec<String>,
    /// Whether any UDisks2 method call passed `force = true`.
    force_seen: bool,
}

fn maybe_delay(state: &Arc<Mutex<FakeUDisks2State>>, key: &str) {
    let delay = state
        .lock()
        .expect("udisks2 state")
        .method_delays
        .get(key)
        .copied();
    if let Some(d) = delay {
        // quiet window: intentional fault-injection delay for FakeUDisks2
        std::thread::sleep(d);
    }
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
    fn get_managed_objects(&self) -> zbus::fdo::Result<FakeObjects> {
        maybe_delay(&self.state, "GetManagedObjects");
        let mut objects = HashMap::new();
        let state = self.state.lock().expect("udisks2 state");
        if let Some(err_name) = state.method_errors.get("GetManagedObjects") {
            return Err(zbus::fdo::Error::Failed(err_name.clone()));
        }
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
        Ok(objects)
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
        let key = format!("Unmount:{}", self.device_name);
        maybe_delay(&self.state, &key);
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(key.clone());
        if let Some(err_name) = state.method_errors.get(&key).cloned() {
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
        let key = format!("Lock:{}", self.device_name);
        maybe_delay(&self.state, &key);
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(key.clone());
        if let Some(err_name) = state.method_errors.get(&key).cloned() {
            return Err(zbus::fdo::Error::Failed(err_name));
        }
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
        let key = format!("PowerOff:{}", self.drive_name);
        maybe_delay(&self.state, &key);
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(key.clone());
        let (can_power_off, _) = state
            .drive_caps
            .get(&self.drive_name)
            .copied()
            .unwrap_or((true, false));
        if !can_power_off {
            return Err(zbus::fdo::Error::NotSupported(format!(
                "drive {} cannot power off",
                self.drive_name
            )));
        }
        if let Some(err_name) = state.method_errors.get(&key).cloned() {
            return Err(zbus::fdo::Error::Failed(err_name));
        }
        state
            .filesystems
            .retain(|fs| fs.drive_name != self.drive_name);
        Ok(())
    }

    fn eject(&self, options: HashMap<String, OwnedVariant>) -> zbus::fdo::Result<()> {
        let key = format!("Eject:{}", self.drive_name);
        maybe_delay(&self.state, &key);
        let mut state = self.state.lock().expect("udisks2 state");
        check_no_force(&mut state, &options);
        drop(options);
        state.calls.push(key.clone());
        if let Some(err_name) = state.method_errors.get(&key).cloned() {
            return Err(zbus::fdo::Error::Failed(err_name));
        }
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
        self.set_method_error(&format!("Unmount:{device_name}"), error_name);
    }

    /// Configures `Lock` on `device_name` to fail with `error_name`.
    pub fn set_lock_error(&self, device_name: &str, error_name: Option<&str>) {
        self.set_method_error(&format!("Lock:{device_name}"), error_name);
    }

    /// Configures `PowerOff` on `drive_name` to fail with `error_name`.
    pub fn set_power_off_error(&self, drive_name: &str, error_name: Option<&str>) {
        self.set_method_error(&format!("PowerOff:{drive_name}"), error_name);
    }

    /// Configures `Eject` on `drive_name` to fail with `error_name`.
    pub fn set_eject_error(&self, drive_name: &str, error_name: Option<&str>) {
        self.set_method_error(&format!("Eject:{drive_name}"), error_name);
    }

    /// Configures an error on any UDisks2 method key (`Unmount:<dev>`, `Lock:<dev>`,
    /// `PowerOff:<drive>`, `Eject:<drive>`, or `GetManagedObjects`).
    pub fn set_method_error(&self, method_key: &str, error_name: Option<&str>) {
        let mut state = self.state.lock().expect("udisks2 state");
        match error_name {
            Some(err) => {
                state
                    .method_errors
                    .insert(method_key.to_string(), err.to_string());
            }
            None => {
                state.method_errors.remove(method_key);
            }
        }
    }

    /// Configures an artificial delay for `method_key` (`Unmount:<dev>`, `Lock:<dev>`,
    /// `PowerOff:<drive>`, `Eject:<drive>`, or `GetManagedObjects`).
    pub fn set_method_delay(&self, method_key: &str, delay: Option<Duration>) {
        let mut state = self.state.lock().expect("udisks2 state");
        match delay {
            Some(d) => {
                state.method_delays.insert(method_key.to_string(), d);
            }
            None => {
                state.method_delays.remove(method_key);
            }
        }
    }

    /// Updates `MountPoints` for `device_name` and emits `org.freedesktop.DBus.Properties.PropertiesChanged`.
    pub fn emit_properties_changed(&self, device_name: &str, mount_points: &[String]) {
        {
            let mut state = self.state.lock().expect("udisks2 state");
            if let Some(fs) = state
                .filesystems
                .iter_mut()
                .find(|fs| fs.device_name == device_name)
            {
                fs.mount_points = mount_points.to_owned();
            }
        }
        let conn = self.conn.clone();
        let path = format!("/org/freedesktop/UDisks2/block_devices/{device_name}");
        let mp_array: Vec<Vec<u8>> = mount_points.iter().map(|m| nul_terminated(m)).collect();
        block_on(async move {
            let iface_ref = conn
                .object_server()
                .interface::<_, FakeUDisks2FilesystemIface>(path.as_str())
                .await
                .expect("filesystem iface");
            let mut changed = HashMap::new();
            let mp_val = Variant::from(mp_array);
            changed.insert("MountPoints", mp_val);
            let _ = zbus::fdo::Properties::properties_changed(
                iface_ref.signal_emitter(),
                InterfaceName::from_static_str_unchecked("org.freedesktop.UDisks2.Filesystem"),
                changed,
                Cow::Borrowed(&[]),
            )
            .await;
        });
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
