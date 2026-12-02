// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Core domain logic, restic integration, configuration, and scheduling for Kestic.

pub mod backend_credentials;
pub mod backup;
pub mod backup_progress;
mod bounded_command;
pub mod build_info;
mod child_guard;
pub mod child_registry;
pub mod cli;
pub mod clock;
pub mod command_kinds;
pub mod config;
pub mod destination;
pub mod destination_types;
pub mod exclude_form;
pub mod excludes;
pub mod generic;
pub mod history;
pub mod key_files;
pub mod key_flow;
pub mod key_list;
mod key_runner;
pub mod known_hosts;
pub mod local_path;
pub mod maintenance;
pub mod maintenance_form;
pub mod manual_hint;
pub mod migrations;
pub mod model;
pub mod mount;
pub mod password;
pub mod process_hardening;
pub mod provider;
pub mod query_list;
pub mod recovery_kit;
pub mod repo_identity;
pub mod restic;
pub mod restic_gate;
pub mod restic_install;
pub mod restic_release;
pub mod restore;
pub mod restore_preview;
pub mod restore_target;
pub mod retention;
pub mod retention_form;
pub mod retention_sim;
pub mod retention_timeline;
pub mod revision;
pub mod run_log;
pub mod s3;
pub mod schedule_form;
pub mod scheduler;
pub mod secret_text;
pub mod secrets;
pub mod sftp;
pub(crate) mod sftp_probe;
pub mod snapshot;
pub mod snapshot_diff;
pub mod snapshot_find;
pub mod snapshot_list;
pub mod snapshot_ls;
pub mod sync;
pub mod system_settings;
pub mod time_text;
pub mod transfer_speed;
mod watchdog;
pub mod window_state;
