// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// M6-S20 (AC-M6-20-3): ssh's line that the server refused the SFTP subsystem counts only as
/// ssh's last line; a banner with the same words before ssh's own reason does not.
#[test]
fn m6_20_refused_subsystem_is_sshs_last_line() {
    let refused = "subprocess ssh: subsystem request failed on channel 0\n\
                   Fatal: unable to open repository: unable to start the sftp session";
    assert_eq!(
        sftp_subsystem_refused(refused).as_deref(),
        Some("subprocess ssh: subsystem request failed on channel 0")
    );
    assert_eq!(
        ssh_failure(refused),
        Some(SshFailure::SubsystemRefused(
            "subprocess ssh: subsystem request failed on channel 0".to_string()
        ))
    );
    let banner = "subprocess ssh: Note: subsystem request failed on channel 0 is rare\n\
                  subprocess ssh: anna@h: Permission denied (publickey).";
    assert_eq!(sftp_subsystem_refused(banner), None);
    assert!(matches!(
        ssh_failure(banner),
        Some(SshFailure::KeyRejected(_))
    ));
    assert_eq!(sftp_subsystem_refused("Fatal: connection refused"), None);
    let banner_before_drop = "subprocess ssh: subsystem request failed on channel 0\n\
                              Fatal: connection reset by peer";
    assert_eq!(sftp_subsystem_refused(banner_before_drop), None);
    assert_eq!(ssh_failure(banner_before_drop), None);
}

/// Issue #481 (#481-1): SFTP host validation accepts valid IDN domains alongside ASCII
/// host names, `~/.ssh/config` aliases, IPv4 and IPv6, and rejects malformed, overlong,
/// invisible-format and confusable inputs.
#[test]
fn issue_481_idn_host_validation_accepts_valid_and_rejects_invalid() {
    // (a) Valid IDN domains (including mixed case, trimmed spaces, NFD umlauts and RTL).
    for ok in [
        "synology.däster.ch",
        "Synology.DÄSTER.ch",
        "  synology.däster.ch  ",
        "synology.da\u{0308}ster.ch",
        "da\u{0308}.ch",
        "büro.münchen.example",
        "ö-bank.ch",
        "日本語.example",
        "مثال.إختبار",
        "מבחן.example",
    ] {
        assert!(is_valid_host(ok), "(a) IDN host {ok:?} rejected");
        assert!(
            validate(ok, 22, "anna", "/srv/backup").is_ok(),
            "(a) validate rejected {ok:?}"
        );
    }

    // (b) Preserved ASCII host names, ~/.ssh/config aliases, IPv4 and IPv6.
    for ok in [
        "nas.local",
        "synology.xn--dster-gra.ch",
        "my_nas",
        "My_NAS",
        "192.168.1.10",
        "::1",
        "[::1]",
        "fe80::1",
        "[fe80::1]",
    ] {
        assert!(is_valid_host(ok), "(b) host {ok:?} rejected");
    }

    // (c) Rejected invalid, overlong, invisible-format and confusable hosts.
    // 5 labels of 44*'a' + 'ä' = 234 UTF-8 bytes (< 253), but 264 bytes in Punycode (> 253).
    let label = format!("{}ä", "a".repeat(44));
    let overlong_idn = [label.as_str(); 5].join(".");
    assert!(overlong_idn.len() <= 253, "precondition: UTF-8 fits 253");
    // Single IDN label of 57*'a' + 'ä' = 59 UTF-8 bytes, but 65 bytes in Punycode (> 63).
    let overlong_idn_label = format!("{}ä.ch", "a".repeat(57));
    let overlong_ascii = "a".repeat(254);
    let overlong_ascii_label = format!("{}.ch", "a".repeat(64));

    for bad in [
        "",
        "   ",
        "-oProxyCommand=x",
        "-däster.ch",
        "synology.-däster.ch",
        "synology.\u{FF0D}däster.ch",
        "däster-.ch",
        "däster\u{FF0D}.ch",
        "synology-.däster.ch",
        ".nas.local",
        ".däster.ch",
        "nas local",
        "synology däster.ch",
        "synology\tdäster.ch",
        "synology\ndäster.ch",
        "synology.däster.ch:22",
        "synology.däster.ch/path",
        "anna@synology.däster.ch",
        "synology.däster.ch?x=1",
        "synology.däster.ch#frag",
        "synology%2edäster.ch",
        "a..b",
        "synology..däster.ch",
        "synology\u{3002}\u{3002}däster.ch",
        "nas\u{0000}.local",
        "synology\u{0007}.däster.ch",
        "synology\u{00AD}.däster.ch",
        "synology\u{17B4}.däster.ch",
        "synology\u{180B}.däster.ch",
        "synology\u{180C}.däster.ch",
        "synology\u{200B}.däster.ch",
        "\u{200B}synology.däster.ch",
        "synology\u{200C}.däster.ch",
        "synology\u{200D}.däster.ch",
        "synology\u{200E}.däster.ch",
        "synology\u{200F}.däster.ch",
        "synology\u{2060}.däster.ch",
        "synology\u{E0100}.däster.ch",
        "nas\u{E0100}.local",
        "synology.däster.ch\u{FEFF}",
        "\u{FEFF}nas.local",
        "synology\u{00A0}däster.ch",
        "\u{FF0D}v",
        "\u{FF0D}däster.ch",
        "\u{FF0E}däster.ch",
        "\u{3002}däster.ch",
        "a\u{FF0F}b",
        "a\u{FF1A}b",
        "a\u{FF20}b",
        "a\u{FF1B}id",
        "a\u{FF04}b",
        "\u{FF11}\u{FF12}\u{FF17}.\u{FF10}.\u{FF10}.\u{FF11}",
        overlong_idn.as_str(),
        overlong_idn_label.as_str(),
        overlong_ascii.as_str(),
        overlong_ascii_label.as_str(),
    ] {
        assert!(!is_valid_host(bad), "(c) invalid host {bad:?} accepted");
        assert!(
            validate(bad, 22, "anna", "/srv/backup").is_err(),
            "(c) validate accepted {bad:?}"
        );
    }
}

/// Issue #481 (#481-2): `ssh_host`, `sftp_ssh_args` and `repository_uri` normalize IDN
/// domains to ASCII Punycode while preserving ASCII aliases/IPv6, and `display_location`
/// keeps the readable host entered by the user.
#[test]
fn issue_481_idn_host_normalizes_for_ssh_and_uri_while_display_stays_readable() {
    // (a) ssh_host normalizes IDN to Punycode, keeps ASCII alias case, strips IPv6 brackets.
    assert_eq!(ssh_host("synology.däster.ch"), "synology.xn--dster-gra.ch");
    assert_eq!(
        ssh_host("  Synology.DÄSTER.ch  "),
        "synology.xn--dster-gra.ch"
    );
    assert_eq!(ssh_host("مثال.إختبار"), "xn--mgbh0fb.xn--kgbechtv");
    assert_eq!(ssh_host("מבחן.example"), "xn--5dbmtg.example");
    assert_eq!(ssh_host("My_NAS"), "My_NAS");
    assert_eq!(ssh_host("[::1]"), "::1");

    // (b) sftp_ssh_args passes the Punycode host after `--`.
    let paths = KnownHostsPaths {
        kestic: PathBuf::from("/tmp/kestic/known_hosts"),
        user: PathBuf::from("/tmp/user/known_hosts"),
        system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
        ssh_config: None,
    };
    let args = sftp_ssh_args("synology.däster.ch", 22, "anna", &paths);
    assert_eq!(
        &args[args.len() - 3..],
        &["--", "synology.xn--dster-gra.ch", "sftp"],
        "(b) ssh args pass Punycode host"
    );

    // (c) repository_uri embeds ASCII Punycode.
    assert_eq!(
        repository_uri("synology.däster.ch", 22, "anna", "/srv/backup"),
        "sftp://anna@synology.xn--dster-gra.ch:22//srv/backup"
    );
    assert_eq!(
        repository_uri("my_nas", 2222, "anna", "backup"),
        "sftp://anna@my_nas:2222/backup"
    );

    // (d) display_location keeps readable Unicode host (consistent with REST and S3).
    assert_eq!(
        display_location("synology.däster.ch", 22, "anna", "/srv/backup"),
        "anna@synology.däster.ch:/srv/backup"
    );
    assert_eq!(
        display_location("synology.däster.ch", 2222, "anna", "/srv/backup"),
        "anna@synology.däster.ch:2222:/srv/backup"
    );
    assert_eq!(
        display_location("::1", 22, "anna", "/srv/backup"),
        "anna@[::1]:/srv/backup"
    );
}

/// Issue #481 (#481-3): `location_key` and `DestinationKind::same_location` equate Unicode
/// IDN hosts with their ASCII Punycode form.
#[test]
fn issue_481_idn_and_punycode_share_location_key_and_same_location() {
    use crate::model::DestinationKind;

    let unicode_key = location_key("synology.däster.ch", 22, "anna", "/srv/repo");
    let mixed_key = location_key("Synology.DÄSTER.ch", 22, "anna", "/srv/repo");
    let puny_key = location_key("synology.xn--dster-gra.ch", 22, "anna", "/srv/repo");
    let upper_puny_key = location_key("SYNOLOGY.XN--DSTER-GRA.CH", 22, "anna", "/srv/repo");
    assert_eq!(
        unicode_key,
        "sftp:anna@synology.xn--dster-gra.ch:22//srv/repo"
    );
    assert_eq!(unicode_key, mixed_key);
    assert_eq!(unicode_key, puny_key);
    assert_eq!(unicode_key, upper_puny_key);

    let unicode_dest = DestinationKind::Sftp {
        host: "synology.däster.ch".to_string(),
        port: 22,
        user: "anna".to_string(),
        path: "/srv/repo".to_string(),
    };
    let puny_dest = DestinationKind::Sftp {
        host: "synology.xn--dster-gra.ch".to_string(),
        port: 22,
        user: "anna".to_string(),
        path: "/srv/repo/".to_string(),
    };
    assert!(unicode_dest.same_location(&puny_dest));
}

#[test]
fn absolute_and_relative_paths_become_the_sftp_url_restic_reads() {
    assert_eq!(
        repository_uri("nas.local", 22, "anna", "/srv/backup"),
        "sftp://anna@nas.local:22//srv/backup"
    );
    assert_eq!(
        repository_uri("nas.local", 2222, "anna", "backup/laptop"),
        "sftp://anna@nas.local:2222/backup/laptop"
    );
    assert_eq!(
        repository_uri("::1", 22, "anna", "/srv/Backup Daten/#1"),
        "sftp://anna@[::1]:22//srv/Backup%20Daten/%231"
    );
}

#[test]
fn the_same_folder_is_the_same_location() {
    let key = |path| location_key("NAS.local", 22, "anna", path);
    assert_eq!(key("/srv/repo"), key("/srv//repo/"));
    assert_eq!(key("/srv/repo"), key("/srv/./repo"));
    assert_ne!(
        key("/srv/repo"),
        key("srv/repo"),
        "relative to the home folder"
    );
    assert_eq!(
        key("/srv/repo"),
        location_key("nas.local", 22, "anna", "/srv/repo")
    );
}

/// M5-S01: ssh puts the user name into the commands of the user's configuration (`%r`),
/// which `ssh -G` already runs: only letters, digits, `.`, `_` and `-` pass.
#[test]
fn m5_01_user_names_with_shell_characters_are_refused() {
    for user in [
        "anna;id",
        "a$(id)",
        "a`id`",
        "a|b",
        "a&b",
        "a>b",
        "a<b",
        "a*",
        "a?",
        "a%r",
        "a'b",
        "a\"b",
        "a\\b",
        "a b",
        "a@b",
        "a:b",
        "a/b",
        "a\tb",
        "-oProxyCommand",
        "a!b",
        "a#b",
        "a~b",
        "a½",
        "a²",
        "a①",
        "a٣",
        "a=b",
        "a+b",
        "a(b)",
    ] {
        assert!(
            validate("nas.local", 22, user, "/srv/repo").is_err(),
            "{user:?} accepted"
        );
    }
    for user in [
        "anna",
        "anna.muster",
        "backup_user",
        "web-01",
        "jörg",
        "Anna2",
    ] {
        assert!(
            validate("nas.local", 22, user, "/srv/repo").is_ok(),
            "{user:?} refused"
        );
    }
}

/// M5-S01: host key markers and lines of ssh count only for an SFTP destination; Kestic's
/// own text only at the start of the message, a line of ssh only at the start of a line. A
/// file name or a server text with the same words is no host key or login failure.
#[test]
fn m5_01_host_key_markers_count_only_where_kestic_or_ssh_wrote_them() {
    use crate::restic::{ResticFailureKind, Transport, classify_exit_for};
    let kind = |transport, text: &str| classify_exit_for(transport, 1, None, Vec::new(), text).kind;
    let is_host_key = |kind: &ResticFailureKind| {
        matches!(
            kind,
            ResticFailureKind::HostKeyUnknown | ResticFailureKind::HostKeyChanged
        )
    };
    for name in [
        "unknown ssh host key of x",
        "ssh host key changed; the old entry is in x",
        "subprocess ssh: host key verification failed",
        "subprocess ssh: Host key for x has changed and you have requested strict checking",
    ] {
        for text in [
            format!(
                "ignoring error for /home/u/Downloads/{name}: permission denied\nFatal: There were 1 errors"
            ),
            format!("a: {name}"),
            format!("Fatal: unable to open /srv/a: {name}"),
        ] {
            for transport in [Transport::Sftp, Transport::Other] {
                let found = kind(transport, &text);
                assert!(!is_host_key(&found), "{transport:?} {text:?}: {found:?}");
            }
        }
    }

    let unknown = "unknown SSH host key of [127.0.0.1]:2222 (Unknown server)";
    assert_eq!(
        kind(Transport::Sftp, unknown),
        ResticFailureKind::HostKeyUnknown
    );
    assert!(!is_host_key(&kind(Transport::Other, unknown)));
    let changed = "SSH host key changed; the old entry is in /home/u/.ssh/known_hosts \
                   (The server identifies itself differently than before)";
    assert_eq!(
        kind(Transport::Sftp, changed),
        ResticFailureKind::HostKeyChanged
    );
    assert!(!is_host_key(&kind(Transport::Other, changed)));

    let not_started = "Fatal: unable to open repository at sftp://u@h:22//r: unable to start \
                       the sftp session, error: error receiving version packet from server: \
                       server unexpectedly closed connection: unexpected EOF";
    let refused = format!(
        "subprocess ssh: No ED25519 host key is known for [127.0.0.1]:2222\n\
         subprocess ssh: Host key verification failed.\n{not_started}"
    );
    let refused = refused.as_str();
    assert_eq!(
        kind(Transport::Sftp, refused),
        ResticFailureKind::HostKeyUnknown
    );
    assert!(!is_host_key(&kind(Transport::Other, refused)));

    // ssh's login error, from a server banner or a file name.
    let rejected = format!("subprocess ssh: anna@h: Permission denied (publickey).\n{not_started}");
    let rejected = rejected.as_str();
    assert_eq!(
        kind(Transport::Sftp, rejected),
        ResticFailureKind::BackendAuthFailed
    );
    assert_ne!(
        kind(Transport::Other, rejected),
        ResticFailureKind::BackendAuthFailed
    );
    let file = "error: open /home/u/Permission denied (publickey).txt: no such file";
    for transport in [Transport::Sftp, Transport::Other] {
        assert_ne!(
            kind(transport, file),
            ResticFailureKind::BackendAuthFailed,
            "{transport:?}"
        );
    }
    // A banner is shown with the same prefix, before ssh's own reason.
    let banner = format!(
        "subprocess ssh: Welcome\n\
         subprocess ssh: Host key verification failed.\n\
         subprocess ssh: anna@h: Permission denied (publickey).\n{not_started}"
    );
    let banner = banner.as_str();
    assert_eq!(
        kind(Transport::Sftp, banner),
        ResticFailureKind::BackendAuthFailed
    );
    assert!(matches!(
        ssh_failure(banner),
        Some(SshFailure::KeyRejected(_))
    ));
    // A stored summary of any refused login reads back as one.
    assert_eq!(
        kind(
            Transport::Sftp,
            "subprocess ssh: u@h: Permission denied (password). (Login to the destination failed)"
        ),
        ResticFailureKind::BackendAuthFailed
    );
    // restic's JSON error lines carry file names, not restic's own message.
    let named = classify_exit_for(
        Transport::Sftp,
        1,
        Some("Fatal: unable to save snapshot: no space left on device"),
        Vec::new(),
        "subprocess ssh: Host key verification failed.\n\
         {\"message_type\":\"error\",\"item\":\"/home/u/unable to start the sftp session\"}",
    )
    .kind;
    assert!(!is_host_key(&named), "{named:?}");
    // A banner that also names the session start is no ssh failure either.
    for swap in [false, true] {
        let (first, second) = if swap {
            (
                "Host key verification failed.",
                "Permission denied (publickey).",
            )
        } else {
            (
                "Permission denied (publickey).",
                "Host key verification failed.",
            )
        };
        let stderr = format!(
            "subprocess ssh: Welcome\nsubprocess ssh: {first}\nsubprocess ssh: {second}\n\
             subprocess ssh: Fatal: unable to start the sftp session"
        );
        for msg in [
            Some(
                "Fatal: create repository at sftp://u@h:22//r failed: MkdirAll /r/index: file does not exist",
            ),
            None,
        ] {
            let found = classify_exit_for(Transport::Sftp, 1, msg, Vec::new(), &stderr).kind;
            assert!(!is_host_key(&found), "{msg:?}: {found:?}");
            assert_ne!(found, ResticFailureKind::BackendAuthFailed, "{msg:?}");
        }
    }
    // After a login, a banner names no failure, whatever restic fails at later.
    for fatal in [
        "Fatal: create repository at sftp://u@h:22//r failed: config file already exists",
        "Fatal: unable to save snapshot: no space left on device",
    ] {
        let logged_in = format!(
            "subprocess ssh: Welcome Permission denied (publickey).\n\
             subprocess ssh: Host key verification failed.\n{fatal}"
        );
        let found = kind(Transport::Sftp, &logged_in);
        assert!(!is_host_key(&found), "{fatal}: {found:?}");
        assert_ne!(found, ResticFailureKind::BackendAuthFailed, "{fatal}");
    }
}

/// M5-S01: a file name with line breaks in one of restic's error lines can look like ssh's
/// lines and restic's message that the SFTP session never started; restic's own message
/// ends its output, so such lines name no host key or login failure.
#[test]
fn m5_01_file_names_with_line_breaks_name_no_ssh_failure() {
    use crate::restic::{ResticFailureKind, Transport, classify_exit_for};
    for ssh_line in [
        "Host key verification failed.",
        "Host key for h has changed and you have requested strict checking.",
        "anna@h: Permission denied (publickey).",
    ] {
        let name = format!(
            "/home/u/x\nsubprocess ssh: {ssh_line}\n\
             Fatal: unable to open repository: unable to start the sftp session"
        );
        let stderr = format!(
            "ignoring error for {name}: permission denied\n\
             Fatal: unable to save snapshot: no space left on device\n"
        );
        let found = classify_exit_for(Transport::Sftp, 1, None, Vec::new(), &stderr).kind;
        assert!(
            !matches!(
                found,
                ResticFailureKind::HostKeyUnknown
                    | ResticFailureKind::HostKeyChanged
                    | ResticFailureKind::BackendAuthFailed
            ),
            "{ssh_line}: {found:?}"
        );
    }
    // ssh's verdict may come after restic's own message; it still counts.
    let late = "Fatal: unable to open repository at sftp://u@h:22//r: unable to start the \
                sftp session, error: EOF\n\
                subprocess ssh: Host key verification failed.\n";
    assert_eq!(
        classify_exit_for(Transport::Sftp, 1, None, Vec::new(), late).kind,
        ResticFailureKind::HostKeyUnknown
    );
}

/// Kestic's `known_hosts` lies in the data folder of the app-managed restic, also for a
/// relative `XDG_DATA_HOME`, which the XDG rules ignore.
#[test]
fn kestic_known_hosts_lies_in_the_data_folder() {
    use std::ffi::OsStr;
    let home = OsStr::new("/home/anna");
    let paths =
        KnownHostsPaths::from_vars(Some(home), Some(OsStr::new("relative"))).expect("paths");
    assert_eq!(
        paths.kestic,
        PathBuf::from("/home/anna/.local/share/kestic/known_hosts")
    );
    assert_eq!(paths.user, PathBuf::from("/home/anna/.ssh/known_hosts"));
    let paths = KnownHostsPaths::from_vars(Some(home), Some(OsStr::new("/data"))).expect("paths");
    assert_eq!(paths.kestic, PathBuf::from("/data/kestic/known_hosts"));
    assert!(KnownHostsPaths::from_vars(None, Some(OsStr::new("/data"))).is_err());
    assert!(KnownHostsPaths::from_vars(Some(OsStr::new("")), Some(OsStr::new("/data"))).is_err());
}

#[test]
fn ports_are_digits_from_1_to_65535() {
    assert_eq!(parse_port(" 22 "), Some(22));
    assert_eq!(parse_port("65535"), Some(65535));
    for text in ["", "0", "65536", "+22", "-1", "2 2", "22a"] {
        assert_eq!(parse_port(text), None, "{text:?}");
    }
}

#[test]
fn options_and_odd_fields_are_refused() {
    assert!(validate("nas.local", 22, "anna", "/srv").is_ok());
    assert!(validate("[fe80::1]", 22, "anna", "backup").is_ok());
    for (host, port, user, path) in [
        ("-oProxyCommand=x", 22, "anna", "/srv"),
        ("nas local", 22, "anna", "/srv"),
        ("dead:beef", 22, "anna", "/srv"),
        ("[nas.local]", 22, "anna", "/srv"),
        ("nas.local", 0, "anna", "/srv"),
        ("nas.local", 22, "-oProxyCommand=x", "/srv"),
        ("nas.local", 22, "an na", "/srv"),
        ("nas.local", 22, "anna@x", "/srv"),
        ("nas.local", 22, "anna", ""),
        ("nas.local", 22, "anna", "~/backup"),
        ("nas.local", 22, "anna", "/srv/\nx"),
    ] {
        assert!(
            validate(host, port, user, path).is_err(),
            "accepted {host:?} {port} {user:?} {path:?}"
        );
    }
}

#[test]
fn sftp_args_quote_paths_with_spaces_for_restic_and_ssh() {
    let paths = KnownHostsPaths {
        kestic: PathBuf::from("/home/a b/.local/share/kestic/known_hosts"),
        user: PathBuf::from("/home/a b/.ssh/known_hosts"),
        system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
        ssh_config: None,
    };
    let args = sftp_args(&paths).expect("quotable");
    assert!(args.contains(
        "-o 'UserKnownHostsFile=\"/home/a b/.local/share/kestic/known_hosts\" \"/home/a b/.ssh/known_hosts\"'"
    ));
    assert!(args.contains("-o StrictHostKeyChecking=yes"));
    assert!(args.contains("-o BatchMode=yes"));
    assert!(args.contains("-o ConnectTimeout=10"));
    let quoted = KnownHostsPaths {
        user: PathBuf::from("/home/o'brien/.ssh/known_hosts"),
        ..paths
    };
    assert!(sftp_args(&quoted).is_err());
    let expanded = KnownHostsPaths {
        kestic: PathBuf::from("/home/a%hb/.local/share/kestic/known_hosts"),
        ..quoted
    };
    assert!(sftp_args(&expanded).is_err(), "ssh expands % in the path");
}

/// M1-Q1: crate-internal SFTP ssh command builders (`sftp_ssh_args`, `ssh_config_args`,
/// `sftp_args`) enforce explicit `UserKnownHostsFile`, all strict ssh options, and optional
/// isolated test `ssh_config` (`-F` + `-o IdentitiesOnly=yes`).
fn assert_strict_ssh_option_tokens(tokens: &[String], ctx: &str) {
    for strict in [
        "StrictHostKeyChecking=yes",
        "UpdateHostKeys=no",
        "BatchMode=yes",
        "ConnectTimeout=10",
    ] {
        assert!(
            tokens.windows(2).any(|w| w[0] == "-o" && w[1] == strict),
            "{ctx}: missing strict option {strict} in {tokens:?}"
        );
    }
}

#[test]
fn ac_m1_q1_sftp_ssh_args_and_sftp_args_enforce_known_hosts_and_test_config() {
    let prod_paths = KnownHostsPaths {
        kestic: PathBuf::from("/home/a b/.local/share/kestic/known_hosts"),
        user: PathBuf::from("/home/a b/.ssh/known_hosts"),
        system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
        ssh_config: None,
    };

    assert!(ssh_config_args(None).is_empty());
    let prod_ssh_args = sftp_ssh_args("nas.local", 2222, "anna", &prod_paths);
    let expected_kh = "UserKnownHostsFile=\"/home/a b/.local/share/kestic/known_hosts\" \"/home/a b/.ssh/known_hosts\"";
    assert_eq!(
        &prod_ssh_args[..2],
        &["-o", expected_kh],
        "production sftp_ssh_args must start with -o UserKnownHostsFile"
    );
    assert!(!prod_ssh_args.iter().any(|a| a == "-F"));
    assert!(!prod_ssh_args.iter().any(|a| a == "IdentitiesOnly=yes"));
    assert_strict_ssh_option_tokens(&prod_ssh_args, "prod sftp_ssh_args");
    assert_eq!(
        &prod_ssh_args[prod_ssh_args.len() - 8..],
        &["-p", "2222", "-l", "anna", "-s", "--", "nas.local", "sftp"]
    );

    let prod_sftp_args = sftp_args(&prod_paths).expect("prod sftp_args");
    let prod_sftp_tokens = shlex::split(&prod_sftp_args).expect("shlex::split prod sftp_args");
    assert!(!prod_sftp_tokens.iter().any(|t| t == "-F"));
    assert!(!prod_sftp_tokens.iter().any(|t| t == "IdentitiesOnly=yes"));
    assert!(
        prod_sftp_tokens
            .windows(2)
            .any(|w| w[0] == "-o" && w[1] == expected_kh),
        "prod sftp_args missing -o UserKnownHostsFile: {prod_sftp_tokens:?}"
    );
    assert_strict_ssh_option_tokens(&prod_sftp_tokens, "prod sftp_args");

    let spaced_cfg = Path::new("/tmp/my ssh config/config");
    let test_paths = prod_paths.with_ssh_config(Some(spaced_cfg));
    assert_eq!(
        ssh_config_args(Some(spaced_cfg)),
        vec![
            "-F",
            "/tmp/my ssh config/config",
            "-o",
            "IdentitiesOnly=yes",
        ]
    );
    let test_ssh_args = sftp_ssh_args("nas.local", 22, "anna", &test_paths);
    assert_eq!(
        &test_ssh_args[..6],
        &[
            "-F",
            "/tmp/my ssh config/config",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            expected_kh,
        ]
    );
    assert_strict_ssh_option_tokens(&test_ssh_args, "test sftp_ssh_args");

    let test_sftp_args = sftp_args(&test_paths).expect("test sftp_args");
    let test_sftp_tokens = shlex::split(&test_sftp_args).expect("shlex::split test sftp_args");
    assert_eq!(
        &test_sftp_tokens[..6],
        &[
            "-F",
            "/tmp/my ssh config/config",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            expected_kh,
        ]
    );
    assert_strict_ssh_option_tokens(&test_sftp_tokens, "test sftp_args");

    for bad_cfg in [
        Path::new("/tmp/o'brien/ssh_config"),
        Path::new("/tmp/a\"b/ssh_config"),
        Path::new("/tmp/a\\b/ssh_config"),
        Path::new("/tmp/a%hb/ssh_config"),
        Path::new("/tmp/a$HOME/ssh_config"),
        Path::new("/tmp/a\nb/ssh_config"),
    ] {
        let bad_paths = test_paths.clone().with_ssh_config(Some(bad_cfg));
        assert!(
            matches!(
                sftp_args(&bad_paths),
                Err(KnownHostsPathError::Unquotable(_))
            ),
            "expected Unquotable for {bad_cfg:?}"
        );
    }
}

#[test]
fn ssh_lines_in_restic_output_name_the_failure() {
    let rejected = "subprocess ssh: anna@127.0.0.1: Permission denied (publickey).\n\
                    Fatal: unable to open repository: unexpected EOF";
    assert!(matches!(
        ssh_failure(rejected),
        Some(SshFailure::KeyRejected(_))
    ));
    let host_key = "subprocess ssh: No ED25519 host key is known for [127.0.0.1]:2222\n\
                    subprocess ssh: Host key verification failed.";
    assert!(matches!(
        ssh_failure(host_key),
        Some(SshFailure::HostKeyVerificationFailed(_))
    ));
    assert_eq!(
        ssh_failure("Fatal: Permission denied (publickey) in a path"),
        None
    );
    let too_many = "subprocess ssh: Received disconnect from 127.0.0.1 port 22:2: Too many \
                    authentication failures\nsubprocess ssh: Disconnected from 127.0.0.1";
    assert!(matches!(
        ssh_failure(too_many),
        Some(SshFailure::KeyRejected(_))
    ));
    let changed = "subprocess ssh: WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\n\
                   subprocess ssh: Host key for [127.0.0.1]:2222 has changed and you have \
                   requested strict checking.\n\
                   subprocess ssh: Host key verification failed.";
    assert!(matches!(
        ssh_failure(changed),
        Some(SshFailure::HostKeyChanged(_))
    ));
    // A run's stored summary is read back the same way.
    let sftp = |msg: Option<&str>, stderr: &str| {
        crate::restic::classify_exit_for(crate::restic::Transport::Sftp, 1, msg, Vec::new(), stderr)
            .kind
    };
    assert_eq!(
        sftp(None, "subprocess ssh: u@h: Permission denied (publickey)."),
        crate::restic::ResticFailureKind::BackendAuthFailed
    );
    assert_eq!(
        sftp(
            None,
            "subprocess ssh: u@h: Permission denied (publickey). (Login to the destination failed)"
        ),
        crate::restic::ResticFailureKind::BackendAuthFailed
    );
    assert_eq!(
        sftp(
            None,
            "subprocess ssh: Host key verification failed. (Unknown server)"
        ),
        crate::restic::ResticFailureKind::HostKeyUnknown
    );
    assert_eq!(
        sftp(
            None,
            "Backup failed: Fatal: x\nb: subprocess ssh: Host key verification failed."
        ),
        crate::restic::ResticFailureKind::GenericFailure
    );
    assert_eq!(
        sftp(
            None,
            "error: open /x/subprocess ssh: Host key verification failed.: no such file"
        ),
        crate::restic::ResticFailureKind::GenericFailure
    );
    let not_started = "Fatal: unable to open repository at sftp://u@h:22//x: unable to start \
                       the sftp session, error: unexpected EOF";
    assert_eq!(
        sftp(Some(not_started), changed),
        crate::restic::ResticFailureKind::HostKeyChanged
    );
    // Without a line of ssh, a session that never started means the server was not reached.
    let closed = "Fatal: unable to open repository at sftp://u@h:22//x: unable to start the \
                  sftp session, error: error receiving version packet from server: read |0: \
                  file already closed";
    assert_eq!(
        sftp(Some(closed), ""),
        crate::restic::ResticFailureKind::DestinationUnreachable
    );
    // Elsewhere the words are part of a file name.
    assert_eq!(
        crate::restic::classify_exit(
            1,
            Some("Fatal: unable to save snapshot: lstat /home/u/unable to start the sftp session: input/output error"),
            Vec::new(),
            ""
        )
        .kind,
        crate::restic::ResticFailureKind::GenericFailure
    );
}
