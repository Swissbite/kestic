// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The options `kestic` and `kestic daemon` accept and the message for an argument neither
//! knows. The options that only tests use exist only in the test-harness build.

use crate::i18n::i18n;
use kestic_core::cli::{ArgSpec, CliCall, PublicCall, UnknownArgument};

/// Options of the window: the ones the background service passes when it opens a page, and Qt's
/// own options, which `QGuiApplication` reads; KDE's session restore starts the window with
/// `-session`.
const WINDOW_FLAGS: &[&str] = &[
    "--show-about",
    "--show-restore",
    "--confirm-quit",
    "--fix",
    "-reverse",
    "-widgetcount",
    "-nograb",
    "-dograb",
    "-sync",
    #[cfg(feature = "test-harness")]
    "--no-autostart",
];

const WINDOW_VALUED: &[&str] = &[
    "--show-run",
    "--show-backup",
    "-platform",
    "-platformpluginpath",
    "-platformtheme",
    "-plugin",
    "-qwindowgeometry",
    "-qwindowicon",
    "-qwindowtitle",
    "-session",
    "-display",
    "-geometry",
    "-style",
    "-stylesheet",
    "-name",
    "-title",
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
    #[cfg(feature = "test-harness")]
    "--fake-now",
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
    #[cfg(feature = "test-harness")]
    "--no-meta-snapshots",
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
    #[cfg(feature = "test-harness")]
    "--fake-now",
];

/// Qt reads its own options from the window's command line, the prefixed ones carry their value
/// after `=`.
const QT_PREFIXED: &[&str] = &["-qmljsdebugger=", "-style=", "-stylesheet="];

pub(crate) const WINDOW: ArgSpec<'static> = ArgSpec {
    flags: WINDOW_FLAGS,
    valued: WINDOW_VALUED,
    prefixed: QT_PREFIXED,
};

pub(crate) const DAEMON: ArgSpec<'static> = ArgSpec {
    flags: DAEMON_FLAGS,
    valued: DAEMON_VALUED,
    prefixed: &[],
};

/// What a call from [`CliCall::ALL`] does, in the user's language.
fn cli_call_description(call: CliCall) -> String {
    match call {
        CliCall::Window => i18n("Open the window"),
        CliCall::Daemon => i18n("Start the background service"),
        CliCall::DaemonAutostart => i18n("Start the background service on login if configured"),
        CliCall::Version => i18n("Show the version"),
        CliCall::Help => i18n("Show this help"),
        CliCall::SecretGet => i18n("Print a stored secret for a destination"),
    }
    .to_string()
}

/// What a public call does, for the usage lines.
fn call_description(call: PublicCall) -> String {
    match call {
        PublicCall::Window => cli_call_description(CliCall::Window),
        PublicCall::Daemon => cli_call_description(CliCall::Daemon),
        PublicCall::Version => cli_call_description(CliCall::Version),
    }
}

/// The text of `kestic --help` in the user's language, built from [`CliCall::ALL`].
pub(crate) fn help_text() -> String {
    let mut lines = vec![i18n("Usage:").to_string()];
    let width = CliCall::ALL
        .iter()
        .map(|call| call.command_line().chars().count())
        .max()
        .unwrap_or(0);
    for call in CliCall::ALL {
        lines.push(format!(
            "  {:<width$}  {}",
            call.command_line(),
            cli_call_description(call)
        ));
    }
    lines.join("\n")
}

/// The message for `unknown`: what was not understood, the public call it comes close to, and
/// the public calls with what they do.
pub(crate) fn unknown_argument_text(unknown: &UnknownArgument) -> String {
    let shown = printable(unknown.text());
    let mut lines = vec![match unknown {
        UnknownArgument::Option(_) => i18n("Unknown option ‘%1’.").subs(&[&shown]),
        UnknownArgument::Command(_) => i18n("Unknown command ‘%1’.").subs(&[&shown]),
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

/// The call of `kestic secret get` as the usage names it.
const SECRET_GET_USAGE: &str = "kestic secret get <destination-id> [<name>]";

/// The names `kestic secret get` knows, with what each one is.
fn secret_names() -> [(&'static str, String); 5] {
    [
        (
            "repo",
            i18n("Backup password (also without a name)").to_string(),
        ),
        (
            "rest",
            i18n("Password of the REST server (%1)").subs(&["RESTIC_REST_PASSWORD"]),
        ),
        (
            "s3_access_key",
            i18n("S3 access key ID (%1)").subs(&["AWS_ACCESS_KEY_ID"]),
        ),
        (
            "s3_secret_key",
            i18n("S3 secret access key (%1)").subs(&["AWS_SECRET_ACCESS_KEY"]),
        ),
        (
            "env_<VARIABLE>",
            i18n("Secret variable %1 of a destination of another kind").subs(&["<VARIABLE>"]),
        ),
    ]
}

/// The text of `kestic secret get --help`: the call, what it prints, the names and the exit
/// codes.
pub(crate) fn secret_get_help() -> String {
    let mut lines = vec![
        i18n("Usage: %1").subs(&[SECRET_GET_USAGE]),
        String::new(),
        i18n("Prints a secret that Kestic keeps for a destination in the password store. restic reads the backup password through %1. It reads a credential of the backend through its variable, for example %2.")
            .subs(&[
                "RESTIC_PASSWORD_COMMAND='kestic secret get <destination-id>'",
                "RESTIC_REST_PASSWORD=\"$(kestic secret get <destination-id> rest)\"",
            ]),
        String::new(),
        i18n("Names:").to_string(),
    ];
    let names = secret_names();
    let width = names.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    lines.extend(
        names
            .iter()
            .map(|(name, what)| format!("  {name:<width$}  {what}")),
    );
    lines.push(String::new());
    lines.push(i18n("Exit codes:").to_string());
    lines.push(format!(
        "  0  {}",
        i18n("The secret is printed, without a line break at the end.")
    ));
    lines.push(format!(
        "  1  {}",
        i18n("No secret is saved under this destination ID and name, or the password store cannot be read.")
    ));
    lines.push(format!(
        "  2  {}",
        i18n("Unknown name or wrong call; the secret is not printed.")
    ));
    lines.join("\n")
}

/// The message for a wrong call of `kestic secret get`: the unknown name, if that is the
/// mistake, and the usage.
pub(crate) fn secret_get_usage_text(unknown_name: Option<&str>) -> String {
    let mut lines = Vec::new();
    if let Some(name) = unknown_name {
        lines.push(i18n("Unknown secret name ‘%1’.").subs(&[&printable(name)]));
    }
    lines.push(i18n("Usage: %1").subs(&[SECRET_GET_USAGE]));
    lines.push(i18n("More: %1").subs(&["kestic secret get --help"]));
    lines.join("\n")
}

/// `text` with its control characters escaped, so a typed argument cannot steer the terminal.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
