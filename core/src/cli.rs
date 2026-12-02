// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The command line of `kestic`: which call an argument list is, the public calls a user may
//! type, and a suggestion for a mistyped call.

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
            Self::Window => "kestic",
            Self::Daemon => "kestic daemon",
            Self::Version => "kestic --version",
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
pub fn edit_distance(a: &str, b: &str) -> usize {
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
#[path = "cli_tests.rs"]
mod tests;
