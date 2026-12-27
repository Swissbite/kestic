// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Consolidated offscreen GUI smoke suite for window chrome, navigation, menus, shortcuts,
//! About page, i18n, Show Command remaining sites, close/quit routing, recovery links,
//! accessibility (Tab/focus/names/announcements), polish/cards/empty states, layout sweep,
//! cross-tab isolation, tooltips, and Qt animation race check.

#[path = "../../../i18n/tests/it/common/language.rs"]
mod language;

use crate::common;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::path::Path;

mod accessibility_and_polish;
mod close_and_recovery_routing;
mod layout_and_rendering;
mod window_and_navigation;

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
