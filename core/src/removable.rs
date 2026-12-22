// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Removable/USB destination helpers: legacy mount-path heuristic, mountpoint resolution
//! (including shifted mountpoints and UUID-mismatch detection), unplugged reminder timing, and
//! `OnConnect` cooldown calculation.

use crate::model::{Destination, DestinationKind, ModelError, Schedule};
use crate::mount::{
    MountInspector, normalize_lexical_path, parse_mountinfo, resolve_mount_for_path,
};
use std::ops::RangeInclusive;
use std::path::{Component, Path, PathBuf};
use time::OffsetDateTime;

/// Default unplugged duration (days) before showing a calm reminder notification.
pub const DEFAULT_UNPLUGGED_REMINDER_DAYS: u32 = 14;

/// Minimum interval (days) between repeated unplugged reminder notifications.
pub const UNPLUGGED_REMINDER_REPEAT_DAYS: u32 = 7;

/// Allowed per-backup override range for unplugged reminder thresholds, in days.
pub const UNPLUGGED_REMINDER_DAYS_RANGE: RangeInclusive<u32> = 1..=365;

/// Mounted removable filesystem snapshot reported by UDisks2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedRemovableDrive {
    pub fs_uuid: String,
    pub mount_point: PathBuf,
    pub label: String,
}

/// Resolution outcome for a removable destination with a recorded filesystem UUID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemovableMountResolution {
    /// Destination is not local or has no recorded `fs_uuid`.
    NotTrackedByUuid,
    /// Drive with the expected `fs_uuid` is currently mounted.
    Matched {
        effective_path: PathBuf,
        mount_point: PathBuf,
        label: String,
        shifted: bool,
    },
    /// Drive with the expected `fs_uuid` is not mounted.
    Unplugged,
    /// Another filesystem (different `fs_uuid`) is mounted at the destination's path.
    UuidMismatch {
        found_uuid: String,
        found_label: String,
        mount_point: PathBuf,
    },
}

/// Tightened legacy path heuristic for removable drives when `is_removable` metadata is absent:
/// accepts `/media/<label>[/...]` (`>= 3` components) and `/run/media/<user>/<label>[/...]`
/// (`>= 5` components), rejecting bare `/media`, `/run/media`, and `/run/media/<user>`.
pub fn is_legacy_removable_mount_path(path: &Path) -> bool {
    let norm = normalize_lexical_path(path);
    let comps: Vec<Component<'_>> = norm.components().collect();
    if comps.len() >= 5
        && comps[0] == Component::RootDir
        && matches!(comps[1], Component::Normal(s) if s == "run")
        && matches!(comps[2], Component::Normal(s) if s == "media")
        && matches!(comps[3], Component::Normal(_))
        && matches!(comps[4], Component::Normal(_))
    {
        return true;
    }
    comps.len() >= 3
        && comps[0] == Component::RootDir
        && matches!(comps[1], Component::Normal(s) if s == "media")
        && matches!(comps[2], Component::Normal(_))
}

/// Whole days since `last_connected_at` while a removable destination is disconnected.
pub fn unplugged_days(
    is_removable: bool,
    reachable: bool,
    last_connected_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Option<u32> {
    if !is_removable || reachable {
        return None;
    }
    let days = (now - last_connected_at?).whole_days();
    u32::try_from(days).ok()
}

/// Effective unplugged reminder threshold in days (`>= 1`), defaulting to
/// [`DEFAULT_UNPLUGGED_REMINDER_DAYS`].
pub fn effective_unplugged_reminder_days(backup_override: Option<u32>) -> u32 {
    backup_override
        .unwrap_or(DEFAULT_UNPLUGGED_REMINDER_DAYS)
        .max(1)
}

/// Returns `Some(unplugged_days)` once a non-manual, unpaused backup targeting a disconnected
/// removable destination reaches `threshold_days`.
pub fn unplugged_reminder_due(
    schedule: &Schedule,
    is_paused: bool,
    is_removable: bool,
    reachable: bool,
    last_connected_at: Option<OffsetDateTime>,
    threshold_days: u32,
    now: OffsetDateTime,
) -> Option<u32> {
    if is_paused || matches!(schedule, Schedule::ManualOnly) {
        return None;
    }
    let days = unplugged_days(is_removable, reachable, last_connected_at, now)?;
    (days >= threshold_days.max(1)).then_some(days)
}

/// Whether another unplugged reminder notification may be sent at `now` (at most once per
/// [`UNPLUGGED_REMINDER_REPEAT_DAYS`]).
pub fn should_send_unplugged_reminder(
    last_reminded_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    match last_reminded_at {
        None => true,
        Some(prev) => (now - prev).whole_days() >= i64::from(UNPLUGGED_REMINDER_REPEAT_DAYS),
    }
}

/// Whether the `OnConnect` minimum interval since `last_success_at` has elapsed at `now`.
pub fn on_connect_cooldown_elapsed(
    schedule: &Schedule,
    last_success_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    let Schedule::OnConnect { min_interval_hours } = schedule else {
        return false;
    };
    let Some(last) = last_success_at else {
        return true;
    };
    let min_secs = i64::from(*min_interval_hours).saturating_mul(3600);
    (now - last).whole_seconds() >= min_secs
}

/// Remaining cooldown seconds (`> 0`) for an `OnConnect` schedule, or `None` once elapsed or for
/// other schedules.
pub fn on_connect_cooldown_remaining_secs(
    schedule: &Schedule,
    last_success_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Option<i64> {
    let Schedule::OnConnect { min_interval_hours } = schedule else {
        return None;
    };
    let last = last_success_at?;
    let min_secs = i64::from(*min_interval_hours).saturating_mul(3600);
    let elapsed = (now - last).whole_seconds();
    (elapsed < min_secs).then_some(min_secs - elapsed)
}

/// Strips `mount_point` from `dest_path` component-wise and returns the relative subpath (empty
/// when `dest_path` is the mount root).
pub fn strip_mount_relative_path(dest_path: &Path, mount_point: &Path) -> Option<PathBuf> {
    let norm_dest = normalize_lexical_path(dest_path);
    let norm_mp = normalize_lexical_path(mount_point);
    if let Ok(rel) = norm_dest.strip_prefix(&norm_mp) {
        return Some(rel.to_path_buf());
    }
    if let (Ok(cdest), Ok(cmp)) = (
        std::fs::canonicalize(dest_path),
        std::fs::canonicalize(mount_point),
    ) && let Ok(rel) = cdest.strip_prefix(&cmp)
    {
        return Some(rel.to_path_buf());
    }
    None
}

fn check_mountinfo_uuid(
    dest_path: &Path,
    mount_relative_path: Option<&Path>,
    expected_uuid: &str,
    inspector: &dyn MountInspector,
) -> Option<RemovableMountResolution> {
    let raw = inspector.read_mountinfo().ok()?;
    let entries = parse_mountinfo(&raw);
    if entries.is_empty() {
        return None;
    }
    let root_mount = resolve_mount_for_path(Path::new("/"), &entries);
    let home = crate::mount::current_home_dir();
    let home_mount = home
        .as_deref()
        .and_then(|h| resolve_mount_for_path(h, &entries));

    // Look for a matching UUID anywhere in mountinfo first (handles shifted mountpoints too).
    for entry in &entries {
        let on_root_or_home = root_mount.is_some_and(|r| r.mount_point == entry.mount_point)
            || home_mount.is_some_and(|h| h.mount_point == entry.mount_point);
        if on_root_or_home {
            continue;
        }
        if let Some((uuid, label)) =
            inspector.fs_uuid_for_device(&entry.mount_source, &entry.major_minor)
            && uuid == expected_uuid
        {
            let effective_path = match mount_relative_path {
                Some(rel) => join_mount_path(&entry.mount_point, rel),
                None => {
                    if strip_mount_relative_path(dest_path, &entry.mount_point).is_some() {
                        dest_path.to_path_buf()
                    } else {
                        entry.mount_point.clone()
                    }
                }
            };
            let shifted =
                normalize_lexical_path(&effective_path) != normalize_lexical_path(dest_path);
            return Some(RemovableMountResolution::Matched {
                effective_path,
                mount_point: entry.mount_point.clone(),
                label: label.unwrap_or_default(),
                shifted,
            });
        }
    }

    // Check if another device with a different UUID is mounted at `dest_path`.
    let at_path = resolve_mount_for_path(dest_path, &entries)?;
    let on_root_or_home = root_mount.is_some_and(|r| r.mount_point == at_path.mount_point)
        || home_mount.is_some_and(|h| h.mount_point == at_path.mount_point);
    if on_root_or_home {
        return None;
    }
    let (found_uuid, found_label) =
        inspector.fs_uuid_for_device(&at_path.mount_source, &at_path.major_minor)?;
    (found_uuid != expected_uuid).then(|| RemovableMountResolution::UuidMismatch {
        found_uuid,
        found_label: found_label.unwrap_or_default(),
        mount_point: at_path.mount_point.clone(),
    })
}

fn join_mount_path(mount_point: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        mount_point.to_path_buf()
    } else {
        mount_point.join(relative)
    }
}

/// Finds the deepest matching drive whose `mount_point` is a component-wise prefix of `path`.
pub fn deepest_matching_drive<'a>(
    path: &Path,
    drives: &'a [MountedRemovableDrive],
) -> Option<&'a MountedRemovableDrive> {
    let norm_path = normalize_lexical_path(path);
    drives
        .iter()
        .filter(|d| strip_mount_relative_path(&norm_path, &d.mount_point).is_some())
        .max_by_key(|d| normalize_lexical_path(&d.mount_point).components().count())
}

/// Resolves a removable destination's mountpoint against UDisks2 drives (when available) and
/// `/proc/self/mountinfo` fallback, detecting shifted mountpoints and UUID mismatches.
pub fn resolve_removable_destination_mount(
    dest: &Destination,
    mounted_drives: Option<&[MountedRemovableDrive]>,
    mount_inspector: &dyn MountInspector,
) -> RemovableMountResolution {
    let DestinationKind::Local { path } = &dest.kind else {
        return RemovableMountResolution::NotTrackedByUuid;
    };
    let Some(expected_uuid) = dest.fs_uuid.as_deref() else {
        return RemovableMountResolution::NotTrackedByUuid;
    };

    if let Some(drives) = mounted_drives {
        if let Some(matched) = drives.iter().find(|d| d.fs_uuid == expected_uuid) {
            let effective_path = match dest.mount_relative_path.as_deref() {
                Some(rel) => join_mount_path(&matched.mount_point, rel),
                None => {
                    if strip_mount_relative_path(path, &matched.mount_point).is_some() {
                        path.clone()
                    } else {
                        matched.mount_point.clone()
                    }
                }
            };
            let shifted = normalize_lexical_path(&effective_path) != normalize_lexical_path(path);
            return RemovableMountResolution::Matched {
                effective_path,
                mount_point: matched.mount_point.clone(),
                label: matched.label.clone(),
                shifted,
            };
        }
        if let Some(other) = deepest_matching_drive(path, drives) {
            return RemovableMountResolution::UuidMismatch {
                found_uuid: other.fs_uuid.clone(),
                found_label: other.label.clone(),
                mount_point: other.mount_point.clone(),
            };
        }
        if let Some(mi) = check_mountinfo_uuid(
            path,
            dest.mount_relative_path.as_deref(),
            expected_uuid,
            mount_inspector,
        ) {
            return mi;
        }
        return RemovableMountResolution::Unplugged;
    }

    if let Some(mi) = check_mountinfo_uuid(
        path,
        dest.mount_relative_path.as_deref(),
        expected_uuid,
        mount_inspector,
    ) {
        return mi;
    }
    RemovableMountResolution::NotTrackedByUuid
}

/// Validates removable destination metadata invariants.
pub fn validate_removable_metadata(
    kind: &DestinationKind,
    is_removable: bool,
    fs_uuid: Option<&str>,
    drive_label: Option<&str>,
    mount_relative_path: Option<&Path>,
) -> Result<(), ModelError> {
    let has_meta =
        is_removable || fs_uuid.is_some() || drive_label.is_some() || mount_relative_path.is_some();
    if has_meta && !matches!(kind, DestinationKind::Local { .. }) {
        return Err(ModelError::InvalidDestination(
            "removable drive metadata is only valid for local destinations".to_string(),
        ));
    }
    if let Some(uuid) = fs_uuid
        && uuid.trim().is_empty()
    {
        return Err(ModelError::InvalidDestination(
            "fs_uuid must not be empty".to_string(),
        ));
    }
    if let Some(label) = drive_label
        && label.trim().is_empty()
    {
        return Err(ModelError::InvalidDestination(
            "drive_label must not be empty".to_string(),
        ));
    }
    if let Some(rel) = mount_relative_path
        && (rel.is_absolute() || rel.components().any(|c| matches!(c, Component::ParentDir)))
    {
        return Err(ModelError::InvalidDestination(
            "mount_relative_path must be relative without '..' components".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
