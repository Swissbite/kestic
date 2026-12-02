// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `command_line` (kept in their own file, NFR-12 file size).

use super::*;
use kestic_core::cli::{Invocation, parse_invocation};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

/// AC-M6-37-2 (a), (b): the message names the suggestion only when one is close.
#[test]
fn ac_m6_37_2_message_with_and_without_suggestion() {
    let close = unknown_argument_text(&UnknownArgument::Option("--dameon".into()));
    assert!(
        close.lines().any(|l| l == "Did you mean: kestic daemon"),
        "(a) {close}"
    );
    let far = unknown_argument_text(&UnknownArgument::Option("--frobnicate".into()));
    assert!(!far.contains("Did you mean"), "(b) {far}");
}

/// AC-M6-37-1 (d) and AC-M6-37-3: the message names the unknown argument, (a) lists the public
/// calls and (b) no internal one.
#[test]
fn ac_m6_37_3_message_lists_public_calls_only() {
    let text = unknown_argument_text(&UnknownArgument::Command("deamon".into()));
    assert_eq!(
        text.lines().next(),
        Some("Unknown command ‘deamon’."),
        "AC-M6-37-1 (d)"
    );
    let usage: Vec<&str> = text
        .lines()
        .skip_while(|l| *l != "Usage:")
        .skip(1)
        .map(|l| l.trim_start().split("  ").next().unwrap_or_default())
        .collect();
    assert_eq!(
        usage,
        ["kestic", "kestic daemon", "kestic --version"],
        "(a) {text}"
    );
    assert!(!text.contains("secret"), "(b) {text}");
}

/// AC-M6-37-4 (a): every way the background service opens the window stays known.
#[test]
fn ac_m6_37_4_a_options_of_the_background_service_known() {
    let calls = [
        vec!["--show-restore"],
        vec!["--show-about"],
        vec!["--confirm-quit"],
        vec!["--show-run", "r1"],
        vec!["--show-run", "r1", "--fix"],
        vec!["--show-backup", "b1"],
    ];
    for call in calls {
        let call = args(&call);
        assert_eq!(
            parse_invocation(&call, &WINDOW, &DAEMON),
            Ok(Invocation::Window(&call)),
            "{call:?}"
        );
    }
    let autostart = args(&["daemon", "--autostart"]);
    assert_eq!(
        parse_invocation(&autostart, &WINDOW, &DAEMON),
        Ok(Invocation::Daemon(&autostart[1..])),
        "autostart"
    );
}
