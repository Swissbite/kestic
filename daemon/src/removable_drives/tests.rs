// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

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
