// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The command line of `kestic`: which call an argument list is, the public calls a user may
//! type, and a suggestion for a mistyped call.

/// Every known call of `kestic` from AC-M6-37-4 and `kestic --help`: the single table in `core`
/// from which both `kestic --help` and `kestic(1)` are built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliCall {
    /// `kestic`: opens the window.
    Window,
    /// `kestic daemon`: starts the background service.
    Daemon,
    /// `kestic daemon --autostart`: starts the background service on login when configured.
    DaemonAutostart,
    /// `kestic --version`: prints the version.
    Version,
    /// `kestic --help`: prints the command-line help.
    Help,
    /// `kestic secret get <destination-id> [<name>]`: prints a stored secret.
    SecretGet,
}

impl CliCall {
    /// Every known call, in the order `kestic --help` and `kestic(1)` list them.
    pub const ALL: [Self; 6] = [
        Self::Window,
        Self::Daemon,
        Self::DaemonAutostart,
        Self::Version,
        Self::Help,
        Self::SecretGet,
    ];

    /// The call as written in `kestic --help` and `kestic(1)`.
    pub fn command_line(self) -> &'static str {
        match self {
            Self::Window => "kestic",
            Self::Daemon => "kestic daemon",
            Self::DaemonAutostart => "kestic daemon --autostart",
            Self::Version => "kestic --version",
            Self::Help => "kestic --help",
            Self::SecretGet => "kestic secret get <destination-id> [<name>]",
        }
    }

    /// One-line English description for `kestic(1)`.
    pub fn description_en(self) -> &'static str {
        match self {
            Self::Window => "Open the window",
            Self::Daemon => "Start the background service",
            Self::DaemonAutostart => "Start the background service on login if configured",
            Self::Version => "Show the version",
            Self::Help => "Show this help",
            Self::SecretGet => "Print a stored secret for a destination",
        }
    }
}

/// Exit codes documented in `kestic(1)`.
pub const EXIT_CODES: &[(u8, &str)] = &[
    (0, "Success, or the requested secret was printed."),
    (
        1,
        "The operation failed, or no secret is saved under this destination ID and name.",
    ),
    (2, "Unknown option, unknown command, or invalid arguments."),
];

/// Renders the English roff man page `kestic(1)` from [`CliCall::ALL`] and [`EXIT_CODES`].
pub fn render_man_page(version: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        ".TH KESTIC 1 \"\" \"kestic {version}\" \"User Commands\"\n"
    ));
    out.push_str(".SH NAME\n");
    out.push_str("kestic \\- native KDE Plasma backup manager powered by restic\n");
    out.push_str(".SH SYNOPSIS\n");
    for call in CliCall::ALL {
        out.push_str(&format!(".B {}\n.br\n", call.command_line()));
    }
    out.push_str(".SH DESCRIPTION\n");
    out.push_str("Kestic is a native KDE Plasma desktop application for restic backups.\n");
    out.push_str(".SH COMMANDS\n");
    for call in CliCall::ALL {
        out.push_str(&format!(
            ".TP\n.B {}\n{}\n",
            call.command_line(),
            call.description_en()
        ));
    }
    out.push_str(".SH SECRET RETRIEVAL\n");
    out.push_str(
        "\\fBkestic secret get <destination-id> [<name>]\\fR prints a secret stored for a destination without a trailing newline.\n",
    );
    out.push_str("restic reads the repository password via RESTIC_PASSWORD_COMMAND.\n");
    out.push_str(".TP\n.B <destination-id>\nIdentifier of the backup destination.\n");
    out.push_str(".TP\n.B <name>\nSecret name: repo (default), rest, s3_access_key, s3_secret_key, or env_<VARIABLE>.\n");
    out.push_str(".SH EXIT STATUS\n");
    for (code, desc) in EXIT_CODES {
        out.push_str(&format!(".TP\n.B {code}\n{desc}\n"));
    }
    out.push_str(".SH SEE ALSO\n");
    out.push_str(
        "Accessibility statement: https://github.com/Swissbite/kestic/blob/main/ACCESSIBILITY.md\n",
    );
    out
}

/// A call that a user types; the internal calls (`kestic secret get`, the options the daemon
/// passes when it opens the window) are not public.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicCall {
    /// `kestic`: opens the window.
    Window,
    /// `kestic daemon`: starts the background service.
    Daemon,
    /// `kestic --version`: prints the version.
    Version,
}

impl PublicCall {
    /// Every public call, in the order the usage lists them.
    pub const ALL: [Self; 3] = [Self::Window, Self::Daemon, Self::Version];

    /// The call as the user types it.
    pub fn command_line(self) -> &'static str {
        match self {
            Self::Window => CliCall::Window.command_line(),
            Self::Daemon => CliCall::Daemon.command_line(),
            Self::Version => CliCall::Version.command_line(),
        }
    }

    /// The word a typed argument is compared with, without dashes; none for the bare `kestic`.
    fn word(self) -> Option<&'static str> {
        match self {
            Self::Window => None,
            Self::Daemon => Some("daemon"),
            Self::Version => Some("version"),
        }
    }
}

/// The options one mode of `kestic` accepts: flags stand alone, valued options take the next
/// argument as their value, and an argument that starts with one of `prefixed` carries its value
/// after `=`. An option spelled with one dash (`-style`, as Qt names its options) also matches
/// with two (`--style`), as Qt reads it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArgSpec<'a> {
    pub flags: &'a [&'a str],
    pub valued: &'a [&'a str],
    pub prefixed: &'a [&'a str],
}

/// `--name` as `-name`, for matching it against Qt's one-dash options; `None` for any other
/// spelling.
fn one_dash_spelling(arg: &str) -> Option<&str> {
    arg.strip_prefix('-')
        .filter(|rest| rest.starts_with('-') && !rest.starts_with("--"))
}

/// Whether `arg` is one of `names`, also in the two-dash spelling of a one-dash name.
fn is_one_of(arg: &str, names: &[&str]) -> bool {
    let single_dash = one_dash_spelling(arg);
    names.iter().any(|name| {
        *name == arg || single_dash.is_some_and(|rest| *name == rest && !name.starts_with("--"))
    })
}

/// What an argument list asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invocation<'a> {
    /// The window, with the options that follow `kestic`.
    Window(&'a [String]),
    /// The background service, with the options that follow `kestic daemon`.
    Daemon(&'a [String]),
    /// `kestic secret …`, with the arguments after `secret`.
    Secret(&'a [String]),
    /// `kestic --version`.
    Version,
    /// `kestic --help` or `kestic -h`.
    Help,
}

/// An argument that no call of `kestic` knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnknownArgument {
    /// An argument starting with `-`.
    Option(String),
    /// Any other argument.
    Command(String),
}

impl UnknownArgument {
    /// The argument as it was typed.
    pub fn text(&self) -> &str {
        match self {
            Self::Option(text) | Self::Command(text) => text,
        }
    }

    /// The public call the argument comes close to, if any.
    pub fn suggestion(&self) -> Option<PublicCall> {
        suggestion(self.text())
    }
}

/// Sorts `args` (without the program name) into a call; `window` and `daemon` are the options of
/// those two calls. The arguments of `kestic secret` are its own business.
pub fn parse_invocation<'a>(
    args: &'a [String],
    window: &ArgSpec<'_>,
    daemon: &ArgSpec<'_>,
) -> Result<Invocation<'a>, UnknownArgument> {
    match args.first().map(String::as_str) {
        Some("daemon") => check(&args[1..], daemon).map(|()| Invocation::Daemon(&args[1..])),
        Some("secret") => match args.get(1).map(String::as_str) {
            Some("get") => Ok(Invocation::Secret(&args[1..])),
            Some(other) => Err(unknown(other)),
            None => Err(UnknownArgument::Command("secret".to_string())),
        },
        Some("--version") => match args.get(1) {
            Some(extra) => Err(unknown(extra)),
            None => Ok(Invocation::Version),
        },
        Some("--help" | "-h") => match args.get(1) {
            Some(extra) => Err(unknown(extra)),
            None => Ok(Invocation::Help),
        },
        _ => check(args, window).map(|()| Invocation::Window(args)),
    }
}

fn unknown(arg: &str) -> UnknownArgument {
    if arg.starts_with('-') {
        UnknownArgument::Option(arg.to_string())
    } else {
        UnknownArgument::Command(arg.to_string())
    }
}

/// Whether `arg` starts with one of `prefixes`, also in the two-dash spelling of a one-dash prefix.
fn has_prefix(arg: &str, prefixes: &[&str]) -> bool {
    let single_dash = one_dash_spelling(arg);
    prefixes.iter().any(|prefix| {
        arg.starts_with(prefix)
            || single_dash.is_some_and(|rest| rest.starts_with(prefix) && !prefix.starts_with("--"))
    })
}

/// What `kestic secret get` is asked for; `args` start with `get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretGet<'a> {
    /// `--help` or `-h`: the usage on stdout.
    Help,
    /// The secret `name` of the destination `destination_id`; `repo` when no name is given.
    Secret {
        destination_id: &'a str,
        name: &'a str,
    },
    /// A name that no secret of Kestic has.
    UnknownName(&'a str),
    /// No destination ID, an empty one, or more arguments than an ID and a name.
    Usage,
}

/// Sorts the arguments of `kestic secret get`.
pub fn parse_secret_get(args: &[String]) -> SecretGet<'_> {
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    match rest.as_slice() {
        ["--help" | "-h"] => SecretGet::Help,
        [id, ..] if id.is_empty() || id.starts_with('-') => SecretGet::Usage,
        [id] => SecretGet::Secret {
            destination_id: id,
            name: crate::restic::SECRET_KIND_REPO,
        },
        [_, name] if !is_secret_name(name) => SecretGet::UnknownName(name),
        [id, name] => SecretGet::Secret {
            destination_id: id,
            name,
        },
        _ => SecretGet::Usage,
    }
}

/// Whether `name` is the name of a secret Kestic keeps for a destination: `repo` (the repository
/// password), `rest`, `s3_access_key`, `s3_secret_key`, or `env_<VARIABLE>` for a secret
/// variable of a destination of another kind.
pub fn is_secret_name(name: &str) -> bool {
    use crate::destination::credentials::{
        SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY, SECRET_KIND_S3_SECRET_KEY,
    };
    use crate::destination::generic::validate_variable_name;
    [
        crate::restic::SECRET_KIND_REPO,
        SECRET_KIND_REST,
        SECRET_KIND_S3_ACCESS_KEY,
        SECRET_KIND_S3_SECRET_KEY,
    ]
    .contains(&name)
        || name
            .strip_prefix("env_")
            .is_some_and(|variable| validate_variable_name(variable).is_ok())
}

/// Checks that every argument is an option of `spec`. The argument after a valued option is its
/// value unless it starts with `-`: then it is checked as an option of its own, so a mistyped
/// option in that place is still reported.
fn check(args: &[String], spec: &ArgSpec<'_>) -> Result<(), UnknownArgument> {
    let mut rest = args.iter().peekable();
    while let Some(arg) = rest.next() {
        if is_one_of(arg, spec.valued) {
            rest.next_if(|value| !value.starts_with('-'));
        } else if !is_one_of(arg, spec.flags) && !has_prefix(arg, spec.prefixed) {
            return Err(unknown(arg));
        }
    }
    Ok(())
}

/// The public call that `typed` comes close to: the same word as `daemon` or `--version` up to a
/// few typing errors, with or without leading dashes and in any case.
pub fn suggestion(typed: &str) -> Option<PublicCall> {
    let word = typed.trim_start_matches('-').to_lowercase();
    if word.is_empty() {
        return None;
    }
    PublicCall::ALL
        .into_iter()
        .filter_map(|call| {
            let target = call.word()?;
            let distance = edit_distance(&word, target);
            // A third of the word may be mistyped: `dameon` (two) is close to `daemon`.
            (distance <= target.chars().count() / 3).then_some((distance, call))
        })
        .min_by_key(|&(distance, _)| distance)
        .map(|(_, call)| call)
}

/// The number of single characters to insert, delete or replace to turn `a` into `b`
/// (Levenshtein distance), counted in characters, not bytes.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.chars().enumerate() {
        current[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let replace = previous[j] + usize::from(ca != cb);
            current[j + 1] = replace.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests;
