// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S37: the `kestic` in the `.deb`, built without the test harness, does not know the options
//! that only tests use.

use super::shipped_binary;
use kestic_test_support::tools::short_tempdir;
use std::fs;
use std::process::Command;

/// AC-M6-37-4 (b): in the build without `test-harness` the test options are unknown: exit code 2
/// and a message naming them, for the window as for the background service. The public calls
/// still work there (`--version`).
#[test]
fn ac_m6_37_4_b_test_options_unknown_without_harness() {
    let shipped = shipped_binary();
    let scratch = short_tempdir("kestic-m6-s37-cli");
    let home = scratch.path().join("home");
    fs::create_dir_all(&home).expect("create home dir");
    let run = |args: &[&str]| {
        Command::new(&shipped)
            .args(args)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("cfg"))
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/kestic-m6-s37",
            )
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env("LANG", "en_US.UTF-8")
            .env("LANGUAGE", "en")
            .env("QT_QPA_PLATFORM", "offscreen")
            .output()
            .expect("run shipped kestic")
    };
    let version = run(&["--version"]);
    assert_eq!(version.status.code(), Some(0), "precondition: --version");

    let cases: [&[&str]; 8] = [
        &["--simulate-status", "overdue"],
        &["--smoke-m1", "welcome"],
        &["--bus-name", "net.daester.Kestic.Test"],
        &["--no-autostart"],
        &["daemon", "--simulate-status", "overdue"],
        &["daemon", "--no-scheduler"],
        &["daemon", "--config-path", "/nonexistent/kestic.toml"],
        &["daemon", "--duration-ms", "1"],
    ];
    for args in cases {
        let out = run(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        let option = args.iter().find(|a| a.starts_with("--")).expect("option");
        assert_eq!(
            out.status.code(),
            Some(2),
            "(b) kestic {}: {stderr}",
            args.join(" ")
        );
        assert_eq!(
            stderr.lines().next(),
            Some(format!("Unknown option ‘{option}’.").as_str()),
            "(b) kestic {}",
            args.join(" ")
        );
    }
}

/// AC-M6-13-8 (d): in the build without `test-harness`, `kestic --help` exits 0 and lists no
/// test options.
#[test]
fn ac_m6_13_8_d_no_test_options_without_harness() {
    let shipped = shipped_binary();
    let scratch = short_tempdir("kestic-m6-s13-help");
    let home = scratch.path().join("home");
    fs::create_dir_all(&home).expect("create home dir");
    let out = Command::new(&shipped)
        .arg("--help")
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("cfg"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/kestic-m6-s13",
        )
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", "en")
        .env("QT_QPA_PLATFORM", "offscreen")
        .output()
        .expect("run shipped kestic --help");
    assert_eq!(out.status.code(), Some(0), "shipped --help exit code");
    let stdout = String::from_utf8_lossy(&out.stdout);
    for test_opt in [
        "--simulate-status",
        "--smoke-m1",
        "--bus-name",
        "--no-autostart",
        "--no-scheduler",
        "--config-path",
        "--duration-ms",
        "--once",
    ] {
        assert!(
            !stdout.contains(test_opt),
            "(d) shipped --help must not list test option {test_opt}:\n{stdout}"
        );
    }
}
