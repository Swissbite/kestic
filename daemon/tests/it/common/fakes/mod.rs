// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reusable D-Bus system and desktop fakes on isolated session buses for `daemon/tests/it/`.

pub mod desktop;
pub mod system;
pub mod tray_notify;
pub mod udisks2;

pub use desktop::*;
pub use system::*;
pub use tray_notify::*;
pub use udisks2::*;
