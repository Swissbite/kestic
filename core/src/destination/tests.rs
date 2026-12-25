// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `destination`: preflight reachability, setup modes, and host-key checks.

use super::*;
use crate::destination::credentials::BackendCredentials;
use crate::destination::generic::EnvVar;
use crate::destination::known_hosts::{ChangedHostKey, HostKeyError, ScannedHostKey};
use crate::model::{Destination, DestinationId, DestinationKind};
use crate::provider::ResolvedRestic;
use crate::restic::{ResticFailureKind, ResticRuntime};
use crate::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::strong_password;
use kestic_test_support::runtime_dir::private_runtime_dir;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn fake_resolved(binary: PathBuf) -> ResolvedRestic {
    ResolvedRestic {
        binary,
        version: semver::Version::new(0, 18, 0),
    }
}

fn test_runtime<'a>(
    resolved: &'a ResolvedRestic,
    kestic_binary: &'a Path,
    secret_store: &'a dyn SecretStore,
    clock: &'a dyn crate::clock::Clock,
    runtime_dir: Option<&'a Path>,
) -> ResticRuntime<'a> {
    ResticRuntime {
        resolved,
        kestic_binary,
        secret_store,
        clock,
        cache_dir: None,
        runtime_dir,
        ssh_config: None,
    }
}

/// The check before a run does not give up on a connection error restic retries: a backend
/// that answers within the time limit after one reset connection passes.
#[test]
fn restic_preflight_waits_out_a_passing_connection_error() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(
        &script,
        "#!/bin/sh\n\
         echo 'Load(<config/0000000000>, 0, 0) returned error, retrying after 552ms: read tcp 10.0.0.1:5000->192.0.2.4:443: read: connection reset by peer' >&2\n\
         sleep 2\n\
         echo '{}'\n\
         exit 0\n",
    );
    let resolved = fake_resolved(script);
    let dest = Destination::new(
        "Cloud",
        DestinationKind::Generic {
            url: "b2:bucket:laptop".to_string(),
            env: Vec::new(),
        },
    )
    .expect("destination");
    let store = crate::secrets::InMemorySecretStore::new();
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &helper,
        secret_store: &store,
        clock: &clock,
        cache_dir: None,
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };

    assert!(
        preflight_check_with_restic(&dest, &runtime).is_ok(),
        "a backend that answers after one reset connection is reachable"
    );
}

/// A password store that cannot be read says nothing about the destination: the pre-check of
/// a generic destination passes and leaves the error to the run.
#[test]
fn restic_preflight_passes_when_the_password_store_fails() {
    struct LockedStore;
    impl SecretStore for LockedStore {
        fn set_secret(
            &self,
            _: &DestinationId,
            _: &SecretKind,
            _: &SecretValue,
        ) -> Result<(), SecretError> {
            Err(SecretError::LockedOrPromptRequired("locked".to_string()))
        }
        fn get_secret(
            &self,
            _: &DestinationId,
            _: &SecretKind,
        ) -> Result<Option<SecretValue>, SecretError> {
            Err(SecretError::LockedOrPromptRequired("locked".to_string()))
        }
        fn delete_secret(&self, _: &DestinationId, _: &SecretKind) -> Result<(), SecretError> {
            Err(SecretError::LockedOrPromptRequired("locked".to_string()))
        }
    }
    let dir = tempfile::TempDir::new().expect("tempdir");
    let marker = dir.path().join("started");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(
        &script,
        &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    );
    let resolved = fake_resolved(script);
    let dest = Destination::new(
        "Cloud",
        DestinationKind::Generic {
            url: "b2:bucket:laptop".to_string(),
            env: vec![EnvVar {
                name: "B2_ACCOUNT_KEY".to_string(),
                secret: true,
                value: None,
            }],
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let runtime = test_runtime(
        &resolved,
        &helper,
        &LockedStore,
        &clock,
        Some(private_runtime_dir()),
    );

    assert!(
        preflight_check_with_restic(&dest, &runtime).is_ok(),
        "a locked password store is no unreachable destination"
    );
    assert!(
        !marker.exists(),
        "restic started without the secret variable"
    );
}

/// Setting up in mode `connect` stops restic at a conclusive retry error, as the connection
/// test does; `init` lets restic run to its end.
#[test]
fn setup_connect_stops_early_and_init_runs_to_end() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(
        &script,
        "#!/bin/sh\n\
         echo 'Stat(<config/>) returned error, retrying after 1.2s: Stat: The request signature we calculated does not match the signature you provided.' >&2\n\
         sleep 3\n\
         exit 1\n",
    );
    let resolved = fake_resolved(script);
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).expect("repo dir");
    let dest =
        Destination::new("Revoked", DestinationKind::Local { path: repo }).expect("destination");
    let helper = dir.path().join("kestic");
    let store = crate::secrets::InMemorySecretStore::new();
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &helper,
        secret_store: &store,
        clock: &clock,
        cache_dir: None,
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };
    let password = SecretValue::from_str_secret(strong_password());
    let setup = |mode| {
        let started = std::time::Instant::now();
        let res = setup_destination(
            &dest,
            mode,
            &password,
            &BackendCredentials::none(),
            &runtime,
        );
        (res, started.elapsed())
    };

    let (connect, connect_took) = setup(DestinationSetupMode::ConnectExisting);
    assert!(
        matches!(connect, Err(DestinationError::AuthFailed(_))),
        "connect: a rejected login stops restic with AuthFailed"
    );
    assert!(
        connect_took < Duration::from_secs(2),
        "connect stopped early, took {connect_took:?}"
    );

    let (init, init_took) = setup(DestinationSetupMode::InitNew);
    assert!(init.is_err(), "init: the stand-in fails");
    assert!(
        init_took >= Duration::from_secs(3),
        "init ran to its end, took {init_took:?}"
    );
}

/// A run stopped by Kestic's own host key check records the error's text; its kind is read back
/// through the markers, so each text starts with its marker.
#[test]
fn host_key_error_texts_start_with_their_markers() {
    let unknown = DestinationError::HostKeyUnknown(Box::new(ScannedHostKey {
        name: "[nas.local]:2222".to_string(),
        host: "nas.local".to_string(),
        port: 2222,
        key_type: "ssh-ed25519".to_string(),
        key: "AAAA".to_string(),
        fingerprint_sha256: "SHA256:x".to_string(),
    }));
    assert!(
        unknown
            .to_string()
            .to_lowercase()
            .starts_with(crate::restic::HOST_KEY_UNKNOWN_MARKER),
        "{unknown}"
    );
    let changed = DestinationError::HostKeyChanged(ChangedHostKey::in_file(Path::new(
        "/home/u/.ssh/known_hosts",
    )));
    assert!(
        changed
            .to_string()
            .to_lowercase()
            .starts_with(crate::restic::HOST_KEY_CHANGED_MARKER),
        "{changed}"
    );
}

/// A host key that cannot be checked for another reason than a server that does not answer
/// (here a jump host in the ssh configuration) stops restic before every access, with the
/// reason, but does not make the destination unreachable.
#[test]
fn uncheckable_host_key_stops_restic_but_is_reachable() {
    // Kestic's known_hosts paths come from `HOME`: the test runs in a temp home.
    kestic_test_support::gui::run_with_temp_home(
        "destination::tests::uncheckable_host_key_stops_restic_but_is_reachable",
        "KESTIC_CORE_JUMP_HOST_INNER",
        |_| uncheckable_host_key(),
    );
}

fn uncheckable_host_key() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let config = dir.path().join("ssh_config");
    fs::write(
        &config,
        "Host behind-gateway\n  ProxyJump gateway.invalid\n",
    )
    .expect("config");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(&script, "#!/bin/sh\nexit 0\n");
    let resolved = fake_resolved(script);
    let dest = Destination::new(
        "Behind",
        DestinationKind::Sftp {
            host: "behind-gateway".to_string(),
            port: 22,
            user: "anna".to_string(),
            path: "/srv/backups".to_string(),
        },
    )
    .expect("destination");
    let store = crate::secrets::InMemorySecretStore::new();
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &helper,
        secret_store: &store,
        clock: &clock,
        cache_dir: None,
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: Some(&config),
    };

    let checked = verify_sftp_host_key(&dest, Some(&config));
    assert!(
        matches!(
            checked,
            Err(DestinationError::HostKeyCheck(HostKeyError::JumpHost(_)))
        ),
        "the run's own check names the jump host: {checked:?}"
    );
    let preflight = preflight_check_with_restic(&dest, &runtime);
    assert!(
        matches!(
            preflight,
            Err(DestinationError::HostKeyCheck(HostKeyError::JumpHost(_)))
        ),
        "the pre-check stops restic with the reason: {preflight:?}"
    );
    let reachable = reachability(preflight_check_with_restic(&dest, &runtime));
    assert!(reachable.is_ok(), "reachable: {reachable:?}");
}

/// Which errors of the pre-check mean «the server answered, restic must not connect»: the
/// maintenance start and the availability probe both count them as reachable.
#[test]
fn host_key_errors_that_stop_at_the_key() {
    let jump = DestinationError::HostKeyCheck(HostKeyError::JumpHost("nas".to_string()));
    let tool = DestinationError::HostKeyCheck(HostKeyError::Tool {
        program: "ssh".to_string(),
        detail: "x".to_string(),
    });
    let no_answer = DestinationError::HostKeyCheck(HostKeyError::NoAnswer {
        program: "ssh-keyscan".to_string(),
        secs: 10,
    });
    let changed = DestinationError::HostKeyChanged(ChangedHostKey::in_file(Path::new(
        "/home/u/.ssh/known_hosts",
    )));
    assert!(jump.stops_at_host_key(), "jump host");
    assert!(tool.stops_at_host_key(), "failing tool");
    assert!(changed.stops_at_host_key(), "changed key");
    assert!(!no_answer.stops_at_host_key(), "no answer is unreachable");
    assert!(
        !DestinationError::Unreachable("x".to_string()).stops_at_host_key(),
        "unreachable"
    );
}

/// AC-M6-20-3: a login banner containing `subsystem request failed on channel` before a
/// mid-session connection drop is not misclassified as `sftp_unavailable`, whereas ssh's last
/// line when the SFTP session failed to start is kept as `raw_detail`.
#[test]
fn ac_m6_20_3_banner_before_network_drop_is_not_sftp_unavailable() {
    let dropped = classify_probe(
        crate::restic::Transport::Sftp,
        1,
        Some("connection reset by peer"),
        "subprocess ssh: subsystem request failed on channel 0\nFatal: connection reset by peer",
    );
    assert_eq!(dropped.kind, ResticFailureKind::DestinationUnreachable);
    assert_eq!(
        sftp::sftp_subsystem_refused(dropped.raw_detail.as_deref().unwrap_or_default()),
        None,
        "banner before mid-session drop must not become sftp_unavailable"
    );

    let refused = classify_probe(
        crate::restic::Transport::Sftp,
        1,
        None,
        "subprocess ssh: subsystem request failed on channel 0\n\
         Fatal: unable to open repository: unable to start the sftp session",
    );
    assert_eq!(refused.kind, ResticFailureKind::DestinationUnreachable);
    assert_eq!(
        refused.raw_detail.as_deref(),
        Some("subprocess ssh: subsystem request failed on channel 0")
    );
}
