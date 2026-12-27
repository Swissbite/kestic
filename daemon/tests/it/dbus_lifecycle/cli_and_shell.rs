// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CLI argument handling (`AC-M6-37-1` .. `-4`, `AC-M6-13-8`), `--fake-now` (`AC-M7-509-1`),
//! shell command/environment parity (`AC-M6-60-1`, `-2`), and `kestic secret get` (`AC-M6-60-4`).

use crate::common;
use common::VersionDependent;

use common::{
    find_kestic_binary, isolated_secret_store, restic_binaries_all, run_isolated_test_with_keyring,
};
use kestic_core::destination::credentials::{SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY};
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::provider::check_binary_version;
use kestic_core::restic::command_kinds::{
    CommandContext, CommandKind, shell_environment, show_command,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::password::{assert_no_secret, s3_key, strong_password};
use kestic_test_support::s3_server::S3ServerGuard;
use kestic_test_support::tools::{RestServerGuard, free_loopback_port};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

fn kestic_cmd(args: &[&str], lang: &str) -> Command {
    let mut cmd = Command::new(find_kestic_binary());
    cmd.args(args)
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", lang)
        .env("QT_QPA_PLATFORM", "offscreen");
    cmd
}

fn output_within(cmd: Command, what: &str) -> Output {
    let limited = common::isolation::output_within(cmd, Duration::from_secs(30));
    assert!(!limited.timed_out, "{what}: kestic still runs after 30 s");
    Output {
        status: limited.status,
        stdout: limited.stdout,
        stderr: limited.stderr,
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

/// AC-M6-37-1: unknown options/commands exit with 2 without starting GUI or daemon.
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
                    "Unbekannte Option „--dameon“.",
                    "Unbekannter Befehl „deamon“.",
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
                    let out = output_within(kestic_cmd(args, lang), &what);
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

fn unusual_arguments(screenshot: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let not_utf8 = std::ffi::OsStr::from_bytes(b"\xffdaemon");
    let mut cmd = kestic_cmd(&[], "en");
    cmd.arg(not_utf8);
    let out = output_within(cmd, "kestic <not UTF-8>");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "(a) not UTF-8: {stderr}");
    assert!(
        stderr.starts_with("Unknown command ‘\u{fffd}daemon’."),
        "(d) not UTF-8: {stderr}"
    );
    assert!(!screenshot.exists(), "(b) not UTF-8: the window started");

    let out = output_within(
        kestic_cmd(&["secret", "bogus"], "en"),
        "kestic secret bogus",
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "(a) secret bogus: {stderr}");
    assert_eq!(
        stderr.lines().next(),
        Some("Unknown command ‘bogus’."),
        "(d) secret bogus: {stderr}"
    );
}

/// AC-M6-37-2 (a), (b) and AC-M6-37-3: suggestion for close calls, public calls listed.
#[test]
fn ac_m6_37_3_message_lists_public_calls() {
    run_isolated_test_with_keyring(
        "ac_m6_37_3_message_lists_public_calls",
        "KESTIC_M6_37_3_INNER",
        |_root| {
            let close = output_within(kestic_cmd(&["--verison"], "de"), "kestic --verison");
            let close = String::from_utf8_lossy(&close.stderr).into_owned();
            assert!(
                close.lines().any(|l| l == "Meinten Sie: kestic --version"),
                "AC-M6-37-2 (a): {close}"
            );
            let far = output_within(kestic_cmd(&["--frobnicate"], "en"), "kestic --frobnicate");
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

/// AC-M6-37-4 (a): known CLI calls work as before.
#[test]
fn ac_m6_37_4_a_known_calls_unchanged() {
    run_isolated_test_with_keyring(
        "ac_m6_37_4_a_known_calls_unchanged",
        "KESTIC_M6_37_4_A_INNER",
        |root| {
            let version = output_within(kestic_cmd(&["--version"], "en"), "kestic --version");
            assert_eq!(version.status.code(), Some(0), "--version exit code");
            assert_eq!(
                String::from_utf8_lossy(&version.stdout),
                format!("kestic {}\n", kestic_daemon::daemon_version()),
                "--version output"
            );

            let autostart = output_within(
                kestic_cmd(&["daemon", "--autostart"], "en"),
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
                kestic_cmd(&["secret", "get", dest_id.as_str()], "en"),
                "kestic secret get",
            );
            assert_eq!(secret.status.code(), Some(0), "secret get exit code");
            assert!(
                secret.stdout == password.as_str().expect("utf-8").as_bytes(),
                "secret get prints the stored password"
            );
            let missing = output_within(
                kestic_cmd(&["secret", "get", "zzzzzzzz"], "en"),
                "kestic secret get (unknown id)",
            );
            assert_eq!(missing.status.code(), Some(1), "secret get unknown id");

            window(root);
        },
    );
}

fn daemon_with_options(root: &Path) {
    let ready = root.join("daemon-once.ready");
    let config = root.join("daemon-once.toml");
    let state = root.join("daemon-once-state");
    let out = output_within(
        kestic_cmd(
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

fn window(root: &Path) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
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

fn bus_has_owner(conn: &zbus::Connection, name: &str) -> bool {
    zbus::block_on(async {
        conn.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(name,),
        )
        .await
        .expect("call NameHasOwner")
        .body()
        .deserialize::<bool>()
        .expect("deserialize NameHasOwner")
    })
}

fn dir_entries(path: &Path) -> Vec<PathBuf> {
    if !path.exists() {
        return Vec::new();
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(path)
        .expect("read dir")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    entries.sort();
    entries
}

/// AC-M6-13-8 (a), (b), (c): `kestic --help` exits 0 without starting GUI or daemon.
#[test]
fn ac_m6_13_8_help_exits_0_and_lists_all_calls() {
    run_isolated_test_with_keyring(
        "ac_m6_13_8_help_exits_0_and_lists_all_calls",
        "KESTIC_M6_13_8_INNER",
        |_root| {
            let conn = zbus::block_on(zbus::Connection::session()).expect("isolated session bus");
            let state_kestic =
                PathBuf::from(env::var_os("XDG_STATE_HOME").expect("XDG_STATE_HOME"))
                    .join("kestic");
            let runtime_kestic =
                PathBuf::from(env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"))
                    .join("kestic");
            assert!(
                !bus_has_owner(&conn, KESTIC_BUS_NAME),
                "(a) {KESTIC_BUS_NAME} must be unowned before --help"
            );
            assert!(
                dir_entries(&state_kestic).is_empty(),
                "(a) state dir must be empty before --help: {:?}",
                dir_entries(&state_kestic)
            );
            assert!(
                !runtime_kestic.exists(),
                "(a) runtime dir must not exist before --help: {}",
                runtime_kestic.display()
            );

            let en = output_within(kestic_cmd(&["--help"], "en"), "kestic --help (en)");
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

            let de = output_within(kestic_cmd(&["--help"], "de"), "kestic --help (de)");
            assert_eq!(de.status.code(), Some(0), "(a) de exit code");
            assert!(de.stderr.is_empty(), "(a) de stderr should be empty");
            let de_out = String::from_utf8_lossy(&de.stdout);
            assert!(de_out.contains("Aufruf:"), "(c) de header:\n{de_out}");
            assert_ne!(en_out, de_out, "(c) en and de outputs must differ");
            assert!(
                !bus_has_owner(&conn, KESTIC_BUS_NAME),
                "(a) daemon must not own {KESTIC_BUS_NAME} after --help"
            );
            assert!(
                dir_entries(&state_kestic).is_empty(),
                "(a) --help must not create state DB/lockfile in {}: {:?}",
                state_kestic.display(),
                dir_entries(&state_kestic)
            );
            assert!(
                !runtime_kestic.exists(),
                "(a) --help must not create runtime dir/lockfile: {}",
                runtime_kestic.display()
            );
        },
    );
}

/// AC-M7-509-1 (a): `kestic daemon --fake-now <ts>` and `KESTIC_TEST_NOW=<ts>`.
#[test]
fn ac_m7_509_1_fake_now_used_by_daemon() {
    run_isolated_test_with_keyring(
        "ac_m7_509_1_fake_now_used_by_daemon",
        "KESTIC_M7_509_1_INNER",
        |root| {
            let dbus_addr = env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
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
            let invalid_gui = output_within(
                kestic_cmd(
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

            let gui_iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let gui_bus = "net.daester.KesticM7509GuiSpawn";
            let gui_shot = root.join("gui-spawn.png");
            let gui_stdout = root.join("gui-spawn.stdout");
            let gui_stderr = root.join("gui-spawn.stderr");
            let mut gui_cmd = kestic_cmd(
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
                .stdout(fs::File::create(&gui_stdout).expect("stdout file"))
                .stderr(fs::File::create(&gui_stderr).expect("stderr file"));
            let gui_status = gui_cmd.status().expect("run kestic --fake-now");
            assert!(
                gui_status.success(),
                "(a) GUI --fake-now smoke exited cleanly: {}",
                fs::read_to_string(&gui_stderr).unwrap_or_default()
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
    let justfile = fs::read_to_string(kestic_test_support::gui::workspace_root().join("justfile"))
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

fn bash(script: &str) -> Output {
    let kestic_dir = find_kestic_binary()
        .parent()
        .expect("kestic folder")
        .to_path_buf();
    let mut path = vec![kestic_dir];
    path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg(script)
        .env("PATH", env::join_paths(path).expect("PATH"));
    for (name, _) in env::vars_os() {
        let name = name.to_string_lossy();
        if (name.starts_with("RESTIC_") && name != "RESTIC_CACHE_DIR") || name.starts_with("AWS_") {
            cmd.env_remove(name.as_ref());
        }
    }
    cmd.output().expect("run bash")
}

fn assert_success(out: &Output, what: &str) {
    assert!(
        out.status.success(),
        "{what} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn snapshot_count(out: &Output, what: &str) -> usize {
    let list: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{what}: no JSON ({e})"));
    list.len()
}

struct Saved {
    dest: Destination,
    secrets: Vec<String>,
}

fn save(dest: Destination, backend: &[(SecretKind, &str)]) -> Saved {
    let store = isolated_secret_store();
    let repo_password = strong_password();
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&repo_password),
        )
        .expect("repository password");
    let mut secrets = vec![repo_password];
    for (kind, value) in backend {
        store
            .set_secret(&dest.id, kind, &SecretValue::from_str_secret(*value))
            .expect("backend secret");
        secrets.push((*value).to_string());
    }
    Saved { dest, secrets }
}

fn assert_none_of(text: &str, secret: &str, what: &str) {
    if secret.chars().all(char::is_alphanumeric) {
        assert!(!text.contains(secret), "{what} contains an S3 key");
    } else {
        assert_no_secret(text, secret, what);
    }
}

fn run_as_copied(saved: &Saved, restic: &Path, source: &Path, what: &str) {
    let resolved = check_binary_version(restic).expect("restic version");
    let kestic = find_kestic_binary();
    let state = source.with_extension("state");
    let ctx = CommandContext {
        destination: &saved.dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: &kestic,
        state_dir: &state,
    };
    let init = show_command(CommandKind::Init, &ctx).expect("init command");
    let snapshots = show_command(CommandKind::Snapshots, &ctx).expect("snapshots command");
    let environment =
        shell_environment(&saved.dest, "Paste into a new terminal session of its own.");
    for secret in &saved.secrets {
        assert_none_of(&init, secret, &format!("AC-M6-60-1 (c) {what}: init"));
        assert_none_of(
            &snapshots,
            secret,
            &format!("AC-M6-60-1 (c) {what}: snapshots"),
        );
        assert_none_of(&environment, secret, &format!("AC-M6-60-2 (c) {what}"));
    }

    assert_success(&bash(&init), &format!("AC-M6-60-1 (a) {what}: {init}"));
    let backup = format!(
        "{environment}'{}' backup --quiet '{}'",
        restic.display(),
        source.display()
    );
    assert_success(&bash(&backup), &format!("AC-M6-60-2 (b) {what}: backup"));
    let listed = bash(&snapshots);
    assert_success(&listed, &format!("AC-M6-60-1 (b) {what}: {snapshots}"));
    assert_eq!(
        snapshot_count(&listed, what),
        1,
        "AC-M6-60-1 (b) {what}: the shown command lists the snapshot"
    );
    let listed = bash(&format!(
        "{environment}'{}' snapshots --json",
        restic.display()
    ));
    assert_success(&listed, &format!("AC-M6-60-2 (b) {what}: snapshots"));
    assert_eq!(
        snapshot_count(&listed, what),
        1,
        "AC-M6-60-2 (b) {what}: the shell environment lists the snapshot"
    );
}

/// AC-M6-60-1 (a), (b), (c) and AC-M6-60-2 (b), (c): REST and S3 commands run as copied.
#[test]
fn ac_m6_60_1_and_2_commands_and_environment_run_as_copied() {
    run_isolated_test_with_keyring(
        "ac_m6_60_1_and_2_commands_and_environment_run_as_copied",
        "KESTIC_M6_60_1_INNER",
        |root| {
            let source = root.join("source");
            fs::create_dir_all(&source).expect("source");
            fs::write(source.join("note.txt"), "S60").expect("file");
            for (label, restic) in
                restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M6-60-1"))
            {
                let rest_password = strong_password();
                let rest = RestServerGuard::start_on_port(
                    &root.join(format!("rest-{label}")),
                    free_loopback_port(),
                    Some(("alice", &rest_password)),
                );
                let dest = Destination::new(
                    "Rest",
                    DestinationKind::Rest {
                        url: rest.url,
                        username: Some("alice".into()),
                    },
                )
                .expect("REST destination");
                let saved = save(dest, &[(SecretKind::Rest, &rest_password)]);
                run_as_copied(&saved, &restic, &source, &format!("REST, restic {label}"));

                let s3 = S3ServerGuard::start(&root.join(format!("s3-{label}")), "bucket");
                let dest = Destination::new(
                    "S3",
                    DestinationKind::S3 {
                        endpoint: s3.endpoint.clone(),
                        bucket: "bucket".into(),
                        path: Some("repo".into()),
                        region: Some("us-east-1".into()),
                    },
                )
                .expect("S3 destination");
                let saved = save(
                    dest,
                    &[
                        (SecretKind::S3AccessKey, &s3.access_key),
                        (SecretKind::S3SecretKey, &s3.secret_key),
                    ],
                );
                run_as_copied(&saved, &restic, &source, &format!("S3, restic {label}"));
            }
        },
    );
}

/// AC-M6-60-4 (a), (b), (c): `kestic secret get --help`, unknown name, and missing secret.
#[test]
fn ac_m6_60_4_secret_get_help_and_names() {
    run_isolated_test_with_keyring(
        "ac_m6_60_4_secret_get_help_and_names",
        "KESTIC_M6_60_4_INNER",
        |_root| {
            let store = isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xa").expect("dest id");
            store
                .set_secret(
                    &dest_id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("repository password");

            let help = kestic_cmd(&["secret", "get", "--help"], "en")
                .output()
                .expect("run kestic");
            let text = String::from_utf8_lossy(&help.stdout);
            assert_eq!(help.status.code(), Some(0), "(a) exit code");
            assert!(
                text.contains("kestic secret get <destination-id> [<name>]"),
                "(a) the call: {text}"
            );
            for name in [
                "repo",
                "rest",
                "s3_access_key",
                "s3_secret_key",
                "env_<VARIABLE>",
            ] {
                assert!(
                    text.lines()
                        .any(|line| line.starts_with(&format!("  {name} "))),
                    "(a) the name {name} on its own line: {text}"
                );
            }
            assert!(text.contains("Exit codes:"), "(a) the exit codes: {text}");
            for code in ["  0  ", "  1  ", "  2  "] {
                assert!(text.contains(code), "(a) exit code {code}: {text}");
            }

            let unknown = kestic_cmd(&["secret", "get", dest_id.as_str(), "password"], "en")
                .output()
                .expect("run kestic");
            let message = String::from_utf8_lossy(&unknown.stderr);
            assert_eq!(unknown.status.code(), Some(2), "(b) exit code");
            assert!(unknown.stdout.is_empty(), "(b) nothing on stdout");
            assert!(
                message.contains("Unknown secret name ‘password’."),
                "(b) the name: {message}"
            );
            assert!(
                message.contains("kestic secret get <destination-id> [<name>]"),
                "(b) the call: {message}"
            );

            let missing = kestic_cmd(&["secret", "get", dest_id.as_str(), SECRET_KIND_REST], "en")
                .output()
                .expect("run kestic");
            assert_eq!(missing.status.code(), Some(1), "(c) exit code");
            assert!(missing.stdout.is_empty(), "(c) nothing on stdout");
        },
    );
}

/// AC-M6-60-4 (c) with NFR-02: `kestic secret get` prints only the requested destination's secret.
#[test]
fn ac_m6_60_4_secret_get_per_destination() {
    run_isolated_test_with_keyring(
        "ac_m6_60_4_secret_get_per_destination",
        "KESTIC_M6_60_4_PER_DESTINATION_INNER",
        |_root| {
            let store = isolated_secret_store();
            let a = DestinationId::parse("a3n2w2pe").expect("dest id a");
            let b = DestinationId::parse("b5r2t6yq").expect("dest id b");
            let a_repo = strong_password();
            let a_rest = strong_password();
            let b_repo = strong_password();
            let b_rest = strong_password();
            let b_key = s3_key(20);
            for (id, kind, value) in [
                (&a, SecretKind::Repo, &a_repo),
                (&a, SecretKind::Rest, &a_rest),
                (&b, SecretKind::Repo, &b_repo),
                (&b, SecretKind::Rest, &b_rest),
                (&b, SecretKind::S3AccessKey, &b_key),
            ] {
                store
                    .set_secret(id, &kind, &SecretValue::from_str_secret(value))
                    .expect("save secret");
            }

            let repo = kestic_cmd(&["secret", "get", a.as_str()], "en")
                .output()
                .expect("run kestic");
            assert_eq!(
                repo.status.code(),
                Some(0),
                "A's repository password: exit code"
            );
            assert!(
                repo.stdout == a_repo.as_bytes(),
                "A's repository password: stdout is not exactly that password"
            );

            let rest = kestic_cmd(&["secret", "get", b.as_str(), SECRET_KIND_REST], "en")
                .output()
                .expect("run kestic");
            let text = String::from_utf8_lossy(&rest.stdout);
            assert_eq!(rest.status.code(), Some(0), "B's REST password: exit code");
            assert!(
                rest.stdout == b_rest.as_bytes(),
                "B's REST password: stdout is not exactly that password"
            );
            assert_no_secret(
                &text,
                &a_repo,
                "B's REST password holds A's repository password",
            );
            assert_no_secret(&text, &a_rest, "B's REST password holds A's REST password");

            let only_b = kestic_cmd(
                &["secret", "get", a.as_str(), SECRET_KIND_S3_ACCESS_KEY],
                "en",
            )
            .output()
            .expect("run kestic");
            assert_eq!(
                only_b.status.code(),
                Some(1),
                "(c) a name saved only for B: exit code for A"
            );
            assert!(
                only_b.stdout.is_empty(),
                "(c) a name saved only for B: nothing on stdout for A"
            );
        },
    );
}
