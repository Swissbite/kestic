// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

const WINDOW: ArgSpec<'static> = ArgSpec {
    flags: &["--show-about", "--fix"],
    valued: &["--show-run", "-platform"],
    prefixed: &["-qmljsdebugger="],
};
const DAEMON: ArgSpec<'static> = ArgSpec {
    flags: &["--autostart"],
    valued: &[],
    prefixed: &[],
};

/// AC-M6-37-2 (a), (b): a mistyped call close to a public one gets that call as suggestion,
/// anything else none.
#[test]
fn ac_m6_37_2_suggestion_table() {
    let close = [
        ("--dameon", PublicCall::Daemon),
        ("deamon", PublicCall::Daemon),
        ("daemom", PublicCall::Daemon),
        ("--daemon", PublicCall::Daemon),
        ("Daemon", PublicCall::Daemon),
        ("demon", PublicCall::Daemon),
        ("--verison", PublicCall::Version),
        ("-version", PublicCall::Version),
        ("version", PublicCall::Version),
        ("--versoin", PublicCall::Version),
    ];
    for (typed, call) in close {
        assert_eq!(suggestion(typed), Some(call), "(a) {typed}");
    }
    let far = [
        "--frobnicate",
        "x",
        "-d",
        "--simulate-status",
        "secret",
        "--help",
        "",
        "--",
    ];
    for typed in far {
        assert_eq!(suggestion(typed), None, "(b) {typed}");
    }
}

/// AC-M6-37-2 (c): the distance is computed here, by characters.
#[test]
fn ac_m6_37_2_c_own_edit_distance() {
    let table = [
        ("", "", 0),
        ("daemon", "daemon", 0),
        ("dameon", "daemon", 2),
        ("demon", "daemon", 1),
        ("kitten", "sitting", 3),
        ("", "abc", 3),
        ("abc", "", 3),
        ("äöü", "aöü", 1),
    ];
    for (a, b, distance) in table {
        assert_eq!(edit_distance(a, b), distance, "(c) {a} → {b}");
        assert_eq!(edit_distance(b, a), distance, "(c) {b} → {a}");
    }
}

/// AC-M6-37-2 (c): neither `core` nor the GUI pulls in a crate for string similarity.
#[test]
fn ac_m6_37_2_c_no_similarity_crate() {
    let crates = [
        "strsim",
        "levenshtein",
        "edit-distance",
        "textdistance",
        "triple_accel",
    ];
    for manifest in ["Cargo.toml", "../gui/Cargo.toml"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(manifest);
        let text = std::fs::read_to_string(&path).expect("read manifest");
        let table: toml::Table = text.parse().expect("parse manifest");
        for section in ["dependencies", "build-dependencies"] {
            let Some(deps) = table.get(section).and_then(toml::Value::as_table) else {
                continue;
            };
            for name in crates {
                assert!(
                    !deps.contains_key(name),
                    "(c) {} [{section}] lists {name}",
                    path.display()
                );
            }
        }
    }
}

/// AC-M6-37-3: the public calls are `kestic`, `kestic daemon` and `kestic --version`, (b) and no
/// internal one.
#[test]
fn ac_m6_37_3_public_calls_only() {
    let lines: Vec<&str> = PublicCall::ALL.iter().map(|c| c.command_line()).collect();
    assert_eq!(
        lines,
        ["kestic", "kestic daemon", "kestic --version"],
        "(a)"
    );
    assert!(lines.iter().all(|l| !l.contains("secret")), "(b) {lines:?}");
}

/// AC-M6-37-1 (d): an unknown argument keeps its text and its kind.
#[test]
fn ac_m6_37_1_unknown_option_and_command() {
    let typo = args(&["--dameon"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("--dameon".into())),
        "option"
    );
    let typo = args(&["deamon"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Command("deamon".into())),
        "command"
    );
    let typo = args(&["daemon", "--autstart"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("--autstart".into())),
        "daemon option"
    );
    let typo = args(&["--show-about", "--dameon"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("--dameon".into())),
        "after a known option"
    );
    let typo = args(&["--version", "daemon"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Command("daemon".into())),
        "after --version"
    );
    let typo = args(&["--autostart"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("--autostart".into())),
        "a daemon option is unknown to the window"
    );
    let typo = args(&["--show-run", "--dameon"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("--dameon".into())),
        "an option in the place of a value"
    );
    let typo = args(&["secret", "bogus"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Command("bogus".into())),
        "secret without get"
    );
    let typo = args(&["secret"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Command("secret".into())),
        "secret alone"
    );
    let typo = args(&["---platform", "offscreen"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("---platform".into())),
        "three dashes"
    );
    let typo = args(&["-show-about"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("-show-about".into())),
        "a two-dash option with one dash"
    );
    let typo = args(&["---qmljsdebugger=port:1234"]);
    assert_eq!(
        parse_invocation(&typo, &WINDOW, &DAEMON),
        Err(UnknownArgument::Option("---qmljsdebugger=port:1234".into())),
        "three dashes before a prefixed option"
    );
}

/// AC-M6-37-4 (a): the known calls keep their meaning; a valued option takes the next argument
/// as its value, `secret get` passes its arguments on unchecked, and Qt's own options (one or two
/// dashes, or with `=`) stay accepted by the window.
#[test]
fn ac_m6_37_4_a_known_calls() {
    let none = args(&[]);
    assert_eq!(
        parse_invocation(&none, &WINDOW, &DAEMON),
        Ok(Invocation::Window(&none))
    );
    let window = args(&["--show-run", "r1", "--fix", "--show-about"]);
    assert_eq!(
        parse_invocation(&window, &WINDOW, &DAEMON),
        Ok(Invocation::Window(&window))
    );
    let daemon = args(&["daemon", "--autostart"]);
    assert_eq!(
        parse_invocation(&daemon, &WINDOW, &DAEMON),
        Ok(Invocation::Daemon(&daemon[1..]))
    );
    let secret = args(&["secret", "get", "k7m2q9xa", "--whatever"]);
    assert_eq!(
        parse_invocation(&secret, &WINDOW, &DAEMON),
        Ok(Invocation::Secret(&secret[1..]))
    );
    for qt in [
        args(&["-platform", "offscreen", "--show-about"]),
        args(&["--platform", "offscreen"]),
        args(&["-qmljsdebugger=port:1234"]),
        args(&["--qmljsdebugger=port:1234"]),
    ] {
        assert_eq!(
            parse_invocation(&qt, &WINDOW, &DAEMON),
            Ok(Invocation::Window(&qt)),
            "{qt:?}"
        );
    }
    let version = args(&["--version"]);
    assert_eq!(
        parse_invocation(&version, &WINDOW, &DAEMON),
        Ok(Invocation::Version)
    );
}

/// The suggestion of an unknown argument is the one of its text.
#[test]
fn unknown_argument_suggests_by_its_text() {
    assert_eq!(
        UnknownArgument::Option("--dameon".into()).suggestion(),
        Some(PublicCall::Daemon)
    );
    assert_eq!(UnknownArgument::Command("frob".into()).suggestion(), None);
}

/// AC-M6-60-4: `kestic secret get` (a) shows its help for `--help` and `-h`, (b) reports a name
/// no secret of Kestic has, and (c) reads every known name, `repo` without one; a call without
/// an ID or with too many arguments is a wrong call.
#[test]
fn ac_m6_60_4_secret_get_arguments() {
    assert_eq!(
        parse_secret_get(&args(&["get", "--help"])),
        SecretGet::Help,
        "(a) --help"
    );
    assert_eq!(
        parse_secret_get(&args(&["get", "-h"])),
        SecretGet::Help,
        "(a) -h"
    );
    for name in [
        "password",
        "REST",
        "env_",
        "env_lower",
        "env_PATH",
        "s3_key",
        "",
    ] {
        assert_eq!(
            parse_secret_get(&args(&["get", "k7m2q9xa", name])),
            SecretGet::UnknownName(name),
            "(b) unknown name {name:?}"
        );
    }
    assert_eq!(
        parse_secret_get(&args(&["get", "k7m2q9xa"])),
        SecretGet::Secret {
            destination_id: "k7m2q9xa",
            name: "repo"
        },
        "(c) no name reads the repository password"
    );
    for name in [
        "repo",
        "rest",
        "s3_access_key",
        "s3_secret_key",
        "env_B2_ACCOUNT_KEY",
        "env_AZURE_ACCOUNT_SAS",
    ] {
        assert_eq!(
            parse_secret_get(&args(&["get", "k7m2q9xa", name])),
            SecretGet::Secret {
                destination_id: "k7m2q9xa",
                name
            },
            "(c) known name {name}"
        );
    }
    for wrong in [
        &["get"][..],
        &["get", ""],
        &["get", "--verbose"],
        &["get", "k7m2q9xa", "rest", "extra"],
    ] {
        assert_eq!(
            parse_secret_get(&args(wrong)),
            SecretGet::Usage,
            "wrong call {wrong:?}"
        );
    }
}

/// AC-M6-13-8 (b), (e): one table in `core` lists every known call from AC-M6-37-4 and
/// `kestic --help` with a single-line description, and `parse_invocation` accepts `--help` / `-h`.
#[test]
fn ac_m6_13_8_e_cli_call_table_and_help_invocation() {
    let calls: Vec<&str> = CliCall::ALL.iter().map(|c| c.command_line()).collect();
    for required in [
        "kestic",
        "kestic daemon",
        "kestic daemon --autostart",
        "kestic --version",
        "kestic --help",
        "kestic secret get <destination-id>",
    ] {
        assert!(
            calls.iter().any(|c| c.contains(required)),
            "(b) missing call {required} in {calls:?}"
        );
    }
    for call in CliCall::ALL {
        let desc = call.description_en();
        assert!(!desc.is_empty(), "(e) empty description for {call:?}");
        assert!(
            !desc.contains('\n'),
            "(b) multi-line description for {call:?}: {desc}"
        );
    }
    let help = args(&["--help"]);
    assert_eq!(
        parse_invocation(&help, &WINDOW, &DAEMON),
        Ok(Invocation::Help),
        "--help"
    );
    let short_help = args(&["-h"]);
    assert_eq!(
        parse_invocation(&short_help, &WINDOW, &DAEMON),
        Ok(Invocation::Help),
        "-h"
    );
    let extra = args(&["--help", "extra"]);
    assert_eq!(
        parse_invocation(&extra, &WINDOW, &DAEMON),
        Err(UnknownArgument::Command("extra".into())),
        "--help with extra arg"
    );
}

/// AC-M6-13-4 (b), (c): the man page is built from `CliCall::ALL` and `EXIT_CODES` and names
/// every call, `kestic secret get` arguments/names, and every exit code.
#[test]
fn ac_m6_13_4_b_and_c_man_page_from_core_table() {
    let page = render_man_page("0.6.0");
    assert!(page.contains(".TH KESTIC 1"), "man header");
    for call in CliCall::ALL {
        assert!(
            page.contains(call.command_line()),
            "(c) missing call {} in man page",
            call.command_line()
        );
        assert!(
            page.contains(call.description_en()),
            "(b) missing description for {} in man page",
            call.command_line()
        );
    }
    for (code, desc) in EXIT_CODES {
        assert!(
            page.contains(&code.to_string()) && page.contains(desc),
            "(c) missing exit code {code} in man page"
        );
    }
    for name in ["repo", "rest", "s3_access_key", "s3_secret_key", "env_"] {
        assert!(
            page.contains(name),
            "man page should document secret name {name}"
        );
    }
}

/// AC-M9-389-5 (b): the German man page is built from `CliCall::ALL` and `EXIT_CODES_DE` in
/// standard German (`ß`) and names every call, `kestic secret get` arguments/names, every exit
/// code, and `ACCESSIBILITY.md`.
#[test]
fn ac_m9_389_5_b_german_man_page_from_core_table() {
    let page = render_man_page_de("0.8.0");
    assert!(page.contains(".TH KESTIC 1"), "man header");
    for section in [
        ".SH BEZEICHNUNG",
        ".SH ÜBERSICHT",
        ".SH BESCHREIBUNG",
        ".SH BEFEHLE",
        ".SH GEHEIMNISABRUF",
        ".SH EXIT-STATUS",
        ".SH SIEHE AUCH",
    ] {
        assert!(
            page.contains(section),
            "(b) missing German section {section}"
        );
    }
    for english_section in [
        ".SH NAME",
        ".SH SYNOPSIS",
        ".SH DESCRIPTION",
        ".SH COMMANDS",
        ".SH SECRET RETRIEVAL",
        ".SH EXIT STATUS",
        ".SH SEE ALSO",
    ] {
        assert!(
            !page.contains(english_section),
            "(b) German man page leaked English section {english_section}"
        );
    }
    for call in CliCall::ALL {
        assert!(
            page.contains(call.command_line()),
            "(b) missing call {} in German man page",
            call.command_line()
        );
        let desc = call.description_de();
        assert!(
            !desc.is_empty() && !desc.contains('\n'),
            "(b) description_de for {} must be single non-empty line",
            call.command_line()
        );
        assert!(
            page.contains(desc),
            "(b) missing German description for {} in German man page",
            call.command_line()
        );
    }
    assert_eq!(
        EXIT_CODES_DE.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        EXIT_CODES.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        "(b) EXIT_CODES_DE must cover exact same exit codes as EXIT_CODES"
    );
    for (code, desc) in EXIT_CODES_DE {
        assert!(
            page.contains(&code.to_string()) && page.contains(desc),
            "(b) missing German exit code {code} in man page"
        );
    }
    for name in ["repo", "rest", "s3_access_key", "s3_secret_key", "env_"] {
        assert!(
            page.contains(name),
            "German man page should document secret name {name}"
        );
    }
    assert!(
        page.contains("ACCESSIBILITY.md"),
        "German man page must link ACCESSIBILITY.md"
    );
    assert!(
        page.contains('ß'),
        "German man page must use standard German orthography with ß"
    );
    assert!(
        page.contains("native Backup-Verwaltung"),
        "(b) German man page must describe Kestic as native Backup-Verwaltung"
    );
    assert!(
        page.contains("Backup-Passwort"),
        "(b) German man page must use glossary term Backup-Passwort"
    );
    assert!(
        !page.contains("GEHEIMNIS-ABRUF") && !page.contains("Repository-Passwort"),
        "(b) German man page must not use old heading or non-glossary password term"
    );
}
