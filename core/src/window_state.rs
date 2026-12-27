// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The size and position of the main window between starts, kept in
//! `$XDG_STATE_HOME/kestic/window.toml`.

use crate::atomic_fs::{AtomicWriteOptions, write_atomic};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// The window as it was last left: its size and, where the platform lets an application place
/// its windows, its position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub width: i32,
    pub height: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

/// A width and a height in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    pub width: i32,
    pub height: i32,
}

/// The file that keeps the window geometry inside the state folder `state_dir`.
pub fn window_state_path(state_dir: &Path) -> PathBuf {
    state_dir.join("window.toml")
}

/// Whether windows on the Qt platform `platform` (`QGuiApplication::platformName`) may place
/// themselves. Wayland compositors place windows and ignore the position an application asks for.
fn platform_places_windows(platform: &str) -> bool {
    !platform.starts_with("wayland")
}

/// The largest file read as a window geometry; a real one has a few dozen bytes.
const MAX_FILE_BYTES: u64 = 4096;

/// The saved geometry, or `None` if there is none or the file cannot be read. Anything but a
/// small regular file (a FIFO would block the start of the window) counts as unreadable.
pub fn load_window_geometry(state_dir: &Path) -> Option<WindowGeometry> {
    let path = window_state_path(state_dir);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    toml::from_str(&text).ok()
}

/// The geometry the window starts with: the saved one if it is at least `minimum`, else
/// `default` without a position. The position comes along only where `platform` lets the
/// window place itself and the file holds both coordinates.
pub fn startup_geometry(
    saved: Option<WindowGeometry>,
    platform: &str,
    minimum: WindowSize,
    default: WindowSize,
) -> WindowGeometry {
    let fallback = WindowGeometry {
        width: default.width,
        height: default.height,
        x: None,
        y: None,
    };
    let Some(saved) = saved else {
        return fallback;
    };
    if saved.width < minimum.width || saved.height < minimum.height {
        return fallback;
    }
    let position = match (saved.x, saved.y) {
        (Some(x), Some(y)) if platform_places_windows(platform) => (Some(x), Some(y)),
        _ => (None, None),
    };
    WindowGeometry {
        width: saved.width,
        height: saved.height,
        x: position.0,
        y: position.1,
    }
}

/// Writes `geometry` to the state folder `state_dir`, dropping the position where `platform`
/// does not let the window place itself. The file is replaced in one step, so a crash leaves
/// either the old or the new geometry.
pub fn save_window_geometry(
    state_dir: &Path,
    geometry: WindowGeometry,
    platform: &str,
) -> std::io::Result<()> {
    let geometry = if platform_places_windows(platform) {
        geometry
    } else {
        WindowGeometry {
            x: None,
            y: None,
            ..geometry
        }
    };
    let text = toml::to_string(&geometry).map_err(std::io::Error::other)?;
    write_replacing(&window_state_path(state_dir), text.as_bytes())
}

/// Replaces the state file `path` with `content` in one step (private temp file, then rename).
pub(crate) fn write_replacing(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if path.parent().is_none() {
        return Err(std::io::Error::other("state file path has no folder"));
    }
    write_atomic(
        path,
        content,
        AtomicWriteOptions {
            temp_prefix: "state",
            file_mode: Some(0o600),
            dir_mode: Some(0o700),
            sync_parent_dir: false,
        },
    )
}

#[cfg(test)]
mod tests;
