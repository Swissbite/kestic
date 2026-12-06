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

/// AC-M6-37-4 (a): Qt's own options, which KDE's session restore passes too, stay known to the
/// window.
#[test]
fn ac_m6_37_4_a_qt_options_known() {
    let calls = [
        vec![
            "-session",
            "10c2a8f9e1000174836640000000019250010_1764633600_57240",
        ],
        vec!["-platform", "offscreen"],
        vec!["--platform", "offscreen"],
        vec!["-style", "Breeze", "-reverse"],
        vec!["-style=Breeze"],
        vec!["--style=Breeze"],
        vec!["--stylesheet=/tmp/kestic.qss"],
        vec!["--qmljsdebugger=port:3768"],
        vec!["-qmljsdebugger=port:3768,block"],
    ];
    for call in calls {
        let call = args(&call);
        assert_eq!(
            parse_invocation(&call, &WINDOW, &DAEMON),
            Ok(Invocation::Window(&call)),
            "{call:?}"
        );
    }
}

/// AC-M6-37-1 (d): the message names the argument with its control characters escaped.
#[test]
fn ac_m6_37_1_d_control_characters_escaped() {
    let text = unknown_argument_text(&UnknownArgument::Option("--x\u{1b}[2J\n".into()));
    assert_eq!(
        text.lines().next(),
        Some("Unknown option ‘--x\\u{1b}[2J\\n’."),
        "(d) {text}"
    );
}

/// AC-M6-13-8 (b), (e): `help_text()` lists every call of `CliCall::ALL` with its description.
#[test]
fn ac_m6_13_8_help_text_matches_core_table() {
    let text = help_text();
    for call in CliCall::ALL {
        let line = text
            .lines()
            .find(|l| l.trim_start().starts_with(call.command_line()))
            .unwrap_or_else(|| panic!("missing {} in:\n{text}", call.command_line()));
        assert!(
            line.contains(call.description_en()),
            "description mismatch for {} in line: {line}",
            call.command_line()
        );
    }
}
