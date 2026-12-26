// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Consolidated offscreen GUI smoke suite for onboarding, recovery kit lifecycle and testing,
//! adopting existing backups, connecting on a new computer, secret-store unlock, password rules,
//! and repository password changes.

use crate::common;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::path::Path;

mod adopt;
mod connect_and_passwords;
mod onboarding;
mod recovery_kit;

fn run_smoke(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str, env: &[(&str, &str)]) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scene, layout, lang, shot, &[], env);
}
