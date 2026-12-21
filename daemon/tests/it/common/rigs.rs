// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared daemon rigs for `daemon/tests/it/` integration and offscreen GUI smoke tests.

use super::m3::{M3DaemonOpts, M3Rig, ResticVariant, StdFakes, latest_variant};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::path::Path;
use time::OffsetDateTime;
use time::macros::datetime;

/// Default timestamp used across GUI smoke and headless on-request rigs.
pub const DEFAULT_RIG_TIME: OffsetDateTime = datetime!(2026-12-01 10:00:00 UTC);

/// Offscreen GUI smoke daemon paired with standard D-Bus system fakes (`UPower`,
/// `NetworkManager`, `logind`, `UDisks2`, `JobView`, `PortalInhibit`).
pub struct GuiSmokeRig {
    pub rig: M3Rig,
    pub _fakes: StdFakes,
}

impl GuiSmokeRig {
    /// Starts the daemon on [`KESTIC_BUS_NAME`] at [`DEFAULT_RIG_TIME`] with the scheduler off.
    pub fn start(root: &Path) -> Self {
        Self::start_with(root, DEFAULT_RIG_TIME, |o| {
            o.enable_scheduler = false;
        })
    }

    /// Starts the daemon on [`KESTIC_BUS_NAME`] at `at` with custom [`M3DaemonOpts`].
    pub fn start_with(
        root: &Path,
        at: OffsetDateTime,
        configure: impl FnOnce(&mut M3DaemonOpts),
    ) -> Self {
        let fakes = StdFakes::start();
        let rig = M3Rig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, at, configure);
        Self { rig, _fakes: fakes }
    }

    pub fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// Starts an `M3Rig` on [`KESTIC_BUS_NAME`] at [`DEFAULT_RIG_TIME`] with default options.
pub fn start_gui_rig(root: &Path) -> M3Rig {
    start_gui_rig_with(root, |_| {})
}

/// Starts an `M3Rig` on [`KESTIC_BUS_NAME`] at [`DEFAULT_RIG_TIME`] with custom options.
pub fn start_gui_rig_with(root: &Path, configure: impl FnOnce(&mut M3DaemonOpts)) -> M3Rig {
    M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        DEFAULT_RIG_TIME,
        configure,
    )
}

/// Starts a headless `M3Rig` at [`DEFAULT_RIG_TIME`] with system monitors and scheduler disabled.
pub fn start_on_request_rig(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    configure: impl FnOnce(&mut M3DaemonOpts),
) -> M3Rig {
    M3Rig::start(root, variant, base, DEFAULT_RIG_TIME, |o| {
        o.enable_monitors = false;
        o.enable_scheduler = false;
        configure(o);
    })
}
