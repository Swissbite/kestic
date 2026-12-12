// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Child processes Kestic starts: time limits, cleanup when the caller returns, the registry
//! of running children and the hardening of the daemon process.

pub(crate) mod bounded_command;
pub(crate) mod child_guard;
pub mod child_registry;
pub mod hardening;
pub(crate) mod pipe;
pub(crate) mod watchdog;
