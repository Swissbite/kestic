// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Consolidated offscreen GUI smoke suite for destination wizard types/forms, REST/SFTP
//! validation, shell environment & repository identity, restic install/source management,
//! maintenance editor/cleanup, and USB plug-in scheduling & safe removal.

use crate::common;
use common::daemon_rig::{DaemonRig, TestDaemonOpts};
use common::fakes::{FakeSetup, StdFakes};
use common::isolation::latest_variant;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::tools::write_executable;
use std::fs;
use std::path::{Path, PathBuf};
use time::macros::datetime;

mod restic_and_maintenance;
mod wizard_and_backends;

fn run_smoke_with_env(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, screenshot_rel, &[], extra_env);
}

fn run_smoke_ephemeral_with_env(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], extra_env);
}

fn m5_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m5-{name}-{layout}-{lang}.png")
}

fn run_m5_gui_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    extra_env: &[(&str, &str)],
) {
    run_smoke_with_env(root, scenario, layout, lang, screenshot_rel, extra_env);
}

fn run_m5_gui_smoke_ephemeral(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    extra_env: &[(&str, &str)],
) {
    run_smoke_ephemeral_with_env(root, scenario, layout, lang, extra_env);
}

/// A program directory holding only a stand-in for `ssh`, and a daemon that searches it.
fn start_with_ssh_only(root: &Path) -> (DaemonRig, StdFakes, PathBuf) {
    start_with_ssh_only_and(root, |_| {})
}

/// [`start_with_ssh_only`] with further daemon options set by `configure`.
fn start_with_ssh_only_and(
    root: &Path,
    configure: impl FnOnce(&mut TestDaemonOpts<'_>),
) -> (DaemonRig, StdFakes, PathBuf) {
    let programs = root.join("programs");
    fs::create_dir_all(&programs).expect("mkdir programs");
    write_executable(&programs.join("ssh"), "#!/bin/sh\nexit 0\n");
    let fakes = StdFakes::start_with(FakeSetup::default());
    let search_path = programs.clone().into_os_string();
    let rig = DaemonRig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| {
            o.program_search_path = Some(search_path);
            configure(o);
        },
    );
    (rig, fakes, programs)
}
