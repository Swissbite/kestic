// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

mod backup;
mod backup_excludes_retention_gui_smoke;
mod backup_forms_gui_smoke;
mod common;
mod daemon_harness;
mod dbus_lifecycle;
mod dbus_responsiveness_gui_smoke;
mod destination;
mod destination_forms_gui_smoke;
mod keys;
mod keys_onboarding_gui_smoke;
mod overview_gui_smoke;
mod restore;
mod restore_actions_gui_smoke;
mod restore_browse_gui_smoke;
mod run_history_gui_smoke;
mod schedule;
mod tray_notify;
mod window_a11y_layout_gui_smoke;
