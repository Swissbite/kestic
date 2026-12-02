// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]
#![warn(unreachable_pub, clippy::absolute_paths)]

//! Core domain logic, restic integration, configuration, and scheduling for Kestic.

pub mod backup;
pub mod backup_progress;
pub mod build_info;
pub mod cli;
pub mod clock;
pub mod config;
pub mod destination;
pub mod exclude_form;
pub mod excludes;
pub mod history;
pub mod keys;
pub mod maintenance;
pub mod maintenance_form;
pub mod manual_hint;
pub mod migrations;
pub mod model;
pub mod mount;
pub mod process;
pub mod provider;
pub mod restic;
pub mod restore;
pub mod retention;
pub mod revision;
pub mod run_log;
pub mod schedule_form;
pub mod scheduler;
pub mod secrets;
pub mod snapshot;
pub mod sync;
pub mod system_settings;
pub mod time_text;
pub mod transfer_speed;
pub mod window_state;
