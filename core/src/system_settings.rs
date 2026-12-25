// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Plasma System Settings modules Kestic opens, and the program that opens them.
//!
//! `kcmshell6 <module>` shows the module alone; without it `systemsettings <module>` opens the
//! whole System Settings at the module. Every call checks the `PATH` again, so a program
//! installed in the meantime is found.

use crate::destination::types::find_program_in_path;
use std::ffi::OsStr;
use std::path::PathBuf;

/// The programs that open a module, the preferred one first.
const LAUNCHERS: [&str; 2] = ["kcmshell6", "systemsettings"];

/// A module of System Settings that Kestic links to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsModule {
    /// Programs started with the session, where Kestic's background service is listed.
    Autostart,
    /// How Plasma shows notifications, also those of Kestic.
    Notifications,
}

impl SettingsModule {
    /// The name System Settings knows the module by.
    pub fn module_name(self) -> &'static str {
        match self {
            Self::Autostart => "kcm_autostart",
            Self::Notifications => "kcm_notifications",
        }
    }

    /// The module called `name`; `None` for any other name.
    pub fn from_module_name(name: &str) -> Option<Self> {
        [Self::Autostart, Self::Notifications]
            .into_iter()
            .find(|module| module.module_name() == name)
    }
}

/// The program and arguments that open a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsLaunch {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// How to open `module` with the programs on `search_path` (a `PATH` value): `kcmshell6` first,
/// else `systemsettings`; `None` when neither is there.
pub fn settings_launch(
    module: SettingsModule,
    search_path: Option<&OsStr>,
) -> Option<SettingsLaunch> {
    let program = LAUNCHERS
        .iter()
        .find_map(|name| find_program_in_path(name, search_path))?;
    Some(SettingsLaunch {
        program,
        args: vec![module.module_name().to_string()],
    })
}

#[cfg(test)]
mod tests;
