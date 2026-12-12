// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S27 offscreen GUI smoke tests against an in-process daemon on an isolated session bus: the
//! buttons in «Configure Kestic» that open the System Settings modules for autostart and
//! notifications. Fake `kcmshell6` and `systemsettings` programs on the `PATH` of the GUI record
//! how they were started; the `PATH` holds nothing else, so the real programs never start.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use time::macros::datetime;

fn rig(root: &Path) -> M3Rig {
    M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |_| {},
    )
}

/// A folder `name` below `root` with a fake of each program in `programs`; each start appends
/// `<program> <arguments>` to the file in `KESTIC_SMOKE_LAUNCH_LOG`.
fn fake_bin(root: &Path, name: &str, programs: &[&str]) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).expect("mkdir fake bin");
    for program in programs {
        let path = dir.join(program);
        fs::write(
            &path,
            format!("#!/bin/sh\nprintf '%s\\n' \"{program} $*\" >> \"$KESTIC_SMOKE_LAUNCH_LOG\"\n"),
        )
        .expect("write fake program");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake program");
    }
    dir
}

/// Runs `scene` with `bin` as the whole `PATH` of the GUI; the screenshot is
/// `target/smoke-artifacts/<shot>-<lang>.png`.
fn smoke(root: &Path, scene: &str, shot: &str, lang: &str, bin: &Path, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let path = bin.to_string_lossy();
    let mut all_env = vec![("PATH", path.as_ref())];
    all_env.extend_from_slice(env);
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        "wide",
        lang,
        &format!("target/smoke-artifacts/{shot}-{lang}.png"),
        &[],
        &all_env,
    );
}

/// Runs the scene `m6-settings-links` with the fakes `programs` and returns what they recorded;
/// with `then_remove`, the scene removes the fake `expect` afterwards and clicks again.
fn launches(
    root: &Path,
    run: &str,
    programs: &[&str],
    expect: &str,
    lang: &str,
    then_remove: bool,
) -> String {
    let bin = fake_bin(root, &format!("bin-{run}-{lang}"), programs);
    let log = root.join(format!("launches-{run}-{lang}.log"));
    smoke(
        root,
        "m6-settings-links",
        &format!("m6-settings-links-{run}"),
        lang,
        &bin,
        &[
            ("KESTIC_SMOKE_LAUNCH_LOG", &log.to_string_lossy()),
            ("KESTIC_SMOKE_EXPECT_PROGRAM", expect),
            (
                "KESTIC_SMOKE_THEN_REMOVE",
                if then_remove { "1" } else { "" },
            ),
        ],
    );
    fs::read_to_string(&log).expect("read launch log")
}

/// AC-M6-27-1: in «Configure Kestic» (a) «Autostart in System Settings…» in «Background
/// Service» starts `kcmshell6 kcm_autostart` and (b) «Notifications in System Settings…» starts
/// `kcmshell6 kcm_notifications`; without `kcmshell6` both start `systemsettings <module>`. The
/// scene also checks the accessible names and the place of the buttons; screenshots in English
/// and German.
#[test]
fn ac_m6_27_1_buttons_start_the_settings_modules() {
    run_isolated_test(
        "ac_m6_27_1_buttons_start_the_settings_modules",
        "KESTIC_M6_27_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = rig(root);
            for lang in ["en", "de"] {
                assert_eq!(
                    launches(
                        root,
                        "kcmshell6",
                        &["kcmshell6", "systemsettings"],
                        "kcmshell6",
                        lang,
                        false
                    ),
                    "kcmshell6 kcm_autostart\nkcmshell6 kcm_notifications\n",
                    "(a), (b) with kcmshell6 ({lang})"
                );
            }
            assert_eq!(
                launches(
                    root,
                    "systemsettings",
                    &["systemsettings"],
                    "systemsettings",
                    "en",
                    true
                ),
                "systemsettings kcm_autostart\nsystemsettings kcm_notifications\n",
                "(a), (b) without kcmshell6"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-27-2: with neither `kcmshell6` nor `systemsettings` on the `PATH`, (a) both buttons
/// are disabled and (b) a hint under each says how to find the module in System Settings by
/// hand; screenshots in English and German. The `systemsettings` run of
/// `ac_m6_27_1_buttons_start_the_settings_modules` also removes the program while the window is
/// open and checks that the next click turns the buttons off.
#[test]
fn ac_m6_27_2_buttons_disabled_without_programs() {
    run_isolated_test(
        "ac_m6_27_2_buttons_disabled_without_programs",
        "KESTIC_M6_27_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = rig(root);
            let bin = fake_bin(root, "bin-empty", &[]);
            for lang in ["en", "de"] {
                smoke(
                    root,
                    "m6-settings-links-missing",
                    "m6-settings-links-missing",
                    lang,
                    &bin,
                    &[],
                );
            }
            rig.daemon.stop();
        },
    );
}
