// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The buttons that open the System Settings modules for autostart and notifications.

use super::qobject;
use cxx_qt_lib::QString;
use kestic_core::system_settings::{SettingsModule, settings_launch};
use std::env;
use std::process::{Command, Stdio};

impl qobject::KesticApp {}

impl crate::gui_helpers::GuiHelpersRust {
    pub(crate) fn system_settings_available(&self) -> bool {
        let path = env::var_os("PATH");
        settings_launch(SettingsModule::Autostart, path.as_deref()).is_some()
    }

    pub(crate) fn open_system_settings(&self, module: &QString) -> bool {
        let Some(module) = SettingsModule::from_module_name(&module.to_string()) else {
            return false;
        };
        let path = env::var_os("PATH");
        let Some(launch) = settings_launch(module, path.as_deref()) else {
            return false;
        };
        // Its output would mix with Kestic's; it stays open after Kestic closes.
        let child = Command::new(&launch.program)
            .args(&launch.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(mut child) => {
                // Collects its exit status, so it leaves no zombie process behind.
                std::thread::spawn(move || child.wait());
                true
            }
            Err(err) => {
                eprintln!("kestic: cannot start {}: {err}", launch.program.display());
                false
            }
        }
    }
}
