// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination integration tests against real restic, rest-server, and sshd.

use crate::common::{self, VersionDependent};
use kestic_core::clock::FakeClock;
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::dump_with_password_delivery;
use kestic_core::destination::known_hosts::{TOOL_TIMEOUT, login_failure};
use kestic_core::destination::sftp::{KnownHostsPaths, SshFailure, restic_options_for};
use kestic_core::destination::{
    DestinationError, DestinationSetupMode, preflight_check_destination, prepare_repository,
    remove_destination_secrets, setup_destination, verify_and_update_stored_password,
};
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::{ResticCommandSpec, ResticRuntime, run_restic};
use kestic_core::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::wait::try_poll_within;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use time::macros::datetime;

// --- _tmp_existing_probe.rs ---

/// AC-M6-20-3: when restic exits on `unable to start the sftp session` before forwarding ssh's
/// stderr, `login_failure` against a server without `Subsystem sftp` recovers `SubsystemRefused`.
#[test]
fn ac_m6_20_3_login_failure_recovers_refused_subsystem() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let server = SftpServerGuard::start_without_sftp(&dir.path().join("sshd"));
    let known_hosts = dir.path().join("known_hosts");
    fs::write(&known_hosts, format!("{}\n", server.known_hosts_line())).expect("write known_hosts");
    let paths = KnownHostsPaths {
        kestic: known_hosts,
        user: dir.path().join("user_known_hosts"),
        system: dir.path().join("missing_sys_known_hosts"),
        ssh_config: Some(server.ssh_config.clone()),
    };
    let failure = login_failure("127.0.0.1", server.port, &server.user, &paths, TOOL_TIMEOUT);
    assert!(
        matches!(
            failure,
            Some(SshFailure::SubsystemRefused(ref line))
                if line.contains("subsystem request failed on channel")
        ),
        "expected SubsystemRefused, got {failure:?}"
    );
}

/// AC-M7-470-2 (b): Real `restic dump --no-lock` on an oversized `/kestic-meta.json` across both
/// restic 0.18.0 and latest returns `Ok` with `max_bytes + 1` bytes without failing on SIGPIPE.
#[test]
fn ac_m7_470_2_dump_real_restic_oversized_file_returns_capped_bytes() {
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let store = InMemorySecretStore::default();
    let payload = vec![b'M'; 200 * 1024];

    for (label, restic_bin) in
        common::restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M7-470-2"))
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let cache_dir = dir.path().join("cache");
        let home_dir = dir.path().join("home");
        let xdg_config = dir.path().join("xdg-config");
        let xdg_data = dir.path().join("xdg-data");
        let xdg_state = dir.path().join("xdg-state");
        fs::create_dir_all(&cache_dir).expect("mkdir cache");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let repo = copy_template_repo(&restic_bin, &repo_dir);
        let pw = repo.password;

        let mut backup = Command::new(&restic_bin)
            .args([
                "--no-cache",
                "-r",
                &repo_dir.to_string_lossy(),
                "backup",
                "--json",
                "--stdin",
                "--stdin-filename",
                "kestic-meta.json",
            ])
            .env("HOME", &home_dir)
            .env("XDG_CACHE_HOME", &cache_dir)
            .env("XDG_CONFIG_HOME", &xdg_config)
            .env("XDG_DATA_HOME", &xdg_data)
            .env("XDG_STATE_HOME", &xdg_state)
            .env("XDG_RUNTIME_DIR", private_runtime_dir())
            .env("RESTIC_PASSWORD", &pw)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn restic backup --stdin");
        backup
            .stdin
            .take()
            .expect("stdin")
            .write_all(&payload)
            .expect("write 200 KiB payload");
        let backup_out = backup.wait_with_output().expect("wait restic backup");
        assert!(
            backup_out.status.success(),
            "{label}: restic backup failed: {}",
            String::from_utf8_lossy(&backup_out.stderr)
        );
        let snap_id = String::from_utf8_lossy(&backup_out.stdout)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|v| v.get("message_type").and_then(|m| m.as_str()) == Some("summary"))
            .and_then(|v| {
                v.get("snapshot_id")
                    .and_then(|s| s.as_str())
                    .map(ToOwned::to_owned)
            })
            .expect("snapshot_id in restic backup JSON");

        let resolved = ResolvedRestic {
            binary: restic_bin,
            version: semver::Version::new(0, 18, 0),
        };
        let dest = Destination::new("RealDump", DestinationKind::Local { path: repo_dir })
            .expect("destination");
        let helper = dir.path().join("kestic");
        let runtime = ResticRuntime {
            resolved: &resolved,
            kestic_binary: &helper,
            secret_store: &store,
            clock: &clock,
            cache_dir: Some(&cache_dir),
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        };

        let bytes = dump_with_password_delivery(
            &dest,
            vec![
                "dump".into(),
                "--no-lock".into(),
                snap_id,
                "/kestic-meta.json".into(),
            ],
            &SecretValue::from_str_secret(&pw),
            &BackendCredentials::none(),
            &runtime,
            64,
            true,
        )
        .unwrap_or_else(|e| panic!("{label}: oversized real dump failed: {e:?}"));
        assert_eq!(bytes.len(), 65, "{label}: must return max_bytes + 1 bytes");
    }
}

// --- m1_s06_destination.rs ---

/// AC-M1-06-1: init empty local folder creates a repository and `restic snapshots` exits 0.
#[test]
fn ac_m1_06_1_local_destination_init_creates_repo() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("local-repo");
        fs::create_dir_all(&repo_dir).expect("mkdir");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let dest = Destination::new("Local Disk", DestinationKind::Local { path: repo_dir })
            .expect("dest");
        let pw = SecretValue::from_str_secret(strong_password());

        setup_destination(
            &dest,
            DestinationSetupMode::InitNew,
            &pw,
            &BackendCredentials::none(),
            &runtime,
        )
        .unwrap_or_else(|e| panic!("{label}: local init failed: {e}"));

        let snap_spec = ResticCommandSpec::for_destination(
            &rig.resolved.binary,
            &rig.helper,
            &dest,
            vec!["snapshots".to_string()],
        )
        .with_cache_dir(Some(&cache_dir));
        let snap_res = run_restic(
            &snap_spec,
            &dest,
            Some(&rig.store),
            &rig.clock,
            None,
            &[],
            |_| {},
        )
        .expect("snapshots");
        assert_eq!(
            snap_res.exit_code, 0,
            "{label}: snapshots after init failed: {:?}\nlogs: {:?}",
            snap_res.presentation, snap_res.log_lines
        );
    }
}

/// AC-M1-06-3: connect existing local repo with wrong password returns `WrongPassword` and saves
/// nothing to the secret store.
#[test]
fn ac_m1_06_3_local_connect_wrong_password_saves_nothing() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("local-repo");
        let _repo = copy_template_repo(&restic_bin, &repo_dir);
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let dest_wrong = Destination::new(
            "Wrong Pw Connect",
            DestinationKind::Local { path: repo_dir },
        )
        .expect("dest");
        let wrong_pw = SecretValue::from_str_secret(strong_password());
        let err = setup_destination(
            &dest_wrong,
            DestinationSetupMode::ConnectExisting,
            &wrong_pw,
            &BackendCredentials::none(),
            &runtime,
        )
        .expect_err("wrong password must fail");
        assert!(
            matches!(err, DestinationError::WrongPassword),
            "{label}: expected WrongPassword, got {err:?}"
        );
        assert_eq!(
            rig.store
                .get_secret(&dest_wrong.id, &SecretKind::Repo)
                .expect("get"),
            None,
            "failed connect must not store secret"
        );
    }
}

/// AC-M1-06-4 and AC-M1-19-3: connect existing local repo with right password stores the secret
/// without init, and `remove_destination_secrets` deletes it cleanly.
#[test]
fn ac_m1_06_4_and_19_3_local_connect_and_remove_secrets() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("local-repo");
        let repo = copy_template_repo(&restic_bin, &repo_dir);
        let pw = SecretValue::from_str_secret(&repo.password);
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let dest_ok = Destination::new(
            "Right Pw Connect",
            DestinationKind::Local { path: repo_dir },
        )
        .expect("dest");
        setup_destination(
            &dest_ok,
            DestinationSetupMode::ConnectExisting,
            &pw,
            &BackendCredentials::none(),
            &runtime,
        )
        .unwrap_or_else(|e| panic!("{label}: connect failed: {e}"));
        assert_eq!(
            rig.store
                .get_secret(&dest_ok.id, &SecretKind::Repo)
                .expect("get"),
            Some(pw)
        );

        remove_destination_secrets(&dest_ok, &rig.store).expect("remove secrets");
        assert_eq!(
            rig.store
                .get_secret(&dest_ok.id, &SecretKind::Repo)
                .expect("get"),
            None
        );
    }
}

/// AC-M1-06-7: missing local directory fails preflight with `Unreachable` without running restic.
#[test]
fn ac_m1_06_7_local_missing_dir_fails_preflight() {
    for (_label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let pw = SecretValue::from_str_secret(strong_password());

        let missing_dest = Destination::new(
            "Missing",
            DestinationKind::Local {
                path: dir.path().join("removed-mount"),
            },
        )
        .expect("dest");
        let missing_err = setup_destination(
            &missing_dest,
            DestinationSetupMode::ConnectExisting,
            &pw,
            &BackendCredentials::none(),
            &runtime,
        )
        .expect_err("missing folder must fail preflight");
        assert!(matches!(missing_err, DestinationError::Unreachable(_)));
    }
}

/// AC-M1-06-2: REST init with separate REST credentials (`RESTIC_REST_USERNAME`/`PASSWORD`) keeps
/// both passwords out of the repository URI.
#[test]
fn ac_m1_06_2_rest_destination_init_with_auth() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ErrorText) {
        let dir = TempDir::new().expect("tempdir");
        let server_dir = dir.path().join("rest-data");
        let server = kestic_test_support::tools::RestServerGuard::start_with_auth(&server_dir);

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let dest = Destination::new(
            "REST Auth",
            DestinationKind::Rest {
                url: server.url.clone(),
                username: Some("alice".to_string()),
            },
        )
        .expect("dest");
        let repo_pw_text = strong_password();
        let repo_pw = SecretValue::from_str_secret(&repo_pw_text);
        let rest_pw = SecretValue::from_str_secret(server.password());

        setup_destination(
            &dest,
            DestinationSetupMode::InitNew,
            &repo_pw,
            &BackendCredentials::rest(Some(rest_pw)),
            &runtime,
        )
        .unwrap_or_else(|e| panic!("{label}: REST init failed: {e}"));

        let repository_uri = dest.kind.repository_uri();
        assert_no_secret(
            &repository_uri,
            &repo_pw_text,
            "repository URI (repo password)",
        );
        assert_no_secret(
            &repository_uri,
            server.password(),
            "repository URI (REST password)",
        );
    }
}

/// AC-M1-06-6: wrong REST credentials fail with `AuthFailed` and save no secrets.
#[test]
fn ac_m1_06_6_rest_connect_wrong_auth_saves_nothing() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ErrorText) {
        let dir = TempDir::new().expect("tempdir");
        let server_dir = dir.path().join("rest-data");
        let server = kestic_test_support::tools::RestServerGuard::start_with_auth(&server_dir);
        let repo = copy_template_repo(&restic_bin, &server.repo_dir());
        let repo_pw = SecretValue::from_str_secret(&repo.password);

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let bad_auth_dest = Destination::new(
            "REST Bad Auth",
            DestinationKind::Rest {
                url: server.url,
                username: Some("alice".to_string()),
            },
        )
        .expect("dest");
        let wrong_rest_pw = SecretValue::from_str_secret(strong_password());
        let auth_err = setup_destination(
            &bad_auth_dest,
            DestinationSetupMode::ConnectExisting,
            &repo_pw,
            &BackendCredentials::rest(Some(wrong_rest_pw)),
            &runtime,
        )
        .expect_err("wrong REST auth must fail");
        assert!(
            matches!(auth_err, DestinationError::AuthFailed(_)),
            "{label}: expected AuthFailed, got {auth_err:?}"
        );
        assert_eq!(
            rig.store
                .get_secret(&bad_auth_dest.id, &SecretKind::Repo)
                .expect("get"),
            None
        );
    }
}

/// AC-M1-06-5: unreachable REST server fails preflight cleanly within 15 seconds.
#[test]
fn ac_m1_06_5_rest_unreachable_fails_preflight() {
    for (_label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let closed_port = kestic_test_support::tools::free_loopback_port();
        let down_dest = Destination::new(
            "REST Down",
            DestinationKind::Rest {
                url: format!("http://127.0.0.1:{closed_port}/alice"),
                username: Some("alice".to_string()),
            },
        )
        .expect("dest");
        let repo_pw = SecretValue::from_str_secret(strong_password());
        let rest_pw = SecretValue::from_str_secret(strong_password());
        let start = Instant::now();
        let down_err = setup_destination(
            &down_dest,
            DestinationSetupMode::ConnectExisting,
            &repo_pw,
            &BackendCredentials::rest(Some(rest_pw)),
            &runtime,
        )
        .expect_err("stopped server must fail");
        assert!(start.elapsed().as_secs() <= 15);
        assert!(matches!(down_err, DestinationError::Unreachable(_)));
    }
}

/// IDN / Umlaut hostnames must be translated to Punycode instead of failing URI parsing.
#[test]
fn rest_preflight_idn_umlaut_url_fails_cleanly() {
    let idn_dest = Destination::new(
        "REST IDN",
        DestinationKind::Rest {
            url: "http://ümlaut-test.invalid:1/pfäd".to_string(),
            username: None,
        },
    )
    .expect("idn dest");
    let idn_err = preflight_check_destination(&idn_dest, Duration::from_secs(2))
        .expect_err("nonexistent .invalid host should fail network/DNS, not URI syntax");
    let idn_msg = idn_err.to_string();
    assert!(
        !idn_msg.contains("invalid uri character"),
        "IDN URL must be Punycode-encoded before ureq call; got: {idn_msg}"
    );
}

/// AC-M1-20-2: wrong candidate password fails with `WrongPassword` and keeps the stored secret
/// unchanged.
#[test]
fn ac_m1_20_2_wrong_password_keeps_stored_secret() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, _real_pw_text) = rig.local_repo("Local", &repo_dir);
        let wrong_stored_pw = SecretValue::from_str_secret(strong_password());
        rig.store
            .set_secret(&dest.id, &SecretKind::Repo, &wrong_stored_pw)
            .expect("overwrite stale");

        let wrong_candidate = SecretValue::from_str_secret(strong_password());
        let err = verify_and_update_stored_password(&dest, &wrong_candidate, &runtime)
            .expect_err("wrong candidate must fail");
        assert!(matches!(err, DestinationError::WrongPassword), "{label}");
        assert_eq!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Repo)
                .expect("get"),
            Some(wrong_stored_pw)
        );
    }
}

/// AC-M1-20-1 and AC-M1-20-3: correct candidate password updates Secret Service without mutating
/// repository keys.
#[test]
fn ac_m1_20_1_and_20_3_update_password_without_key_mutation() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, real_pw_text) = rig.local_repo("Local", &repo_dir);
        let real_pw = SecretValue::from_str_secret(&real_pw_text);
        let wrong_stored_pw = SecretValue::from_str_secret(strong_password());
        rig.store
            .set_secret(&dest.id, &SecretKind::Repo, &wrong_stored_pw)
            .expect("overwrite stale");

        // Capture `restic key list --json` before password update (AC-M1-20-3).
        let keys_before = std::process::Command::new(&rig.resolved.binary)
            .args(["-r", &repo_dir.to_string_lossy(), "key", "list", "--json"])
            .env("RESTIC_PASSWORD", &real_pw_text)
            .env("RESTIC_CACHE_DIR", &rig.cache_dir)
            .output()
            .expect("key list before");
        assert!(keys_before.status.success());

        // AC-M1-20-1: Correct candidate updates Secret Service without touching repo keys.
        verify_and_update_stored_password(&dest, &real_pw, &runtime)
            .unwrap_or_else(|e| panic!("{label}: update stored pw failed: {e}"));
        assert_eq!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Repo)
                .expect("get"),
            Some(real_pw)
        );

        let keys_after = std::process::Command::new(&rig.resolved.binary)
            .args(["-r", &repo_dir.to_string_lossy(), "key", "list", "--json"])
            .env("RESTIC_PASSWORD", &real_pw_text)
            .env("RESTIC_CACHE_DIR", &rig.cache_dir)
            .output()
            .expect("key list after");
        assert_eq!(
            keys_before.stdout, keys_after.stdout,
            "{label}: keys mutated!"
        );
    }
}

#[test]
fn rest_preflight_handles_non_ascii_redirect_location_and_https_tls_without_panic() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    // 1. A 3xx redirect carrying an unescaped UTF-8 Location header still proves TCP+HTTP
    //    reachability and must not fail with `http: invalid uri character`.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock 302 listener");
    let port = listener.local_addr().expect("local_addr").port();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: https://synology.d\xc3\xa4ster.ch:6789/tuxedo-dave/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            let _ = stream.flush();
        }
    });

    let redirect_dest = Destination::new(
        "REST Redirect",
        DestinationKind::Rest {
            url: format!("http://127.0.0.1:{port}/tuxedo-dave\u{200B}"),
            username: None,
        },
    )
    .expect("redirect dest");
    preflight_check_destination(&redirect_dest, Duration::from_secs(2))
        .expect("302 with UTF-8 Location must still satisfy HTTP reachability preflight");
    let _ = handle.join();

    // 2. HTTPS preflight must configure NativeTls + PlatformVerifier without panicking on `https://`.
    let closed_port = kestic_test_support::tools::free_loopback_port();
    let https_dest = Destination::new(
        "REST HTTPS",
        DestinationKind::Rest {
            url: format!("https://127.0.0.1:{closed_port}/tuxedo-dave"),
            username: None,
        },
    )
    .expect("https dest");
    let err = preflight_check_destination(&https_dest, Duration::from_secs(2))
        .expect_err("closed HTTPS port must return Unreachable instead of panicking");
    assert!(matches!(err, DestinationError::Unreachable(_)));
}

// --- m5_s01_sftp_args.rs ---

fn restic(
    bin: &Path,
    repo: &str,
    options: &[String],
    password_file: &Path,
    sub: &[&str],
) -> Output {
    Command::new(bin)
        .arg("-r")
        .arg(repo)
        .args(options)
        .args(["--no-cache", "--password-file"])
        .arg(password_file)
        .args(sub)
        .env_remove("SSH_AUTH_SOCK")
        .output()
        .expect("run restic")
}

/// AC-M5-01-1 (d), AC-M5-01-2 (b): restic splits `sftp.args` like a shell, so the quoted
/// `UserKnownHostsFile` list and `-F` keep their spaces: with the server's key only in Kestic's
/// file below a folder with a space, `init` and `cat config` reach the repository at an absolute
/// path with a space; with that file empty, the same call fails (strict checking, no prompt).
#[test]
fn m5_01_sftp_args_with_spaces_reach_ssh_unsplit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("with space");
    let server = SftpServerGuard::start(&root.join("ssh server"));
    let paths = KnownHostsPaths {
        kestic: root.join("data dir").join("kestic").join("known_hosts"),
        user: root.join("home dir").join(".ssh").join("known_hosts"),
        system: "/etc/ssh/ssh_known_hosts".into(),
        ssh_config: Some(server.ssh_config.clone()),
    };
    fs::create_dir_all(paths.kestic.parent().expect("parent")).expect("mkdir kestic data");
    fs::write(&paths.kestic, format!("{}\n", server.known_hosts_line()))
        .expect("write known_hosts");
    let options = restic_options_for(&paths).expect("quotable paths");
    let password_file = root.join("pw");
    fs::write(&password_file, "kestic-sftp-test").expect("write password file");

    for (label, bin) in common::restic_binaries_latest() {
        let repo_dir = root.join(format!("repo {label}"));
        let repo = DestinationKind::Sftp {
            host: "127.0.0.1".to_string(),
            port: server.port,
            user: server.user.clone(),
            path: repo_dir.to_string_lossy().into_owned(),
        }
        .repository_uri();

        let init = restic(&bin, &repo, &options, &password_file, &["init"]);
        assert!(
            init.status.success(),
            "{label}: init over sftp failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        assert!(
            repo_dir.join("config").is_file(),
            "{label}: no repository at the absolute path with a space"
        );
        let cat = restic(&bin, &repo, &options, &password_file, &["cat", "config"]);
        assert!(
            cat.status.success(),
            "{label}: cat config failed: {}",
            String::from_utf8_lossy(&cat.stderr)
        );

        let sshd_log = root.join("ssh server").join("sshd.log");
        let log_before = fs::read_to_string(&sshd_log).expect("read sshd.log").len();
        fs::write(&paths.kestic, "").expect("empty known_hosts");
        let refused = restic(&bin, &repo, &options, &password_file, &["cat", "config"]);
        assert!(
            !refused.status.success(),
            "{label}: unknown server accepted"
        );
        let log_after = try_poll_within(Duration::from_secs(2), || {
            let content = fs::read_to_string(&sshd_log).expect("read sshd.log");
            let new_log = &content[log_before..];
            new_log
                .lines()
                .any(|l| l.contains("Connection closed by") && l.contains("[preauth]"))
                .then(|| new_log.to_string())
        });
        assert!(
            log_after.is_some(),
            "{label}: sshd log should show client closed connection before authentication: {}",
            &fs::read_to_string(&sshd_log).expect("read sshd.log")[log_before..]
        );
        assert_eq!(
            fs::read_to_string(&paths.kestic).expect("read kestic known_hosts"),
            "",
            "{label}: kestic known_hosts stayed empty"
        );
        assert!(
            !paths.user.exists(),
            "{label}: user known_hosts was not created"
        );
        fs::write(&paths.kestic, format!("{}\n", server.known_hosts_line()))
            .expect("restore known_hosts");
    }
}

// --- m6_s51_repo_version.rs ---

/// AC-M6-51-1 (b): a repository created by `init` has its format version read right after, as
/// `init --json` does not name it.
#[test]
fn ac_m6_51_1_init_reads_the_version() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::RepositoryFormat) {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).expect("mkdir");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
        let pw = SecretValue::from_str_secret(strong_password());
        let prepared = prepare_repository(
            &dest,
            DestinationSetupMode::InitNew,
            &pw,
            &BackendCredentials::none(),
            &rig.runtime(),
        )
        .unwrap_or_else(|e| panic!("{label}: init failed: {e}"));
        let id = prepared.repository_id.expect("ID from init");
        assert_eq!(id.as_str().len(), 64, "{label}: (a) ID");
        assert_eq!(id.format_version(), Some(2), "{label}: (b) version");
    }
}
