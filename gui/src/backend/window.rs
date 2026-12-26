// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The size and position of the main window between starts, through `core`.

use super::qobject;
use crate::backup::dto_builders::json_or;
use crate::state_cache::shared_state;
use cxx_qt_lib::QString;
use kestic_core::backup::default_state_dir;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::window_state::{
    WindowGeometry, WindowSize, load_window_geometry, save_window_geometry, startup_geometry,
};

fn remembers_geometry() -> bool {
    shared_state()
        .lock_unpoisoned()
        .launch
        .remember_window_geometry
}

impl qobject::KesticApp {}

impl crate::gui_helpers::GuiHelpersRust {
    pub(crate) fn startup_window_geometry(
        &self,
        platform: &QString,
        minimum_width: i32,
        minimum_height: i32,
        default_width: i32,
        default_height: i32,
    ) -> QString {
        let saved = if remembers_geometry() {
            default_state_dir()
                .ok()
                .and_then(|dir| load_window_geometry(&dir))
        } else {
            None
        };
        let geometry = startup_geometry(
            saved,
            &platform.to_string(),
            WindowSize {
                width: minimum_width,
                height: minimum_height,
            },
            WindowSize {
                width: default_width,
                height: default_height,
            },
        );
        QString::from(&json_or(&geometry, "{}"))
    }

    pub(crate) fn save_window_geometry(
        &self,
        platform: &QString,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    ) -> bool {
        if !remembers_geometry() {
            return false;
        }
        let Ok(dir) = default_state_dir() else {
            return false;
        };
        let geometry = WindowGeometry {
            width,
            height,
            x: Some(x),
            y: Some(y),
        };
        save_window_geometry(&dir, geometry, &platform.to_string())
            .inspect_err(|err| eprintln!("kestic: cannot keep the window size: {err}"))
            .is_ok()
    }
}
