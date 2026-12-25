// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Mountpoint parsing (`/proc/self/mountinfo`), filesystem UUID lookup, and source drive
//! detection.

use crate::model::{Backup, Source, SourceIdentity, SourceKind};
use crate::sync::LockUnpoisoned;
use kestic_i18n::codes::SourceStatus;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Single parsed entry from `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MountEntry {
    pub(crate) mount_id: u64,
    pub(crate) parent_id: u64,
    pub(crate) major_minor: String,
    pub(crate) root: String,
    pub mount_point: PathBuf,
    pub(crate) fs_type: String,
    pub(crate) mount_source: String,
}

/// Abstracts OS mountinfo + block-device UUID inspection for deterministic tests.
pub trait MountInspector: Send + Sync {
    /// Returns raw `/proc/self/mountinfo` contents.
    fn read_mountinfo(&self) -> std::io::Result<String>;

    /// Resolves `(fs_uuid, optional_label)` for a mounted block device (udev / `/dev/disk/by-uuid`).
    /// Returns `None` for non-block/virtual filesystems without UUID (e.g. `nfs4`, `sshfs`, `tmpfs`).
    fn fs_uuid_for_device(
        &self,
        mount_source: &str,
        major_minor: &str,
    ) -> Option<(String, Option<String>)>;

    /// Returns whether directory `path` is empty (returns `false` if non-empty or not a readable dir).
    fn is_empty_dir(&self, path: &Path) -> bool {
        dir_is_empty(path)
    }
}

/// Reads a mountinfo file; a mount point that is not UTF-8 does not make the whole file unreadable.
pub fn read_mountinfo_lossy(path: &Path) -> std::io::Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(path)?).into_owned())
}

/// Whether `path` is a readable directory without entries.
fn dir_is_empty(path: &Path) -> bool {
    path.is_dir() && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// Real Linux inspector using `/proc/self/mountinfo`, udev metadata, and `/dev/disk/by-uuid`
/// (without relying on mountinfo for FS-UUIDs or external subprocesses).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemMountInspector;

impl MountInspector for SystemMountInspector {
    fn read_mountinfo(&self) -> std::io::Result<String> {
        read_mountinfo_lossy(Path::new("/proc/self/mountinfo"))
    }

    fn fs_uuid_for_device(
        &self,
        mount_source: &str,
        major_minor: &str,
    ) -> Option<(String, Option<String>)> {
        // Non-block pseudo-devices always use major 0 in Linux (`0:xx`).
        if major_minor.starts_with("0:") {
            return None;
        }

        // 1. Fast, unprivileged udev database file (`/run/udev/data/b<major>:<minor>`).
        if let Some(res) = read_udev_fs_identity(major_minor) {
            return Some(res);
        }

        // 2. Canonicalized `/dev/disk/by-uuid` and `/dev/disk/by-label` symlinks.
        if let Some(res) = read_dev_disk_by_uuid(mount_source) {
            return Some(res);
        }

        None
    }
}

fn read_udev_fs_identity(major_minor: &str) -> Option<(String, Option<String>)> {
    let udev_path = PathBuf::from(format!("/run/udev/data/b{major_minor}"));
    let content = fs::read_to_string(udev_path).ok()?;
    let mut uuid = None;
    let mut label = None;
    for line in content.lines() {
        if let Some(val) = line.strip_prefix("E:ID_FS_UUID=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                uuid = Some(trimmed.to_string());
            }
        } else if let Some(val) = line.strip_prefix("E:ID_FS_LABEL=") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                label = Some(trimmed.to_string());
            }
        }
    }
    uuid.map(|u| (u, label))
}

fn find_symlink_for_device(dir: &Path, target: &Path) -> Option<String> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        if let Ok(resolved) = fs::canonicalize(entry.path())
            && resolved == target
        {
            return Some(entry.file_name().to_string_lossy().into_owned());
        }
    }
    None
}

fn read_dev_disk_by_uuid(mount_source: &str) -> Option<(String, Option<String>)> {
    if !mount_source.starts_with("/dev/") {
        return None;
    }
    let target = fs::canonicalize(mount_source).ok()?;
    let uuid = find_symlink_for_device(Path::new("/dev/disk/by-uuid"), &target)?;
    let label = find_symlink_for_device(Path::new("/dev/disk/by-label"), &target);
    Some((uuid, label))
}

/// Configurable thread-safe fake [`MountInspector`] for unit and D-Bus integration tests.
#[derive(Debug, Clone, Default)]
pub struct FakeMountState {
    pub mountinfo: String,
    /// Map of `mount_source` -> `(fs_uuid, optional_label)`.
    pub device_uuids: HashMap<String, (String, Option<String>)>,
    /// Optional overrides of empty-dir checks; when absent, falls back to filesystem `read_dir`.
    pub empty_dirs: HashMap<PathBuf, bool>,
}

/// Fake [`MountInspector`] backed by shared state (`Arc<Mutex<FakeMountState>>`).
#[derive(Debug, Clone, Default)]
pub struct FakeMountInspector {
    state: Arc<Mutex<FakeMountState>>,
}

impl FakeMountInspector {
    pub fn new(state: FakeMountState) -> Self {
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut FakeMountState),
    {
        let mut guard = self.state.lock_unpoisoned();
        f(&mut guard);
    }
}

impl MountInspector for FakeMountInspector {
    fn read_mountinfo(&self) -> std::io::Result<String> {
        let guard = self.state.lock_unpoisoned();
        Ok(guard.mountinfo.clone())
    }

    fn fs_uuid_for_device(
        &self,
        mount_source: &str,
        _major_minor: &str,
    ) -> Option<(String, Option<String>)> {
        let guard = self.state.lock_unpoisoned();
        guard.device_uuids.get(mount_source).cloned()
    }

    fn is_empty_dir(&self, path: &Path) -> bool {
        let guard = self.state.lock_unpoisoned();
        if let Some(&forced) = guard.empty_dirs.get(path) {
            return forced;
        }
        drop(guard);
        dir_is_empty(path)
    }
}

/// Unescapes Linux procfs octal escapes (`\040`, `\011`, `\012`, `\134`).
fn unescape_mountinfo_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let oct = &raw[i + 1..i + 4];
            if let Ok(val) = u8::from_str_radix(oct, 8) {
                out.push(val as char);
                i += 4;
                continue;
            }
        }
        let ch = raw[i..].chars().next().expect("valid utf8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Parses `/proc/self/mountinfo` contents into structured [`MountEntry`] rows.
pub(crate) fn parse_mountinfo(content: &str) -> Vec<MountEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let left_fields: Vec<&str> = left.split_whitespace().collect();
        let right_fields: Vec<&str> = right.split_whitespace().collect();
        if left_fields.len() < 6 || right_fields.len() < 2 {
            continue;
        }
        let Ok(mount_id) = left_fields[0].parse::<u64>() else {
            continue;
        };
        let Ok(parent_id) = left_fields[1].parse::<u64>() else {
            continue;
        };
        let major_minor = left_fields[2].to_string();
        let root = unescape_mountinfo_field(left_fields[3]);
        let mount_point = PathBuf::from(unescape_mountinfo_field(left_fields[4]));
        let fs_type = right_fields[0].to_string();
        let mount_source = unescape_mountinfo_field(right_fields[1]);

        entries.push(MountEntry {
            mount_id,
            parent_id,
            major_minor,
            root,
            mount_point,
            fs_type,
            mount_source,
        });
    }
    entries
}

/// Derived backup status of a mount point below the backup source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceMountState {
    #[default]
    BackedUp,
    OnlyThisFileSystem,
    Excluded,
}

/// A mount point below a backup's source and whether the backup includes it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SourceMount {
    pub mount_point: String,
    pub will_be_backed_up: bool,
    #[serde(default)]
    pub state: SourceMountState,
}

/// The mount points strictly below `source` in `mountinfo`, sorted, once each. With
/// `one_file_system` (`--one-file-system`) a mount point is skipped unless it is on the device of
/// `source` (a bind mount), as restic compares devices.
pub fn mounts_below_source(
    source: &Path,
    mountinfo: &str,
    one_file_system: bool,
) -> Vec<SourceMount> {
    // The kernel lists real paths, so a source behind a symlink is resolved first.
    let source = fs::canonicalize(source).unwrap_or_else(|_| normalize_lexical_path(source));
    let entries = parse_mountinfo(mountinfo);
    let mut skipped_ancestors: Vec<PathBuf> = Vec::new();
    mounts_below_entries(&source, &entries)
        .into_iter()
        .map(|point| {
            let blocked_by_ancestor = skipped_ancestors
                .iter()
                .any(|ancestor| point.starts_with(ancestor));
            let will_be_backed_up = !one_file_system
                || (!blocked_by_ancestor && same_device_with_mountinfo(&source, &point, &entries));
            if one_file_system && !will_be_backed_up {
                skipped_ancestors.push(point.clone());
            }
            SourceMount {
                will_be_backed_up,
                state: if will_be_backed_up {
                    SourceMountState::BackedUp
                } else {
                    SourceMountState::OnlyThisFileSystem
                },
                mount_point: point.to_string_lossy().into_owned(),
            }
        })
        .collect()
}

fn same_device_with_mountinfo(source: &Path, point: &Path, entries: &[MountEntry]) -> bool {
    if let (Some(src_entry), Some(pt_entry)) = (
        resolve_mount_for_path(source, entries),
        resolve_mount_for_path(point, entries),
    ) {
        return src_entry.major_minor == pt_entry.major_minor;
    }
    same_device(source, point)
}

fn mounts_below_entries(resolved_root: &Path, entries: &[MountEntry]) -> Vec<PathBuf> {
    let mut points: Vec<PathBuf> = entries
        .iter()
        .map(|entry| normalize_lexical_path(&entry.mount_point))
        .filter(|point| *point != resolved_root && point.starts_with(resolved_root))
        .collect();
    points.sort();
    points.dedup();
    points
}

/// Mount points strictly below `resolved_root` in `mountinfo`, sorted and deduplicated.
pub(crate) fn mounts_below_resolved(resolved_root: &Path, mountinfo: &str) -> Vec<PathBuf> {
    mounts_below_entries(resolved_root, &parse_mountinfo(mountinfo))
}

/// Whether `a` and `b` are on one device; `false` if either cannot be read.
fn same_device(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

/// Normalizes a path lexically by resolving `.` and `..` without touching disk symlinks.
pub fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn path_component_count(path: &Path) -> usize {
    path.components().count()
}

/// Resolves the deepest matching mount entry for `path` (component-wise longest prefix).
/// When stacked mounts exist on the same mountpoint, the later line in mountinfo wins.
pub(crate) fn resolve_mount_for_path<'a>(
    path: &Path,
    entries: &'a [MountEntry],
) -> Option<&'a MountEntry> {
    let norm = normalize_lexical_path(path);
    let mut best: Option<(usize, &'a MountEntry)> = None;
    for entry in entries {
        let mp = normalize_lexical_path(&entry.mount_point);
        if norm == mp || norm.starts_with(&mp) {
            let depth = path_component_count(&mp);
            match best {
                None => best = Some((depth, entry)),
                Some((best_depth, _)) if depth >= best_depth => best = Some((depth, entry)),
                _ => {}
            }
        }
    }
    best.map(|(_, entry)| entry)
}

/// Returns the deepest mountpoint covering `path` from `/proc/self/mountinfo`, or `None` if
/// mountinfo is unavailable or empty.
pub fn resolved_mount_point(path: &Path, inspector: &dyn MountInspector) -> Option<PathBuf> {
    let raw = inspector.read_mountinfo().ok()?;
    let entries = parse_mountinfo(&raw);
    resolve_mount_for_path(path, &entries).map(|entry| entry.mount_point.clone())
}

/// Returns whether `path` resides on a dedicated non-root, non-home, non-virtual
/// (`tmpfs`/`devtmpfs`) mount according to `/proc/self/mountinfo`, or `None` if mountinfo is
/// unavailable or empty.
pub fn is_path_on_dedicated_mount(
    path: &Path,
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
) -> Option<bool> {
    let raw = inspector.read_mountinfo().ok()?;
    let entries = parse_mountinfo(&raw);
    let entry = resolve_mount_for_path(path, &entries)?;
    let root = resolve_mount_for_path(Path::new("/"), &entries);
    let home = home_dir.and_then(|h| resolve_mount_for_path(h, &entries));
    let is_root = root.is_some_and(|r| same_mount(entry, r));
    let is_home = home.is_some_and(|h| same_mount(entry, h));
    Some(!is_root && !is_home && !matches!(entry.fs_type.as_str(), "tmpfs" | "devtmpfs"))
}

fn same_mount(a: &MountEntry, b: &MountEntry) -> bool {
    a.mount_point == b.mount_point
        && a.major_minor == b.major_minor
        && a.mount_source == b.mount_source
        && a.fs_type == b.fs_type
}

/// Detects [`SourceKind`] (`Folder` vs `Drive`) and drive identity for `path` from mountinfo.
pub fn detect_source_with(
    path: &Path,
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
) -> Source {
    let entries = match inspector.read_mountinfo() {
        Ok(raw) => parse_mountinfo(&raw),
        Err(_) => return Source::folder(path),
    };
    if entries.is_empty() {
        return Source::folder(path);
    }

    let Some(src_mount) = resolve_mount_for_path(path, &entries) else {
        return Source::folder(path);
    };
    let root_mount = resolve_mount_for_path(Path::new("/"), &entries);
    let home_mount = home_dir.and_then(|h| resolve_mount_for_path(h, &entries));

    let matches_root = root_mount.is_some_and(|r| same_mount(src_mount, r));
    let matches_home = home_mount.is_some_and(|h| same_mount(src_mount, h));

    if matches_root || matches_home {
        return Source::folder(path);
    }

    if let Some((fs_uuid, label)) =
        inspector.fs_uuid_for_device(&src_mount.mount_source, &src_mount.major_minor)
    {
        return Source::drive_with_identity(path, Some(SourceIdentity::FsUuid { fs_uuid }), label);
    }

    Source::drive_with_identity(
        path,
        Some(SourceIdentity::MountSource {
            mount_source: src_mount.mount_source.clone(),
            fs_type: src_mount.fs_type.clone(),
        }),
        None,
    )
}

/// Result of checking whether a backup source is ready for execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceCheckResult {
    Available,
    /// Path does not exist (generic `Folder` failure).
    PathMissing(String),
    /// Drive is not currently mounted (`Laufwerk nicht eingehängt`).
    DriveNotMounted,
    /// Different drive is mounted at the expected mountpoint (`anderes Laufwerk`).
    DriveMismatch,
    /// Drive mountpoint exists and matches, but directory is empty (`Quelle leer`).
    DriveEmpty,
}

impl SourceCheckResult {
    /// Code of an unavailable source (`source_status`); `None` while the source is available.
    pub fn status_code(&self) -> Option<SourceStatus> {
        match self {
            Self::Available => None,
            Self::PathMissing(_) => Some(SourceStatus::PathMissing),
            Self::DriveNotMounted => Some(SourceStatus::DriveNotMounted),
            Self::DriveMismatch => Some(SourceStatus::DriveMismatch),
            Self::DriveEmpty => Some(SourceStatus::DriveEmpty),
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Available)
    }
}

/// Evaluates source availability using `inspector` and `home_dir`.
pub fn check_source_status_with(
    backup: &Backup,
    home_dir: Option<&Path>,
    inspector: &dyn MountInspector,
) -> SourceCheckResult {
    match backup.source.kind {
        SourceKind::Folder => {
            if !backup.source.path.exists() {
                SourceCheckResult::PathMissing(backup.source.path.display().to_string())
            } else {
                // Empty folder is explicitly allowed for `SourceKind::Folder`.
                SourceCheckResult::Available
            }
        }
        SourceKind::Drive => {
            let entries = inspector
                .read_mountinfo()
                .map_or_default(|raw| parse_mountinfo(&raw));

            if entries.is_empty() {
                if !backup.source.path.exists() {
                    return SourceCheckResult::DriveNotMounted;
                }
                if inspector.is_empty_dir(&backup.source.path) {
                    return SourceCheckResult::DriveEmpty;
                }
                return SourceCheckResult::Available;
            }

            let Some(src_mount) = resolve_mount_for_path(&backup.source.path, &entries) else {
                return SourceCheckResult::DriveNotMounted;
            };
            let root_mount = resolve_mount_for_path(Path::new("/"), &entries);
            let home_mount = home_dir.and_then(|h| resolve_mount_for_path(h, &entries));

            let on_root_or_home = root_mount.is_some_and(|r| same_mount(src_mount, r))
                || home_mount.is_some_and(|h| same_mount(src_mount, h));

            // If mount resolves only to `/` or `$HOME`, the external drive isn't mounted.
            if on_root_or_home {
                return SourceCheckResult::DriveNotMounted;
            }

            // Verify drive identity if one was recorded.
            if let Some(expected) = &backup.source.identity {
                let current_identity = match inspector
                    .fs_uuid_for_device(&src_mount.mount_source, &src_mount.major_minor)
                {
                    Some((fs_uuid, _)) => SourceIdentity::FsUuid { fs_uuid },
                    None => SourceIdentity::MountSource {
                        mount_source: src_mount.mount_source.clone(),
                        fs_type: src_mount.fs_type.clone(),
                    },
                };
                if &current_identity != expected {
                    return SourceCheckResult::DriveMismatch;
                }
            }

            if !backup.source.path.exists() {
                // Mounted drive doesn't even contain configured subdir.
                return SourceCheckResult::DriveNotMounted;
            }

            // Reject empty mountpoint / directory for drives.
            if inspector.is_empty_dir(&backup.source.path) {
                return SourceCheckResult::DriveEmpty;
            }

            SourceCheckResult::Available
        }
    }
}

/// Resolves current `HOME` env var for source checks.
pub fn current_home_dir() -> Option<PathBuf> {
    env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Replaces the home directory prefix of `path` with `~`, leaving paths with parent-directory
/// (`..`) traversal components untouched.
pub fn shorten_home_with(path: &str, home: Option<&Path>) -> String {
    let Some(home) = home.and_then(Path::to_str) else {
        return path.to_string();
    };
    let home = home.trim_end_matches('/');
    if home.is_empty()
        || Path::new(path)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return path.to_string();
    }
    match path.strip_prefix(home) {
        Some("" | "/") => "~".to_string(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// Replaces the current `HOME` directory prefix of `path` with `~`.
pub fn shorten_home(path: &str) -> String {
    shorten_home_with(path, current_home_dir().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-M7-496-1 (a): shortens `$HOME` prefixes to `~` while preserving sibling prefixes and
    /// `..` traversal paths.
    #[test]
    fn shorten_home_with_handles_home_and_traversal() {
        let home = Path::new("/home/alice");
        assert_eq!(
            shorten_home_with("/home/alice/Restored/Docs", Some(home)),
            "~/Restored/Docs"
        );
        assert_eq!(shorten_home_with("/home/alice", Some(home)), "~");
        assert_eq!(
            shorten_home_with("/home/alice/", Some(Path::new("/home/alice/"))),
            "~"
        );
        assert_eq!(
            shorten_home_with("/home/alice2/Docs", Some(home)),
            "/home/alice2/Docs"
        );
        assert_eq!(
            shorten_home_with("/home/alice/../bob/Docs", Some(home)),
            "/home/alice/../bob/Docs"
        );
        assert_eq!(shorten_home_with("/tmp/out", None), "/tmp/out");
    }
}
