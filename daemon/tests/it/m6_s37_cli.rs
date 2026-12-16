// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S37 against the `kestic` binary with the test harness, on an isolated session bus: an
//! unknown option or command ends with exit code 2 and a message, the known calls work as before.

use crate::common;

use common::{find_kestic_binary, isolated_secret_store, run_isolated_test_with_keyring};
use kestic_core::model::DestinationId;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::strong_password;
use kestic_test_support::wait::try_poll_within;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

/// `kestic <args>` in the language `lang`, in the isolated environment of the test.
fn kestic(args: &[&str], lang: &str) -> Command {
    let mut cmd = Command::new(find_kestic_binary());
    cmd.args(args)
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", lang)
        .env("QT_QPA_PLATFORM", "offscreen");
    cmd
}

/// Runs `cmd` and returns its output; a process still running after 30 s (a window or a service
/// that started) is killed and fails the test.
fn output_within(mut cmd: Command, what: &str) -> Output {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn kestic");
    let status = try_poll_within(Duration::from_secs(30), || {
        child.try_wait().expect("try_wait kestic")
    });
    let Some(status) = status else {
        child.kill().expect("kill kestic");
        child.wait().expect("wait for killed kestic");
        panic!("{what}: kestic still runs after 30 s");
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_end(&mut stdout)
        .expect("read stdout");
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_end(&mut stderr)
        .expect("read stderr");
    Output {
        status,
        stdout,
        stderr,
    }
}

fn smoke_args<'a>(lang: &'a str, screenshot: &'a str) -> [&'a str; 8] {
    [
        "--smoke-m1",
        "welcome",
        "--smoke-layout",
        "wide",
        "--smoke-lang",
        lang,
        "--screenshot",
        screenshot,
    ]
}

/// AC-M6-37-1: `kestic --dameon`, `kestic deamon` and `kestic daemon --dameon` (a) exit with 2,
/// (b) start neither the window (its smoke scene would write a screenshot) nor the background
/// service (it would write its ready file), (c) say so in the user's language on `stderr`, and
/// (d) name the unknown option or command.
#[test]
fn ac_m6_37_1_unknown_call_exits_2_without_gui_or_daemon() {
    run_isolated_test_with_keyring(
        "ac_m6_37_1_unknown_call_exits_2_without_gui_or_daemon",
        "KESTIC_M6_37_1_INNER",
        |root| {
            let screenshot = root.join("window.png");
            let ready = root.join("daemon.ready");
            let screenshot_arg = screenshot.to_str().expect("utf-8 path");
            let ready_arg = ready.to_str().expect("utf-8 path");
            for (lang, option_line, command_line) in [
                (
                    "en",
                    "Unknown option ‘--dameon’.",
                    "Unknown command ‘deamon’.",
                ),
                (
                    "de",
                    "Unbekannte Option «--dameon».",
                    "Unbekannter Befehl «deamon».",
                ),
            ] {
                let mut window = vec!["--dameon"];
                window.extend(smoke_args(lang, screenshot_arg));
                let mut command = vec!["deamon"];
                command.extend(smoke_args(lang, screenshot_arg));
                let daemon = ["daemon", "--dameon", "--ready-file", ready_arg];
                for (args, first_line) in [
                    (&window[..], option_line),
                    (&command[..], command_line),
                    (&daemon[..], option_line),
                ] {
                    let what = format!("{lang}: kestic {}", args.join(" "));
                    let out = output_within(kestic(args, lang), &what);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    assert_eq!(out.status.code(), Some(2), "(a) {what}: {stderr}");
                    assert!(!screenshot.exists(), "(b) {what}: the window started");
                    assert!(!ready.exists(), "(b) {what}: the service started");
                    assert_eq!(
                        stderr.lines().next(),
                        Some(first_line),
                        "(c), (d) {what}: {stderr}"
                    );
                    assert!(out.stdout.is_empty(), "(c) {what}: message on stdout");
                }
            }
            unusual_arguments(&screenshot);
        },
    );
}

/// An argument that is not UTF-8 and `kestic secret` without `get` end like any unknown
/// argument: exit code 2 and the message, no panic.
fn unusual_arguments(screenshot: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let not_utf8 = std::ffi::OsStr::from_bytes(b"\xffdaemon");
    let mut cmd = kestic(&[], "en");
    cmd.arg(not_utf8);
    let out = output_within(cmd, "kestic <not UTF-8>");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "(a) not UTF-8: {stderr}");
    assert!(
        stderr.starts_with("Unknown command ‘\u{fffd}daemon’."),
        "(d) not UTF-8: {stderr}"
    );
    assert!(!screenshot.exists(), "(b) not UTF-8: the window started");

    let out = output_within(kestic(&["secret", "bogus"], "en"), "kestic secret bogus");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "(a) secret bogus: {stderr}");
    assert_eq!(
        stderr.lines().next(),
        Some("Unknown command ‘bogus’."),
        "(d) secret bogus: {stderr}"
    );
}

/// AC-M6-37-2 (a), (b) and AC-M6-37-3: the message proposes the public call that comes close
/// and none for a far one, (a) lists `kestic`, `kestic daemon` and `kestic --version` and (b)
/// never `kestic secret`.
#[test]
fn ac_m6_37_3_message_lists_public_calls() {
    run_isolated_test_with_keyring(
        "ac_m6_37_3_message_lists_public_calls",
        "KESTIC_M6_37_3_INNER",
        |_root| {
            let close = output_within(kestic(&["--verison"], "de"), "kestic --verison");
            let close = String::from_utf8_lossy(&close.stderr).into_owned();
            assert!(
                close.lines().any(|l| l == "Meinten Sie: kestic --version"),
                "AC-M6-37-2 (a): {close}"
            );
            let far = output_within(kestic(&["--frobnicate"], "en"), "kestic --frobnicate");
            let far = String::from_utf8_lossy(&far.stderr).into_owned();
            assert!(!far.contains("Did you mean"), "AC-M6-37-2 (b): {far}");
            let usage: Vec<&str> = far
                .lines()
                .skip_while(|l| *l != "Usage:")
                .skip(1)
                .map(|l| l.trim_start().split("  ").next().unwrap_or_default())
                .collect();
            assert_eq!(
                usage,
                ["kestic", "kestic daemon", "kestic --version"],
                "(a) {far}"
            );
            assert!(!far.contains("secret"), "(b) {far}");
        },
    );
}

/// AC-M6-37-4 (a): the known calls work as before: `kestic --version` prints the version,
/// `kestic daemon --autostart` without a configuration ends at once, `kestic daemon` with its
/// options starts the background service, `kestic secret get <id>` prints the stored password
/// (exit 1 for an unknown id), and `kestic` opens the window.
#[test]
fn ac_m6_37_4_a_known_calls_unchanged() {
    run_isolated_test_with_keyring(
        "ac_m6_37_4_a_known_calls_unchanged",
        "KESTIC_M6_37_4_A_INNER",
        |root| {
            let version = output_within(kestic(&["--version"], "en"), "kestic --version");
            assert_eq!(version.status.code(), Some(0), "--version exit code");
            assert_eq!(
                String::from_utf8_lossy(&version.stdout),
                format!("kestic {}\n", kestic_daemon::daemon_version()),
                "--version output"
            );

            let autostart = output_within(
                kestic(&["daemon", "--autostart"], "en"),
                "kestic daemon --autostart",
            );
            assert_eq!(autostart.status.code(), Some(0), "daemon --autostart");

            daemon_with_options(root);

            let store = isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xa").expect("dest id");
            let password = SecretValue::from_str_secret(strong_password());
            store
                .set_secret(&dest_id, &SecretKind::Repo, &password)
                .expect("store a password");
            let secret = output_within(
                kestic(&["secret", "get", dest_id.as_str()], "en"),
                "kestic secret get",
            );
            assert_eq!(secret.status.code(), Some(0), "secret get exit code");
            assert!(
                secret.stdout == password.as_str().expect("utf-8").as_bytes(),
                "secret get prints the stored password"
            );
            let missing = output_within(
                kestic(&["secret", "get", "zzzzzzzz"], "en"),
                "kestic secret get (unknown id)",
            );
            assert_eq!(missing.status.code(), Some(1), "secret get unknown id");

            window(root);
        },
    );
}

/// `kestic daemon` with the options the tests start it with comes up and writes its ready file.
fn daemon_with_options(root: &Path) {
    let ready = root.join("daemon-once.ready");
    let config = root.join("daemon-once.toml");
    let state = root.join("daemon-once-state");
    let out = output_within(
        kestic(
            &[
                "daemon",
                "--once",
                "--no-job-view",
                "--no-portal-inhibit",
                "--suppress-ui-spawn",
                "--bus-name",
                "net.daester.Kestic.S37",
                "--config-path",
                config.to_str().expect("utf-8 path"),
                "--state-dir",
                state.to_str().expect("utf-8 path"),
                "--ready-file",
                ready.to_str().expect("utf-8 path"),
            ],
            "en",
        ),
        "kestic daemon --once",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "daemon --once: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(ready.is_file(), "daemon --once wrote its ready file");
}

/// `kestic` opens the window: its smoke scene «welcome» passes against a running service, also
/// with one of Qt's own options on the command line.
fn window(root: &Path) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let kestic_bin = find_kestic_binary();
    let _daemon =
        kestic_test_support::gui::DaemonProcessGuard::spawn(&kestic_bin, &iso, &dbus_addr, "en");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &kestic_bin,
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run(
        "welcome",
        "wide",
        "en",
        "target/smoke-artifacts/m6-s37-welcome-wide-en.png",
        &["-platform", "offscreen"],
    );
}

/// AC-M6-13-8 (a), (b), (c): `kestic --help` exits 0 without starting GUI or daemon, lists every
/// known call from AC-M6-37-4 and `kestic --help` with one line of text each (including
/// `kestic secret get`), and is translated in English and German.
#[test]
fn ac_m6_13_8_help_exits_0_and_lists_all_calls() {
    run_isolated_test_with_keyring(
        "ac_m6_13_8_help_exits_0_and_lists_all_calls",
        "KESTIC_M6_13_8_INNER",
        |root| {
            let ready = root.join("daemon.ready");
            assert!(!ready.exists());

            let en = output_within(kestic(&["--help"], "en"), "kestic --help (en)");
            assert_eq!(en.status.code(), Some(0), "(a) en exit code");
            assert!(en.stderr.is_empty(), "(a) en stderr should be empty");
            let en_out = String::from_utf8_lossy(&en.stdout);
            assert!(en_out.contains("Usage:"), "(c) en header:\n{en_out}");
            for call in [
                "kestic",
                "kestic daemon",
                "kestic daemon --autostart",
                "kestic --version",
                "kestic --help",
                "kestic secret get <destination-id>",
            ] {
                let matching: Vec<&str> = en_out
                    .lines()
                    .filter(|l| l.trim_start().starts_with(call))
                    .collect();
                assert!(
                    !matching.is_empty(),
                    "(b) en missing call {call} in:\n{en_out}"
                );
            }

            let de = output_within(kestic(&["--help"], "de"), "kestic --help (de)");
            assert_eq!(de.status.code(), Some(0), "(a) de exit code");
            let de_out = String::from_utf8_lossy(&de.stdout);
            assert!(de_out.contains("Aufruf:"), "(c) de header:\n{de_out}");
            assert_ne!(en_out, de_out, "(c) en and de outputs must differ");
            assert!(!ready.exists(), "(a) daemon must not start");
        },
    );
}

/// AC-M7-509-1 (a): `kestic daemon --fake-now <ts>` and `KESTIC_TEST_NOW=<ts>` run the daemon
/// with a `FakeClock` pinned to `<ts>`.
#[test]
fn ac_m7_509_1_fake_now_used_by_daemon() {
    run_isolated_test_with_keyring(
        "ac_m7_509_1_fake_now_used_by_daemon",
        "KESTIC_M7_509_1_INNER",
        |root| {
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let ready_flag = root.join("flag.ready");
            let bus_flag = "net.daester.KesticM7509Flag";
            let _flag_daemon = kestic_test_support::process::KillOnDrop::spawn(
                Command::new(find_kestic_binary())
                    .args([
                        "daemon",
                        "--no-job-view",
                        "--no-portal-inhibit",
                        "--suppress-ui-spawn",
                        "--no-meta-snapshots",
                        "--bus-name",
                        bus_flag,
                        "--fake-now",
                        "2026-11-16T12:00:00Z",
                        "--config-path",
                    ])
                    .arg(root.join("cfg/kestic/config.toml"))
                    .arg("--state-dir")
                    .arg(root.join("state/kestic"))
                    .arg("--ready-file")
                    .arg(&ready_flag)
                    .env("DBUS_SESSION_BUS_ADDRESS", &dbus_addr)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped()),
                "kestic daemon --fake-now",
            );
            kestic_test_support::wait::wait_until_within(
                Duration::from_secs(8),
                "daemon --fake-now ready",
                || ready_flag.is_file(),
            );
            let client = kestic_daemon::dbus_api::KesticClient::connect(
                bus_flag,
                kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
            )
            .expect("connect");
            let state = client.get_state().expect("GetState");
            assert_eq!(
                state.overall.now_unix, 1_794_830_400,
                "(a) --fake-now pins daemon clock to 2026-11-16T12:00:00Z"
            );

            let ready_env = root.join("env.ready");
            let bus_env = "net.daester.KesticM7509Env";
            let _env_daemon = kestic_test_support::process::KillOnDrop::spawn(
                Command::new(find_kestic_binary())
                    .args([
                        "daemon",
                        "--no-job-view",
                        "--no-portal-inhibit",
                        "--suppress-ui-spawn",
                        "--no-meta-snapshots",
                        "--bus-name",
                        bus_env,
                        "--config-path",
                    ])
                    .arg(root.join("cfg/kestic/config2.toml"))
                    .arg("--state-dir")
                    .arg(root.join("state/kestic2"))
                    .arg("--ready-file")
                    .arg(&ready_env)
                    .env("DBUS_SESSION_BUS_ADDRESS", &dbus_addr)
                    .env("KESTIC_TEST_NOW", "2026-11-17T08:30:00Z")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped()),
                "kestic daemon KESTIC_TEST_NOW",
            );
            kestic_test_support::wait::wait_until_within(
                Duration::from_secs(8),
                "daemon KESTIC_TEST_NOW ready",
                || ready_env.is_file(),
            );
            let client_env = kestic_daemon::dbus_api::KesticClient::connect(
                bus_env,
                kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
            )
            .expect("connect env");
            let state_env = client_env.get_state().expect("GetState env");
            assert_eq!(
                state_env.overall.now_unix, 1_794_904_200,
                "(a) KESTIC_TEST_NOW pins daemon clock to 2026-11-17T08:30:00Z"
            );

            // (c) DaemonProcessGuard (used by m1, m2, m6_s37_cli) pins daemon clock to DEFAULT_FAKE_NOW.
            let guard_iso = kestic_test_support::gui::IsolatedEnv::create("m7-509-guard", None);
            let _guard_daemon = kestic_test_support::gui::DaemonProcessGuard::spawn(
                &find_kestic_binary(),
                &guard_iso,
                &dbus_addr,
                "en",
            );
            let guard_client = kestic_daemon::dbus_api::KesticClient::connect(
                kestic_daemon::dbus_api::KESTIC_BUS_NAME,
                kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
            )
            .expect("connect guard daemon");
            let guard_state = guard_client.get_state().expect("GetState guard");
            assert_eq!(
                guard_state.overall.now_unix, 1_794_830_400,
                "(c) DaemonProcessGuard pins external daemon to DEFAULT_FAKE_NOW"
            );
        },
    );
}

/// AC-M7-509-1 (a): GUI `--fake-now` rejects invalid timestamps with exit 2 and forwards valid
/// timestamps via `KESTIC_TEST_NOW` to a GUI-spawned daemon.
#[test]
fn ac_m7_509_1_gui_fake_now_validation_and_spawn() {
    run_isolated_test_with_keyring(
        "ac_m7_509_1_gui_fake_now_validation_and_spawn",
        "KESTIC_M7_509_1_GUI_INNER",
        |root| {
            // (a) GUI mode rejects invalid --fake-now with exit code 2.
            let invalid_gui = output_within(
                kestic(
                    &[
                        "--fake-now",
                        "not-a-timestamp",
                        "--no-autostart",
                        "--smoke-m1",
                        "welcome",
                    ],
                    "en",
                ),
                "kestic --fake-now invalid",
            );
            assert_eq!(
                invalid_gui.status.code(),
                Some(2),
                "(a) GUI --fake-now invalid exits 2"
            );
            assert!(
                String::from_utf8_lossy(&invalid_gui.stderr).contains("invalid --fake-now"),
                "(a) GUI --fake-now invalid reports error on stderr"
            );

            // (a) GUI started with --fake-now forwards KESTIC_TEST_NOW to its spawned daemon.
            // Redirect stdout/stderr to files so the daemon's inherited handles don't block pipe EOF.
            let gui_iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let gui_bus = "net.daester.KesticM7509GuiSpawn";
            let gui_shot = root.join("gui-spawn.png");
            let gui_stdout = root.join("gui-spawn.stdout");
            let gui_stderr = root.join("gui-spawn.stderr");
            let mut gui_cmd = kestic(
                &[
                    "--fake-now",
                    "2026-11-16T12:00:00Z",
                    "--bus-name",
                    gui_bus,
                    "--smoke-m1",
                    "welcome",
                    "--smoke-layout",
                    "wide",
                    "--smoke-lang",
                    "en",
                    "--screenshot",
                    gui_shot.to_str().expect("utf8 path"),
                ],
                "en",
            );
            gui_cmd
                .env("HOME", &gui_iso.home)
                .env("XDG_CONFIG_HOME", &gui_iso.cfg)
                .env("XDG_DATA_HOME", &gui_iso.data)
                .env("XDG_CACHE_HOME", &gui_iso.cache)
                .env("XDG_STATE_HOME", &gui_iso.state)
                .env("XDG_RUNTIME_DIR", &gui_iso.run)
                .stdin(Stdio::null())
                .stdout(std::fs::File::create(&gui_stdout).expect("stdout file"))
                .stderr(std::fs::File::create(&gui_stderr).expect("stderr file"));
            let gui_status = gui_cmd.status().expect("run kestic --fake-now");
            assert!(
                gui_status.success(),
                "(a) GUI --fake-now smoke exited cleanly: {}",
                std::fs::read_to_string(&gui_stderr).unwrap_or_default()
            );
            let spawned_client = kestic_daemon::dbus_api::KesticClient::connect(
                gui_bus,
                kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
            )
            .expect("connect GUI-spawned daemon");
            let spawned_state = spawned_client.get_state().expect("GetState GUI-spawned");
            assert_eq!(
                spawned_state.overall.now_unix, 1_794_830_400,
                "(a) GUI --fake-now forwards KESTIC_TEST_NOW to spawned daemon"
            );
            let _ = spawned_client.confirm_quit();
        },
    );
}

/// AC-M7-509-1 (c): `just _smoke-run` uses `LANG=en_US.UTF-8` and `--fake-now`.
#[test]
fn ac_m7_509_1_smoke_run_uses_en_us_utf8_and_fake_now() {
    let justfile =
        std::fs::read_to_string(kestic_test_support::gui::workspace_root().join("justfile"))
            .expect("read justfile");
    let smoke_section = justfile
        .split("\n_smoke-run:")
        .nth(1)
        .expect("_smoke-run recipe");
    let smoke_body = smoke_section.split("\n# ").next().unwrap_or(smoke_section);
    assert!(
        smoke_body.contains("LANG=en_US.UTF-8"),
        "(c) _smoke-run must set LANG=en_US.UTF-8"
    );
    assert!(
        !smoke_body.contains("LANG=C.UTF-8"),
        "(c) _smoke-run must not set LANG=C.UTF-8"
    );
    assert!(
        smoke_body.contains("--fake-now"),
        "(c) _smoke-run must pass --fake-now"
    );
}
