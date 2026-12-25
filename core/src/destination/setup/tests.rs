// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::provider::ResolvedRestic;
use kestic_test_support::password::strong_password;
use kestic_test_support::runtime_dir::private_runtime_dir;
use std::path::Path;

#[test]
fn destination_error_failure_kind_maps_all_known_variants() {
    let scanned = ScannedHostKey {
        name: "host".into(),
        host: "host".into(),
        port: 22,
        key_type: "ssh-ed25519".into(),
        key: "AAAA".into(),
        fingerprint_sha256: "SHA256:abc".into(),
    };
    assert_eq!(
        DestinationError::Unreachable("down".into()).failure_kind(),
        Some(ResticFailureKind::DestinationUnreachable)
    );
    assert_eq!(
        DestinationError::NotResponding("timeout".into()).failure_kind(),
        Some(ResticFailureKind::DestinationUnreachable)
    );
    assert_eq!(
        DestinationError::AuthFailed("denied".into()).failure_kind(),
        Some(ResticFailureKind::BackendAuthFailed)
    );
    assert_eq!(
        DestinationError::SshKeyRejected("key".into()).failure_kind(),
        Some(ResticFailureKind::BackendAuthFailed)
    );
    assert_eq!(
        DestinationError::WrongPassword.failure_kind(),
        Some(ResticFailureKind::WrongPassword)
    );
    assert_eq!(
        DestinationError::HostKeyUnknown(Box::new(scanned)).failure_kind(),
        Some(ResticFailureKind::HostKeyUnknown)
    );
    assert_eq!(
        DestinationError::HostKeyChanged(ChangedHostKey::in_file(Path::new("/tmp/known_hosts")))
            .failure_kind(),
        Some(ResticFailureKind::HostKeyChanged)
    );
    assert_eq!(
        DestinationError::UntrustedTls("cert".into()).failure_kind(),
        Some(ResticFailureKind::CertificateUntrusted)
    );
    assert_eq!(
        DestinationError::RepositoryMissing("no repo".into()).failure_kind(),
        Some(ResticFailureKind::RepositoryMissing)
    );
    assert_eq!(
        DestinationError::CommandFailed {
            exit_code: 1,
            message: "locked".into(),
            kind: ResticFailureKind::RepositoryLocked,
        }
        .failure_kind(),
        Some(ResticFailureKind::RepositoryLocked)
    );
    assert_eq!(
        DestinationError::NotWritable("ro".into()).failure_kind(),
        None
    );
}

/// AC-M6-21-1: restic's filesystem permission-denied / read-only messages are recognised, while
/// SSH authentication lines and filenames containing the phrase are not.
#[test]
fn is_permission_denied_error_distinguishes_fs_refusals() {
    assert!(is_permission_denied_error(
        "Fatal: create repository at sftp://u@nas:22//volume1/NetBackup/test-ssh-backup failed: MkdirAll /volume1/NetBackup/test-ssh-backup/snapshots: permission denied"
    ));
    assert!(is_permission_denied_error(
        "Fatal: create repository failed: mkdir /mnt/ro/repo: read-only file system"
    ));
    assert!(is_permission_denied_error(
        "Fatal: create repository at sftp://u@h:22/rw/repo failed: MkdirAll rw/repo/keys: sftp: \"Read only file system\" (SSH_FX_FAILURE)"
    ));
    assert!(is_permission_denied_error(
        "Fatal: create repository at sftp://u@h:22/rw/repo failed: MkdirAll rw/repo/keys: sftp: \"Permission denied\" (SSH_FX_PERMISSION_DENIED)"
    ));
    assert!(is_permission_denied_error(
        "Fatal: unable to open config file: Lstat /srv/blocked/config: permission denied\nIs there a repository at the following location?\nsftp://u@h:22//srv/blocked"
    ));
    assert!(!is_permission_denied_error(
        "Fatal: create repository at sftp://u@h:22/rw/repo failed: MkdirAll rw/repo/keys: sftp: \"Failure\" (SSH_FX_FAILURE)"
    ));
    assert!(!is_permission_denied_error(
        "subprocess ssh: u@h: Permission denied (publickey)."
    ));
    assert!(!is_permission_denied_error(
        "Fatal: open /srv/permission denied/config: no such file or directory"
    ));
}

#[test]
fn sftp_unavailable_detail_ignores_banner_before_non_sftp_fatal_line() {
    let banner_then_fatal = DestinationError::Unreachable(
        "subprocess ssh: subsystem request failed on channel 0\nFatal: connection reset by peer"
            .to_string(),
    );
    assert_eq!(banner_then_fatal.sftp_unavailable_detail(), None);

    let real_refusal = DestinationError::Unreachable(
        "subprocess ssh: subsystem request failed on channel 0\n\
         Fatal: unable to open repository: unable to start the sftp session"
            .to_string(),
    );
    assert_eq!(
        real_refusal.sftp_unavailable_detail().as_deref(),
        Some("subprocess ssh: subsystem request failed on channel 0")
    );
}

fn run_mock_dump(script_body: &str, max_bytes: u64) -> (Vec<u8>, Duration) {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(&script, script_body);
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "OversizedDump",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let store = crate::secrets::InMemorySecretStore::default();
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &helper,
        secret_store: &store,
        clock: &clock,
        cache_dir: None,
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };
    let started = Instant::now();
    let bytes = dump_with_password_delivery(
        &dest,
        vec![
            "dump".to_string(),
            "snap".to_string(),
            "/kestic-meta.json".to_string(),
        ],
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        &runtime,
        max_bytes,
        false,
    )
    .expect("dump succeeds once max_bytes + 1 is captured");
    (bytes, started.elapsed())
}

/// AC-M7-470-2 (b): `dump_with_password_delivery` closes stdout once `max_bytes + 1` is read,
/// returning the captured bytes promptly without failing on SIGPIPE.
#[test]
fn ac_m7_470_2_dump_closes_oversized_stdout_promptly() {
    let (bytes, elapsed) = run_mock_dump(
        "#!/bin/sh\n\
         i=0\n\
         while [ \"$i\" -lt 4096 ]; do\n\
           printf '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n\
           i=$((i + 1))\n\
         done\n\
         sleep 30\n",
        64,
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "dump stalled instead of closing oversized stdout promptly: {elapsed:?}"
    );
    assert_eq!(
        bytes.len(),
        65,
        "dump must stop at max_bytes + 1 rather than buffering/draining the entire stream"
    );
}

/// AC-M7-470-2 (b): When a child writes `max_bytes + 1` bytes and then pauses without hitting
/// a second write/EPIPE, the watchdog stops it promptly instead of waiting 15 s for `NotResponding`.
#[test]
fn ac_m7_470_2_dump_stops_child_that_pauses_after_exceeding_cap() {
    let (bytes, elapsed) = run_mock_dump(
        "#!/bin/sh\n\
         printf '%065d' 0\n\
         sleep 30\n",
        64,
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "dump waited for connection-test timeout instead of stopping child promptly: {elapsed:?}"
    );
    assert_eq!(bytes.len(), 65);
}
