// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination integration tests against real `sshd` and real dual-restic binaries.

use kestic_core::clock::FakeClock;
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::dump_with_password_delivery;
use kestic_core::destination::known_hosts::{TOOL_TIMEOUT, login_failure};
use kestic_core::destination::sftp::{KnownHostsPaths, SshFailure};
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::ResticRuntime;
use kestic_core::secrets::{InMemorySecretStore, SecretValue};
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::restic_versions::{VersionDependent, all as restic_binaries_all};
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::sftp_server::SftpServerGuard;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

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
        restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M7-470-2"))
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let cache_dir = dir.path().join("cache");
        let home_dir = dir.path().join("home");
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
