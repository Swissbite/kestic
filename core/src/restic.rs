// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic command construction, tolerant `--json` stream parsing, execution, and error mapping.

mod classify;
mod command;
pub mod command_kinds;
pub(crate) mod exec;
pub mod gate;
pub mod install;
pub(crate) mod redaction;
pub mod release;

pub use classify::*;
pub use command::{
    CommandLineForWrap, RecordedInvocation, ResticCommandSpec, ResticRunError, SECRET_KIND_REPO,
    SECRET_KIND_REST, command_lines_for_wrap, parse_recorded_invocation, quote_shell,
    redact_secrets, refuse_credentials_not_entered, split_shell_commands, split_shell_tokens,
};
pub(crate) use command::{INHERITED_RESTIC_ACCESS, remove_inherited_restic_access};
pub use exec::{CancelHandle, ResticExecutionResult, ResticRuntime, run_restic};
pub(crate) use exec::{
    run_restic_reading, run_restic_streaming, send_sigkill_to_group,
    send_sigkill_to_live_process_group, send_sigterm,
};
