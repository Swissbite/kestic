// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]
#![warn(unreachable_pub)]

//! Core domain logic, restic integration, configuration, and scheduling for Kestic.

pub mod adopt;
pub(crate) mod atomic_fs;
pub mod backup;
pub mod build_info;
pub mod cli;
pub mod clock;
pub mod config;
pub mod destination;
pub mod diagnostic_redaction;
pub mod diagnostics;
pub mod docs;
pub mod exclude_cleanup;
pub mod exclude_form;
pub mod exclude_import;
pub mod excludes;
pub mod keys;
pub mod maintenance;
pub mod maintenance_form;
pub mod manual_hint;
pub mod meta_snapshot;
pub mod migrations;
pub mod model;
pub mod mount;
pub mod process;
pub mod provider;
pub mod removable;
pub mod restic;
pub mod restore;
pub mod retention;
pub mod revision;
pub mod run;
pub(crate) mod runtime_dir;
pub mod schedule;
pub mod secrets;
pub mod snapshot;
pub mod status;
pub mod sync;
pub mod system_settings;
pub mod time_text;
pub mod transfer_speed;
pub mod window_state;
