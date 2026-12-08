// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S27 the program that opens the System Settings modules for autostart and notifications
//! (`AC-M6-27-1`, `AC-M6-27-2`; the GUI smoke in `daemon/tests/m6_s27_gui_smoke.rs` checks the
//! buttons that use it).

use kestic_core::system_settings::{SettingsLaunch, SettingsModule, settings_launch};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// An executable file `name` in `dir`.
fn program(dir: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("mkdir");
    let path = dir.join(name);
    fs::write(&path, "#!/bin/sh\n").expect("write program");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn search_path(dirs: &[&Path]) -> OsString {
    std::env::join_paths(dirs).expect("join PATH")
}

/// AC-M6-27-1 (a), (b): the buttons name the modules `kcm_autostart` and `kcm_notifications`;
/// no other name is a module Kestic opens.
#[test]
fn ac_m6_27_1_module_names() {
    assert_eq!(SettingsModule::Autostart.module_name(), "kcm_autostart");
    assert_eq!(
        SettingsModule::Notifications.module_name(),
        "kcm_notifications"
    );
    assert_eq!(
        SettingsModule::from_module_name("kcm_autostart"),
        Some(SettingsModule::Autostart)
    );
    assert_eq!(
        SettingsModule::from_module_name("kcm_notifications"),
        Some(SettingsModule::Notifications)
    );
    assert_eq!(SettingsModule::from_module_name("kcm_users"), None);
    assert_eq!(SettingsModule::from_module_name(""), None);
}

/// AC-M6-27-1: with `kcmshell6` and `systemsettings` both on the `PATH`, `kcmshell6 <module>`
/// opens the module, also when `systemsettings` comes first.
#[test]
fn ac_m6_27_1_kcmshell6_comes_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let first = tmp.path().join("first");
    let second = tmp.path().join("second");
    program(&first, "systemsettings");
    let kcmshell = program(&second, "kcmshell6");
    let path = search_path(&[&first, &second]);
    assert_eq!(
        settings_launch(SettingsModule::Autostart, Some(&path)),
        Some(SettingsLaunch {
            program: kcmshell.clone(),
            args: vec!["kcm_autostart".to_string()],
        })
    );
    assert_eq!(
        settings_launch(SettingsModule::Notifications, Some(&path)),
        Some(SettingsLaunch {
            program: kcmshell,
            args: vec!["kcm_notifications".to_string()],
        })
    );
}

/// AC-M6-27-1: without `kcmshell6`, `systemsettings <module>` opens the module.
#[test]
fn ac_m6_27_1_systemsettings_without_kcmshell6() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let systemsettings = program(tmp.path(), "systemsettings");
    let path = search_path(&[tmp.path()]);
    assert_eq!(
        settings_launch(SettingsModule::Notifications, Some(&path)),
        Some(SettingsLaunch {
            program: systemsettings,
            args: vec!["kcm_notifications".to_string()],
        })
    );
}

/// AC-M6-27-2: without either program (an empty folder, no `PATH` at all, or a program that is
/// not executable) there is nothing to open the modules with.
#[test]
fn ac_m6_27_2_no_program_no_launch() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let empty = tmp.path().join("empty");
    fs::create_dir_all(&empty).expect("mkdir");
    let path = search_path(&[&empty]);
    assert_eq!(
        settings_launch(SettingsModule::Autostart, Some(&path)),
        None
    );
    assert_eq!(settings_launch(SettingsModule::Autostart, None), None);

    let not_executable = tmp.path().join("plain");
    fs::create_dir_all(&not_executable).expect("mkdir");
    fs::write(not_executable.join("kcmshell6"), "").expect("write");
    let path = search_path(&[&not_executable]);
    assert_eq!(
        settings_launch(SettingsModule::Notifications, Some(&path)),
        None
    );
}
