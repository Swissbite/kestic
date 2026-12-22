// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Mounted removable drives from UDisks2 (`ListRemovableDrives`) and removable destination
//! identity / mountpoint probing.

use crate::dbus_api::{DestinationAvailabilityDto, RemovableDriveDto};
use crate::monitors::{MonitorBusConfig, connect_target_bus, name_has_owner};
use kestic_core::destination::{DEFAULT_CONNECT_TIMEOUT, preflight_check_destination};
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::mount::MountInspector;
use kestic_core::removable::{
    MountedRemovableDrive, RemovableMountResolution, deepest_matching_drive,
    resolve_removable_destination_mount, strip_mount_relative_path,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, block_on};

const UDISKS2_DEST: &str = "org.freedesktop.UDisks2";
const UDISKS2_PATH: &str = "/org/freedesktop/UDisks2";
const BLOCK_IFACE: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM_IFACE: &str = "org.freedesktop.UDisks2.Filesystem";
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

/// The drive object a block device belongs to; an unlocked encrypted device takes the drive of
/// the device it is backed by.
fn drive_of<'a>(
    objects: &'a ManagedObjects,
    block: &ObjectInterfaces,
) -> Option<&'a ObjectInterfaces> {
    let drive_path = prop_path(block, BLOCK_IFACE, "Drive").or_else(|| {
        let backing = prop_path(block, BLOCK_IFACE, "CryptoBackingDevice")?;
        let backing_obj = objects.get(&OwnedObjectPath::try_from(backing).ok()?)?;
        prop_path(backing_obj, BLOCK_IFACE, "Drive")
    })?;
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

fn detect_removable_metadata_from_drives(
    path: &Path,
    drives: &[MountedRemovableDrive],
) -> DetectedRemovableMetadata {
    let Some(matched) = deepest_matching_drive(path, drives) else {
        return DetectedRemovableMetadata::default();
    };
    let rel = strip_mount_relative_path(path, &matched.mount_point);
    DetectedRemovableMetadata {
        is_removable: true,
        fs_uuid: (!matched.fs_uuid.trim().is_empty()).then(|| matched.fs_uuid.trim().to_string()),
        drive_label: (!matched.label.trim().is_empty()).then(|| matched.label.trim().to_string()),
        mount_relative_path: rel,
    }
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
