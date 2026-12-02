// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The options `kestic` and `kestic daemon` accept and the message for an argument neither
//! knows. The options that only tests use exist only in the test-harness build.

use crate::i18n::i18n;
use kestic_core::cli::{ArgSpec, PublicCall, UnknownArgument};

/// Options of the window: the ones the background service passes when it opens a page.
const WINDOW_FLAGS: &[&str] = &[
    "--show-about",
    "--show-restore",
    "--confirm-quit",
    "--fix",
    #[cfg(feature = "test-harness")]
    "--no-autostart",
];

const WINDOW_VALUED: &[&str] = &[
    "--show-run",
    "--show-backup",
    #[cfg(feature = "test-harness")]
    "--bus-name",
    #[cfg(feature = "test-harness")]
    "--smoke-m1",
    #[cfg(feature = "test-harness")]
    "--screenshot",
    #[cfg(feature = "test-harness")]
    "--smoke-layout",
    #[cfg(feature = "test-harness")]
    "--smoke-lang",
];

/// Options of the background service: `--autostart` from the session's autostart entry.
const DAEMON_FLAGS: &[&str] = &[
    "--autostart",
    #[cfg(feature = "test-harness")]
    "--once",
    #[cfg(feature = "test-harness")]
    "--require-sni",
    #[cfg(feature = "test-harness")]
    "--suppress-ui-spawn",
    #[cfg(feature = "test-harness")]
    "--no-job-view",
    #[cfg(feature = "test-harness")]
    "--no-portal-inhibit",
    #[cfg(feature = "test-harness")]
    "--no-monitors",
    #[cfg(feature = "test-harness")]
    "--no-scheduler",
    #[cfg(feature = "test-harness")]
    "--no-binary-watch",
];

const DAEMON_VALUED: &[&str] = &[
    #[cfg(feature = "test-harness")]
    "--bus-name",
    #[cfg(feature = "test-harness")]
    "--config-path",
    #[cfg(feature = "test-harness")]
    "--state-dir",
    #[cfg(feature = "test-harness")]
    "--ready-file",
    #[cfg(feature = "test-harness")]
    "--duration-ms",
    #[cfg(feature = "test-harness")]
    "--icon-theme-path",
    #[cfg(feature = "test-harness")]
    "--simulate-status",
];

pub const WINDOW: ArgSpec<'static> = ArgSpec {
    flags: WINDOW_FLAGS,
    valued: WINDOW_VALUED,
};

pub const DAEMON: ArgSpec<'static> = ArgSpec {
    flags: DAEMON_FLAGS,
    valued: DAEMON_VALUED,
};

/// What a public call does, for the usage lines.
fn call_description(call: PublicCall) -> String {
    match call {
        PublicCall::Window => i18n("Open the window"),
        PublicCall::Daemon => i18n("Start the background service"),
        PublicCall::Version => i18n("Show the version"),
    }
    .to_string()
}

/// The message for `unknown`: what was not understood, the public call it comes close to, and
/// the public calls with what they do.
pub fn unknown_argument_text(unknown: &UnknownArgument) -> String {
    let mut lines = vec![match unknown {
        UnknownArgument::Option(text) => i18n("Unknown option ‘%1’.").subs(&[text]),
        UnknownArgument::Command(text) => i18n("Unknown command ‘%1’.").subs(&[text]),
    }];
    if let Some(call) = unknown.suggestion() {
        lines.push(i18n("Did you mean: %1").subs(&[call.command_line()]));
    }
    lines.push(i18n("Usage:").to_string());
    let width = PublicCall::ALL
        .iter()
        .map(|call| call.command_line().chars().count())
        .max()
        .unwrap_or(0);
    for call in PublicCall::ALL {
        lines.push(format!(
            "  {:<width$}  {}",
            call.command_line(),
            call_description(call)
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
#[path = "command_line_tests.rs"]
mod tests;
