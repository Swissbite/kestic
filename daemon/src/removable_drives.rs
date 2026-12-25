// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Mounted removable drives from UDisks2 (`ListRemovableDrives`) and removable destination
//! identity / mountpoint probing.

use crate::dbus_api::{DestinationAvailabilityDto, RemovableDriveDto};
use crate::monitors::{MonitorBusConfig, connect_target_bus, name_has_owner};
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::destination::{DEFAULT_CONNECT_TIMEOUT, preflight_check_destination};
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::mount::{
    MountInspector, current_home_dir, is_path_on_dedicated_mount, resolved_mount_point,
};
use kestic_core::removable::{
    MountedRemovableDrive, RemovableMountResolution, deepest_matching_drive,
    is_legacy_removable_mount_path, resolve_removable_destination_mount, strip_mount_relative_path,
};
use kestic_i18n::codes::EjectOutcome;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant, block_on};

const UDISKS2_DEST: &str = "org.freedesktop.UDisks2";
const UDISKS2_PATH: &str = "/org/freedesktop/UDisks2";
const BLOCK_IFACE: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM_IFACE: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED_IFACE: &str = "org.freedesktop.UDisks2.Encrypted";
const DRIVE_IFACE: &str = "org.freedesktop.UDisks2.Drive";

/// Properties by interface name of one UDisks2 object.
type ObjectInterfaces = HashMap<String, HashMap<String, OwnedVariant>>;

/// Result of `org.freedesktop.DBus.ObjectManager.GetManagedObjects`.
type ManagedObjects = HashMap<OwnedObjectPath, ObjectInterfaces>;

/// Daemon-detected removable metadata for a local destination path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DetectedRemovableMetadata {
    pub(crate) is_removable: bool,
    pub(crate) fs_uuid: Option<String>,
    pub(crate) drive_label: Option<String>,
    pub(crate) mount_relative_path: Option<PathBuf>,
}

impl DetectedRemovableMetadata {
    /// Applies detected removable metadata onto `dest`.
    pub(crate) fn apply_to(&self, dest: &mut Destination) {
        dest.is_removable = self.is_removable;
        dest.fs_uuid = self.fs_uuid.clone();
        dest.drive_label = self.drive_label.clone();
        dest.mount_relative_path = self.mount_relative_path.clone();
    }
}

/// Result of probing a local destination against UDisks2 and mountinfo.
#[derive(Debug, Clone)]
pub(crate) struct LocalDestinationProbe {
    pub(crate) availability: DestinationAvailabilityDto,
    pub(crate) is_removable: bool,
    pub(crate) connected: bool,
    pub(crate) uuid_mismatch: Option<(String, String)>,
    pub(crate) shifted_path: Option<PathBuf>,
    pub(crate) refreshed_label: Option<String>,
}

fn prop<'a>(object: &'a ObjectInterfaces, iface: &str, name: &str) -> Option<&'a OwnedVariant> {
    object.get(iface)?.get(name)
}

fn prop_bool(object: &ObjectInterfaces, iface: &str, name: &str) -> bool {
    prop(object, iface, name).is_some_and(|v| bool::try_from(v).unwrap_or(false))
}

fn prop_str(object: &ObjectInterfaces, iface: &str, name: &str) -> String {
    prop(object, iface, name)
        .and_then(|v| <&str>::try_from(v).ok())
        .map_or_default(|s| s.trim().to_string())
}

fn prop_path(object: &ObjectInterfaces, iface: &str, name: &str) -> Option<String> {
    let value = prop(object, iface, name)?;
    let path = <&ObjectPath<'_>>::try_from(value).ok()?.as_str();
    (path != "/").then(|| path.to_string())
}

/// Bytes of an `ay` property without the trailing NUL UDisks2 adds.
fn bytes_to_string(mut bytes: Vec<u8>) -> String {
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn first_mount_point(object: &ObjectInterfaces) -> Option<String> {
    let value = prop(object, FILESYSTEM_IFACE, "MountPoints")?.clone();
    Vec::<Vec<u8>>::try_from(value)
        .ok()?
        .into_iter()
        .map(bytes_to_string)
        .find(|mp| !mp.is_empty())
}

/// The drive object path a block device belongs to; an unlocked encrypted device follows its
/// `CryptoBackingDevice` chain (up to 8 hops) to the physical drive.
fn drive_path_of(objects: &ManagedObjects, block: &ObjectInterfaces) -> Option<String> {
    let mut current = block;
    for _ in 0..8 {
        if let Some(drive_path) = prop_path(current, BLOCK_IFACE, "Drive") {
            return Some(drive_path);
        }
        let backing = prop_path(current, BLOCK_IFACE, "CryptoBackingDevice")?;
        current = objects.get(&OwnedObjectPath::try_from(backing).ok()?)?;
    }
    None
}

/// The drive object a block device belongs to; an unlocked encrypted device takes the drive of
/// the device it is backed by.
fn drive_of<'a>(
    objects: &'a ManagedObjects,
    block: &ObjectInterfaces,
) -> Option<&'a ObjectInterfaces> {
    let drive_path = drive_path_of(objects, block)?;
    objects.get(&OwnedObjectPath::try_from(drive_path).ok()?)
}

/// Buses whose drives can be unplugged; UDisks2 does not always set `Removable` for USB hard
/// disks behind a SATA bridge.
const HOTPLUG_BUSES: [&str; 2] = ["usb", "ieee1394"];

fn is_removable(drive: &ObjectInterfaces) -> bool {
    prop_bool(drive, DRIVE_IFACE, "Removable")
        || prop_bool(drive, DRIVE_IFACE, "MediaRemovable")
        || HOTPLUG_BUSES.contains(&prop_str(drive, DRIVE_IFACE, "ConnectionBus").as_str())
}

fn prop_u64(object: &ObjectInterfaces, iface: &str, name: &str) -> u64 {
    prop(object, iface, name).map_or(0, |v| u64::try_from(v).unwrap_or(0))
}

/// Mounted filesystems on drives that can be unplugged (USB disks, SD cards, …), sorted by
/// label and mount point.
fn removable_drives(objects: &ManagedObjects) -> Vec<RemovableDriveDto> {
    let mut drives: Vec<RemovableDriveDto> = objects
        .values()
        .filter(|object| !prop_bool(object, BLOCK_IFACE, "HintIgnore"))
        .filter_map(|object| {
            let mount_point = first_mount_point(object)?;
            let drive = drive_of(objects, object)?;
            is_removable(drive).then(|| RemovableDriveDto {
                label: prop_str(object, BLOCK_IFACE, "IdLabel"),
                mount_point,
                fs_uuid: prop_str(object, BLOCK_IFACE, "IdUUID"),
                size_bytes: prop_u64(object, BLOCK_IFACE, "Size"),
            })
        })
        .collect();
    drives.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.mount_point.cmp(&b.mount_point))
    });
    drives
}

fn fetch_removable_drives(cfg: &MonitorBusConfig) -> Option<Vec<RemovableDriveDto>> {
    block_on(async move {
        let conn = connect_target_bus(cfg).await.ok()?;
        if !name_has_owner(&conn, UDISKS2_DEST).await {
            return None;
        }
        let proxy = match Proxy::new(
            &conn,
            UDISKS2_DEST,
            UDISKS2_PATH,
            "org.freedesktop.DBus.ObjectManager",
        )
        .await
        {
            Ok(proxy) => proxy,
            Err(err) => {
                eprintln!("kestic-daemon: UDisks2 ObjectManager proxy failed: {err}");
                return None;
            }
        };
        match proxy
            .call::<_, _, ManagedObjects>("GetManagedObjects", &())
            .await
        {
            Ok(objects) => Some(removable_drives(&objects)),
            Err(err) => {
                eprintln!("kestic-daemon: UDisks2 GetManagedObjects failed: {err}");
                None
            }
        }
    })
}

/// Asks UDisks2 for its objects; empty when UDisks2 is not running or the call fails.
pub(crate) fn list_removable_drives(cfg: &MonitorBusConfig) -> Vec<RemovableDriveDto> {
    fetch_removable_drives(cfg).unwrap_or_default()
}

/// Asks UDisks2 for mounted removable drives; returns `None` when UDisks2 is unavailable on the
/// bus, distinguishing absence from an empty list of connected drives.
pub(crate) fn list_removable_drives_optional(
    cfg: &MonitorBusConfig,
) -> Option<Vec<MountedRemovableDrive>> {
    let dtos = fetch_removable_drives(cfg)?;
    Some(
        dtos.into_iter()
            .map(|d| MountedRemovableDrive {
                fs_uuid: d.fs_uuid,
                mount_point: PathBuf::from(d.mount_point),
                label: d.label,
            })
            .collect(),
    )
}

/// Detects removable drive metadata for a local path by matching the deepest mounted UDisks2
/// removable drive covering `path`. Returns `None` when UDisks2 is unavailable on the bus so
/// callers can distinguish absence from a definitively non-removable path.
pub(crate) fn detect_removable_metadata_for_path(
    path: &Path,
    cfg: &MonitorBusConfig,
) -> Option<DetectedRemovableMetadata> {
    let drives = list_removable_drives_optional(cfg)?;
    Some(detect_removable_metadata_from_drives(path, &drives))
}

fn canonical_mounted_drives(drives: &[MountedRemovableDrive]) -> Vec<MountedRemovableDrive> {
    drives
        .iter()
        .map(|d| MountedRemovableDrive {
            mount_point: canonicalize_local_path(&d.mount_point),
            ..d.clone()
        })
        .collect()
}

fn detect_removable_metadata_from_drives(
    path: &Path,
    drives: &[MountedRemovableDrive],
) -> DetectedRemovableMetadata {
    let canonical_path = canonicalize_local_path(path);
    let canonical_drives = canonical_mounted_drives(drives);
    let Some(matched) = deepest_matching_drive(&canonical_path, &canonical_drives) else {
        return DetectedRemovableMetadata::default();
    };
    let rel = strip_mount_relative_path(&canonical_path, &matched.mount_point);
    DetectedRemovableMetadata {
        is_removable: true,
        fs_uuid: (!matched.fs_uuid.trim().is_empty()).then(|| matched.fs_uuid.trim().to_string()),
        drive_label: (!matched.label.trim().is_empty()).then(|| matched.label.trim().to_string()),
        mount_relative_path: rel,
    }
}

/// Whether a local destination without `fs_uuid` (`RemovableMountResolution::NotTrackedByUuid`) is
/// definitively an unmounted removable drive rather than a mounted internal/network filesystem:
/// - Persisted `dest.is_removable == true`: UDisks2 `mounted_drives` is authoritative when
///   available (no covering removable drive means disconnected); when UDisks2 is absent, fails
///   closed unless `/proc/self/mountinfo` shows a dedicated non-tmpfs mount covering the path.
/// - Legacy `/media` / `/run/media/<user>` path with `dest.is_removable == false`: canonicalize
///   first (so symlinks escaping to internal storage pass through) and mark disconnected when no
///   UDisks2 removable drive covers it and `/proc/self/mountinfo` resolves the path outside
///   `/media/<label>` / `/run/media/<user>/<label>` (e.g. `/` or `/run` `tmpfs`).
fn is_unmounted_untracked_removable(
    dest: &Destination,
    path: &Path,
    mounted_drives: Option<&[MountedRemovableDrive]>,
    mount_inspector: &dyn MountInspector,
) -> bool {
    let canonical_path = canonicalize_local_path(path);
    if let Some(drives) = mounted_drives {
        let canonical_drives = canonical_mounted_drives(drives);
        if deepest_matching_drive(&canonical_path, &canonical_drives).is_some() {
            return false;
        }
        if dest.is_removable {
            return true;
        }
    } else if dest.is_removable && !is_legacy_removable_mount_path(&canonical_path) {
        return !is_path_on_dedicated_mount(
            &canonical_path,
            current_home_dir().as_deref(),
            mount_inspector,
        )
        .unwrap_or(false);
    }
    if !is_legacy_removable_mount_path(&canonical_path) {
        return false;
    }
    let Some(mount_point) = resolved_mount_point(&canonical_path, mount_inspector) else {
        return dest.is_removable;
    };
    !is_legacy_removable_mount_path(&mount_point)
}

/// Probes a single local destination against optional UDisks2 drive snapshots and mountinfo.
pub(crate) fn probe_local_destination(
    dest: &Destination,
    mounted_drives: Option<&[MountedRemovableDrive]>,
    mount_inspector: &dyn MountInspector,
    now_unix: i64,
) -> LocalDestinationProbe {
    let is_removable = dest.is_removable_or_legacy_media();
    let resolution = resolve_removable_destination_mount(dest, mounted_drives, mount_inspector);
    match resolution {
        RemovableMountResolution::Matched {
            effective_path,
            label,
            shifted,
            ..
        } => {
            let mut probe_dest = dest.clone();
            probe_dest.kind = DestinationKind::Local {
                path: effective_path.clone(),
            };
            let res = preflight_check_destination(&probe_dest, DEFAULT_CONNECT_TIMEOUT);
            let reachable = res.is_ok();
            let refreshed_label = (!label.trim().is_empty()).then(|| label.trim().to_string());
            LocalDestinationProbe {
                availability: DestinationAvailabilityDto::from_probe(&dest.id, &res, now_unix),
                is_removable,
                connected: reachable,
                uuid_mismatch: None,
                shifted_path: (reachable && shifted).then_some(effective_path),
                refreshed_label,
            }
        }
        RemovableMountResolution::Unplugged => LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: dest.id.as_str().to_string(),
                reachable: false,
                detail: Some("removable drive not connected".to_string()),
                checked_at_unix: now_unix,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: None,
            shifted_path: None,
            refreshed_label: None,
        },
        RemovableMountResolution::UuidMismatch {
            found_uuid,
            found_label,
            mount_point,
        } => LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: dest.id.as_str().to_string(),
                reachable: false,
                detail: Some(format!(
                    "different drive mounted at {} (found UUID {found_uuid})",
                    mount_point.display()
                )),
                checked_at_unix: now_unix,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: Some((found_uuid, found_label)),
            shifted_path: None,
            refreshed_label: None,
        },
        RemovableMountResolution::NotTrackedByUuid => {
            if let DestinationKind::Local { path } = &dest.kind
                && is_unmounted_untracked_removable(dest, path, mounted_drives, mount_inspector)
            {
                return LocalDestinationProbe {
                    availability: DestinationAvailabilityDto {
                        destination_id: dest.id.as_str().to_string(),
                        reachable: false,
                        detail: Some("removable drive not connected".to_string()),
                        checked_at_unix: now_unix,
                    },
                    is_removable: true,
                    connected: false,
                    uuid_mismatch: None,
                    shifted_path: None,
                    refreshed_label: None,
                };
            }
            let res = preflight_check_destination(dest, DEFAULT_CONNECT_TIMEOUT);
            let reachable = res.is_ok();
            LocalDestinationProbe {
                availability: DestinationAvailabilityDto::from_probe(&dest.id, &res, now_unix),
                is_removable,
                connected: reachable,
                uuid_mismatch: None,
                shifted_path: None,
                refreshed_label: None,
            }
        }
    }
}

/// Best-effort read-only open directory handle held across a run on a removable local destination
/// so accidental unmounting is blocked while the run is active.
pub(crate) struct RemovableDirGuard {
    _file: Option<std::fs::File>,
}

impl RemovableDirGuard {
    /// Opens a read-only handle on `dest`'s local path when `dest` is removable; returns an empty
    /// guard for non-removable or remote destinations, or if opening fails.
    pub(crate) fn open(dest: &Destination) -> Self {
        if !dest.is_removable_or_legacy_media() {
            return Self { _file: None };
        }
        let DestinationKind::Local { path } = &dest.kind else {
            return Self { _file: None };
        };
        Self {
            _file: std::fs::File::open(path).ok(),
        }
    }
}

/// Returns whether UDisks2 currently reports `dest` as mounted on a removable drive.
pub(crate) fn is_destination_mounted_in_udisks2(
    dest: &Destination,
    cfg: &MonitorBusConfig,
) -> bool {
    let Some(drives) = list_removable_drives_optional(cfg) else {
        return false;
    };
    if let Some(uuid) = dest.fs_uuid.as_deref().filter(|u| !u.trim().is_empty()) {
        return drives.iter().any(|d| d.fs_uuid == uuid);
    }
    let DestinationKind::Local { path } = &dest.kind else {
        return false;
    };
    deepest_matching_drive(path, &drives).is_some()
}

/// Failure modes for [`eject_removable_destination`].
#[derive(Debug, Clone)]
pub(crate) enum EjectError {
    Busy(String),
    Unreachable(String),
    Failed(String),
}

fn map_udisks2_error(err: &zbus::Error) -> EjectError {
    let text = err.to_string();
    if text.contains("DeviceBusy") {
        EjectError::Busy(text)
    } else if text.contains("NotMounted") || text.contains("UnknownObject") {
        EjectError::Unreachable(text)
    } else {
        EjectError::Failed(text)
    }
}

async fn get_managed_objects(conn: &zbus::Connection) -> Result<ManagedObjects, EjectError> {
    let proxy = Proxy::new(
        conn,
        UDISKS2_DEST,
        UDISKS2_PATH,
        "org.freedesktop.DBus.ObjectManager",
    )
    .await
    .map_err(|e| EjectError::Failed(e.to_string()))?;
    proxy
        .call::<_, _, ManagedObjects>("GetManagedObjects", &())
        .await
        .map_err(|e| EjectError::Failed(e.to_string()))
}

async fn call_udisks2_empty_opts(
    conn: &zbus::Connection,
    path: &str,
    iface: &str,
    method: &str,
) -> Result<(), EjectError> {
    let proxy = Proxy::new(conn, UDISKS2_DEST, path, iface)
        .await
        .map_err(|e| map_udisks2_error(&e))?;
    let opts: HashMap<&str, Variant<'_>> = HashMap::new();
    proxy
        .call::<_, _, ()>(method, &(opts,))
        .await
        .map_err(|e| map_udisks2_error(&e))
}

/// Target filesystem and backing-drive metadata resolved from UDisks2 for [`eject_destination`].
#[derive(Debug, Clone, Default)]
pub(crate) struct EjectTargetInfo {
    pub(crate) fs_uuid: Option<String>,
    pub(crate) mount_points: Vec<PathBuf>,
    pub(crate) drive_fs_uuids: Vec<String>,
    pub(crate) drive_mount_points: Vec<PathBuf>,
}

fn all_mount_points(object: &ObjectInterfaces) -> Vec<PathBuf> {
    let Some(value) = prop(object, FILESYSTEM_IFACE, "MountPoints").cloned() else {
        return Vec::new();
    };
    Vec::<Vec<u8>>::try_from(value)
        .ok()
        .into_iter()
        .flatten()
        .map(bytes_to_string)
        .filter(|mp| !mp.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Inspects UDisks2 for `dest`'s target filesystem and any sibling partitions on the same
/// physical drive so `EjectDestination` can guard and update all sibling destinations atomically.
pub(crate) fn inspect_eject_target(
    dest: &Destination,
    cfg: &MonitorBusConfig,
) -> Option<EjectTargetInfo> {
    block_on(async move {
        let conn = connect_target_bus(cfg).await.ok()?;
        if !name_has_owner(&conn, UDISKS2_DEST).await {
            return None;
        }
        let objects = get_managed_objects(&conn).await.ok()?;
        let (_, block_obj) = find_eject_target(&objects, dest).ok()?;
        let fs_uuid = {
            let u = prop_str(block_obj, BLOCK_IFACE, "IdUUID");
            (!u.is_empty()).then_some(u)
        };
        let mount_points = all_mount_points(block_obj);
        let drive_path = drive_path_of(&objects, block_obj);
        let mut drive_fs_uuids = Vec::new();
        let mut drive_mount_points = Vec::new();
        if let Some(ref dp) = drive_path {
            for obj in objects.values() {
                if prop_bool(obj, BLOCK_IFACE, "HintIgnore") {
                    continue;
                }
                if drive_path_of(&objects, obj).as_deref() != Some(dp.as_str()) {
                    continue;
                }
                let u = prop_str(obj, BLOCK_IFACE, "IdUUID");
                if !u.is_empty() && !drive_fs_uuids.contains(&u) {
                    drive_fs_uuids.push(u);
                }
                for mp in all_mount_points(obj) {
                    if !drive_mount_points.contains(&mp) {
                        drive_mount_points.push(mp);
                    }
                }
            }
        }
        Some(EjectTargetInfo {
            fs_uuid,
            mount_points,
            drive_fs_uuids,
            drive_mount_points,
        })
    })
}

/// Outcome of [`eject_removable_destination`], recording whether `Filesystem.Unmount`
/// succeeded even if a later `Lock` or `PowerOff`/`Eject` step failed.
pub(crate) struct EjectAttempt {
    pub(crate) unmounted: bool,
    pub(crate) result: Result<EjectOutcome, EjectError>,
}

fn find_eject_target<'a>(
    objects: &'a ManagedObjects,
    dest: &Destination,
) -> Result<(&'a OwnedObjectPath, &'a ObjectInterfaces), EjectError> {
    if let Some(uuid) = dest.fs_uuid.as_deref().filter(|u| !u.trim().is_empty()) {
        let matching: Vec<_> = objects
            .iter()
            .filter(|(_, obj)| {
                !prop_bool(obj, BLOCK_IFACE, "HintIgnore")
                    && prop_str(obj, BLOCK_IFACE, "IdUUID") == uuid
                    && drive_of(objects, obj).is_some_and(is_removable)
            })
            .collect();
        if matching.is_empty() {
            return Err(EjectError::Unreachable(
                "removable drive is not connected".to_string(),
            ));
        }
        let mounted = matching
            .into_iter()
            .find(|(_, obj)| first_mount_point(obj).is_some());
        return mounted
            .ok_or_else(|| EjectError::Unreachable("removable drive is not mounted".to_string()));
    }

    let DestinationKind::Local { path: dest_path } = &dest.kind else {
        return Err(EjectError::Unreachable(
            "removable drive is not mounted".to_string(),
        ));
    };
    let mut best: Option<(usize, &'a OwnedObjectPath, &'a ObjectInterfaces)> = None;
    for (obj_path, obj) in objects {
        if prop_bool(obj, BLOCK_IFACE, "HintIgnore") {
            continue;
        }
        let Some(mp) = first_mount_point(obj) else {
            continue;
        };
        if !drive_of(objects, obj).is_some_and(is_removable) {
            continue;
        }
        if strip_mount_relative_path(dest_path, Path::new(&mp)).is_some() {
            let depth = Path::new(&mp).components().count();
            if best.is_none_or(|(best_depth, _, _)| depth > best_depth) {
                best = Some((depth, obj_path, obj));
            }
        }
    }
    best.map(|(_, p, o)| (p, o))
        .ok_or_else(|| EjectError::Unreachable("removable drive is not mounted".to_string()))
}

fn has_other_mounted_or_unlocked_volumes(
    objects: &ManagedObjects,
    drive_path: &str,
    unmounted_block_path: &str,
) -> bool {
    objects.iter().any(|(path, obj)| {
        if path.as_str() == unmounted_block_path {
            return false;
        }
        if drive_path_of(objects, obj).as_deref() != Some(drive_path) {
            return false;
        }
        first_mount_point(obj).is_some()
            || prop_path(obj, ENCRYPTED_IFACE, "CleartextDevice").is_some()
    })
}

async fn power_off_or_eject_drive(
    conn: &zbus::Connection,
    objects: &ManagedObjects,
    drive_path: &str,
) -> Result<(), EjectError> {
    let Ok(owned_drive_path) = OwnedObjectPath::try_from(drive_path) else {
        return Ok(());
    };
    let Some(drive_obj) = objects.get(&owned_drive_path) else {
        return Ok(());
    };
    if prop_bool(drive_obj, DRIVE_IFACE, "CanPowerOff") {
        call_udisks2_empty_opts(conn, drive_path, DRIVE_IFACE, "PowerOff").await?;
    } else if prop_bool(drive_obj, DRIVE_IFACE, "Ejectable") {
        call_udisks2_empty_opts(conn, drive_path, DRIVE_IFACE, "Eject").await?;
    }
    Ok(())
}

fn crypto_backing_chain(objects: &ManagedObjects, block: &ObjectInterfaces) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current = block;
    for _ in 0..8 {
        let Some(backing) = prop_path(current, BLOCK_IFACE, "CryptoBackingDevice") else {
            break;
        };
        chain.push(backing.clone());
        let Some(next) = OwnedObjectPath::try_from(backing)
            .ok()
            .and_then(|p| objects.get(&p))
        else {
            break;
        };
        current = next;
    }
    chain
}

/// Safely unmounts `dest` via UDisks2 (never passing `force: true`), locks any LUKS backing
/// container(s), and powers off or ejects the physical drive when no other partition on it remains
/// mounted or unlocked.
pub(crate) fn eject_removable_destination(
    dest: &Destination,
    cfg: &MonitorBusConfig,
) -> EjectAttempt {
    block_on(async move {
        let conn = match connect_target_bus(cfg).await {
            Ok(c) => c,
            Err(e) => {
                return EjectAttempt {
                    unmounted: false,
                    result: Err(EjectError::Unreachable(e.to_string())),
                };
            }
        };
        if !name_has_owner(&conn, UDISKS2_DEST).await {
            return EjectAttempt {
                unmounted: false,
                result: Err(EjectError::Unreachable(
                    "UDisks2 service is not available".to_string(),
                )),
            };
        }

        let objects = match get_managed_objects(&conn).await {
            Ok(o) => o,
            Err(e) => {
                return EjectAttempt {
                    unmounted: false,
                    result: Err(e),
                };
            }
        };
        let (block_path_ref, block_obj) = match find_eject_target(&objects, dest) {
            Ok(t) => t,
            Err(e) => {
                return EjectAttempt {
                    unmounted: false,
                    result: Err(e),
                };
            }
        };
        let block_path = block_path_ref.as_str().to_string();
        let drive_path = drive_path_of(&objects, block_obj);
        let backing_chain = crypto_backing_chain(&objects, block_obj);

        if let Err(e) =
            call_udisks2_empty_opts(&conn, &block_path, FILESYSTEM_IFACE, "Unmount").await
        {
            return EjectAttempt {
                unmounted: false,
                result: Err(e),
            };
        }

        let post_unmount = async {
            for backing_path in backing_chain {
                call_udisks2_empty_opts(&conn, &backing_path, ENCRYPTED_IFACE, "Lock").await?;
            }
            let Some(drive_path) = drive_path else {
                return Ok(EjectOutcome::Ejected);
            };
            let fresh_objects = get_managed_objects(&conn).await?;
            if has_other_mounted_or_unlocked_volumes(&fresh_objects, &drive_path, &block_path) {
                return Ok(EjectOutcome::UnmountedOtherVolumesMounted);
            }
            power_off_or_eject_drive(&conn, &fresh_objects, &drive_path).await?;
            Ok(EjectOutcome::Ejected)
        }
        .await;

        EjectAttempt {
            unmounted: true,
            result: post_unmount,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::mount::{FakeMountInspector, FakeMountState};
    use std::os::unix::fs::symlink;

    /// AC-M9-706-1: `detect_removable_metadata_from_drives` resolves symlinks so a symlink onto a
    /// mounted USB drive detects removable metadata and a symlink on a USB drive escaping to
    /// internal storage is not falsely marked removable.
    #[test]
    fn ac_m9_706_1_detect_removable_metadata_resolves_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let usb_mount = dir.path().join("media/UsbDrive");
        let internal_dir = dir.path().join("internal-ssd");
        std::fs::create_dir_all(usb_mount.join("repo")).expect("mkdir usb repo");
        std::fs::create_dir_all(&internal_dir).expect("mkdir internal");

        let link_to_usb = dir.path().join("usb-link");
        symlink(&usb_mount, &link_to_usb).expect("symlink to usb");
        let escape_link = usb_mount.join("escape");
        symlink(&internal_dir, &escape_link).expect("symlink to internal");

        let drives = vec![MountedRemovableDrive {
            fs_uuid: "uuid-symlink-test".to_string(),
            label: "UsbDrive".to_string(),
            mount_point: usb_mount,
        }];

        let via_symlink = detect_removable_metadata_from_drives(&link_to_usb.join("repo"), &drives);
        assert!(
            via_symlink.is_removable,
            "symlink onto USB must be removable"
        );
        assert_eq!(via_symlink.fs_uuid.as_deref(), Some("uuid-symlink-test"));
        assert_eq!(
            via_symlink.mount_relative_path.as_deref(),
            Some(Path::new("repo"))
        );

        let escaped =
            detect_removable_metadata_from_drives(&escape_link.join("internal-repo"), &drives);
        assert!(
            !escaped.is_removable,
            "symlink escaping USB to internal storage must not be marked removable"
        );
        assert_eq!(escaped.fs_uuid, None);
        assert_eq!(escaped.mount_relative_path, None);
    }

    /// AC-M9-707-3: a removable destination without `fs_uuid` whose mountpoint directory still
    /// exists on disk stays disconnected when UDisks2 reports no mounted removable drive covering
    /// its path.
    #[test]
    fn ac_m9_707_3_probe_local_destination_unmounted_without_uuid_stays_disconnected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mount_dir = dir.path().join("media/NoUuidUsb");
        std::fs::create_dir_all(&mount_dir).expect("mkdir empty mountpoint");

        let mut dest = Destination::new("NoUuid", DestinationKind::Local { path: mount_dir })
            .expect("destination");
        dest.is_removable = true;
        dest.fs_uuid = None;

        let inspector = FakeMountInspector::default();
        let probe = probe_local_destination(&dest, Some(&[]), &inspector, 1_700_000_000);
        assert!(
            !probe.connected && !probe.availability.reachable,
            "unmounted removable destination without fs_uuid must remain disconnected: {probe:?}"
        );
    }

    /// AC-M9-706-1: a non-removable internal disk or network share mounted under `/media/...`
    /// (`dest.is_removable == false, fs_uuid == None`) is not falsely marked
    /// `"removable drive not connected"` when UDisks2 lists no removable drives, while an
    /// unmounted legacy `/media/...` path residing on `/` is marked disconnected.
    #[test]
    fn ac_m9_706_1_probe_local_destination_keeps_non_removable_media_mounts_reachable() {
        let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
35 20 259:3 / /media/alice/InternalSSD rw,relatime - ext4 /dev/nvme0n1p3 rw\n";
        let inspector = FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo.to_string(),
            ..Default::default()
        });

        let internal_ssd = Destination::new(
            "InternalSSD",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/InternalSSD/repo"),
            },
        )
        .expect("destination");
        assert!(!internal_ssd.is_removable);
        let probe_mounted =
            probe_local_destination(&internal_ssd, Some(&[]), &inspector, 1_700_000_000);
        assert_ne!(
            probe_mounted.availability.detail.as_deref(),
            Some("removable drive not connected"),
            "mounted internal disk under /media must not be treated as unplugged USB: {probe_mounted:?}"
        );

        let unmounted_legacy = Destination::new(
            "LegacyUnmounted",
            DestinationKind::Local {
                path: PathBuf::from("/media/alice/UnmountedUsb/repo"),
            },
        )
        .expect("destination");
        let probe_unmounted =
            probe_local_destination(&unmounted_legacy, Some(&[]), &inspector, 1_700_000_000);
        assert_eq!(
            probe_unmounted.availability.detail.as_deref(),
            Some("removable drive not connected"),
            "unmounted legacy /media path on root fs must report disconnected: {probe_unmounted:?}"
        );
    }

    /// AC-M9-706-1: legacy `/run/media/<user>/<label>` with `/run` mounted as `tmpfs` (standard
    /// Linux mountinfo) must report disconnected when no drive is mounted at `/run/media/...`,
    /// and both legacy `/media`/`/run/media` and UUID-less `is_removable = true` destinations must
    /// fail closed even when UDisks2 is absent (`mounted_drives = None`).
    #[test]
    fn ac_m9_706_1_unmounted_run_media_on_tmpfs_and_udisks_absent_fail_closed() {
        let mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
25 20 0:23 / /run rw,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw,mode=755\n\
35 25 8:17 / /run/media/alice/MountedUsb rw,relatime - ext4 /dev/sdb1 rw\n";
        let inspector = FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo.to_string(),
            ..Default::default()
        });

        let unmounted_run_media = Destination::new(
            "RunMediaUnmounted",
            DestinationKind::Local {
                path: PathBuf::from("/run/media/alice/UnmountedUsb/repo"),
            },
        )
        .expect("dest");
        assert!(!unmounted_run_media.is_removable);
        let probe_with_udisks =
            probe_local_destination(&unmounted_run_media, Some(&[]), &inspector, 1_700_000_000);
        assert_eq!(
            probe_with_udisks.availability.detail.as_deref(),
            Some("removable drive not connected"),
            "unmounted /run/media path on /run tmpfs must report disconnected with UDisks2 empty"
        );
        let probe_no_udisks =
            probe_local_destination(&unmounted_run_media, None, &inspector, 1_700_000_000);
        assert_eq!(
            probe_no_udisks.availability.detail.as_deref(),
            Some("removable drive not connected"),
            "unmounted /run/media path on /run tmpfs must fail closed when UDisks2 is unavailable"
        );

        let mounted_run_media = Destination::new(
            "RunMediaMounted",
            DestinationKind::Local {
                path: PathBuf::from("/run/media/alice/MountedUsb/repo"),
            },
        )
        .expect("dest");
        let probe_mounted =
            probe_local_destination(&mounted_run_media, None, &inspector, 1_700_000_000);
        assert_ne!(
            probe_mounted.availability.detail.as_deref(),
            Some("removable drive not connected"),
            "mounted volume at /run/media/alice/MountedUsb must not be marked disconnected"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let empty_dir = dir.path().join("empty-usb");
        std::fs::create_dir_all(&empty_dir).expect("mkdir");
        let mut uuidless_removable =
            Destination::new("NoUuid", DestinationKind::Local { path: empty_dir }).expect("dest");
        uuidless_removable.is_removable = true;
        let probe_uuidless =
            probe_local_destination(&uuidless_removable, None, &inspector, 1_700_000_000);
        assert!(
            !probe_uuidless.connected,
            "UUID-less is_removable=true on root fs must report disconnected when UDisks2 is unavailable"
        );
        assert!(
            !probe_uuidless.availability.reachable,
            "UUID-less is_removable=true on root fs must report unreachable when UDisks2 is unavailable"
        );

        // Separate /home partition must also fail closed when UDisks2 is unavailable.
        let home_mountinfo = "\
20 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
21 20 259:3 / /home rw,relatime - ext4 /dev/nvme0n1p3 rw\n";
        let home_inspector = FakeMountInspector::new(FakeMountState {
            mountinfo: home_mountinfo.to_string(),
            ..Default::default()
        });
        assert_eq!(
            is_path_on_dedicated_mount(
                Path::new("/home/alice/usb/repo"),
                Some(Path::new("/home/alice")),
                &home_inspector
            ),
            Some(false),
            "separate /home partition must not count as a dedicated removable mount"
        );
    }
}
