// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic keys of a repository: adding and removing them, the recovery kit and the passwords
//! that protect a key.

pub mod files;
pub mod flow;
mod flow_ops;
mod flow_types;
pub mod list;
pub mod password;
pub mod recovery_kit;
mod runner;
pub mod test_kit;

pub(crate) use runner::{
    CLEARED_PREFIX as KEY_CLEARED_PREFIX, CLEARED_VARIABLES as KEY_CLEARED_VARIABLES,
};
pub mod secret_text;
pub(crate) mod write_refusal;
