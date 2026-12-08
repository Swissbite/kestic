// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `destination`: connection test time limits, early stops and probe output.

use super::*;
use crate::destination::credentials::BackendCredentials;
use crate::destination::generic::EnvVar;
use crate::destination::known_hosts::{ChangedHostKey, HostKeyError, ScannedHostKey};
use crate::destination::sftp::{KnownHostsPaths, SshFailure};
use crate::model::{Destination, DestinationKind};
use crate::provider::ResolvedRestic;
use crate::restic::{ResticFailureKind, ResticRuntime, SECRET_KIND_REPO};
use crate::secrets::{SecretError, SecretStore, SecretValue};
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::restic_versions::{VersionDependent, all as restic_binaries_all};
use kestic_test_support::runtime_dir::private_runtime_dir;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn probe_with_timeout<'a>(
    resolved: &'a crate::provider::ResolvedRestic,
    kestic_binary: &'a Path,
    secret_store: &'a dyn crate::secrets::SecretStore,
    clock: &'a dyn crate::clock::Clock,
    runtime_dir: Option<&'a Path>,
    timeout: Duration,
) -> ProbeRuntime<'a> {
    let runtime = crate::restic::ResticRuntime {
        resolved,
        kestic_binary,
        secret_store,
        clock,
        cache_dir: None,
        runtime_dir,
        ssh_config: None,
    };
    ProbeRuntime {
        timeout: Some(timeout),
        ..ProbeRuntime::connection_test(&runtime)
    }
}

#[test]
fn retry_duration_is_not_read_as_http_status() {
    let missing = "Stat(<config/>) returned error, retrying after 1.403627s: Stat: The specified bucket does not exist";
    let refused = "Stat(<config/>) returned error, retrying after 401.5ms: dial tcp 127.0.0.1:9: connect: connection refused";
    let signature = "Stat(<config/>) returned error, retrying after 1.2s: Stat: The request signature we calculated does not match the signature you provided.";
    assert!(conclusive_retry_error(missing).is_some());
    assert_eq!(
        classify_probe(
            crate::restic::Transport::Other,
            1,
            Some("Stat: The specified bucket does not exist"),
            ""
        )
        .kind,
        ResticFailureKind::RepositoryMissing
    );
    // A bucket called `nosuchbucket` in the repository address is no missing bucket.
    assert_eq!(
        classify_probe(
            crate::restic::Transport::Other,
            10,
            Some("Fatal: repository does not exist: unable to open config file: Stat: The specified key does not exist.\nIs there a repository at the following location?\ns3:http://127.0.0.1:9000/nosuchbucket"),
            ""
        )
        .kind,
        ResticFailureKind::RepositoryMissing
    );
    assert!(!is_missing_bucket(
        "Is there a repository at the following location?\ns3:http://127.0.0.1:9000/nosuchbucket"
    ));
    assert!(is_missing_bucket(
        "Stat: The specified bucket does not exist"
    ));
    // A run keeps its own reading: a missing bucket is no permanent «repository missing».
    let run = crate::restic::classify_exit(
        1,
        Some("Fatal: unable to open config file: Stat: The specified bucket does not exist"),
        Vec::new(),
        "",
    );
    assert_ne!(run.kind, ResticFailureKind::RepositoryMissing);
    assert!(!run.kind.is_permanent());
    assert!(conclusive_retry_error(refused).is_some());
    assert!(conclusive_retry_error(signature).is_some());
    // The probe reports the error without the duration.
    let reported = |line: &str| {
        classify_probe(
            crate::restic::Transport::Other,
            1,
            conclusive_retry_error(line),
            "",
        )
        .kind
    };
    assert_eq!(reported(refused), ResticFailureKind::DestinationUnreachable);
    assert_eq!(
        reported(
            "Stat(<config/>) returned error, retrying after 403.2ms: Stat: The specified bucket does not exist"
        ),
        ResticFailureKind::RepositoryMissing
    );
    assert_eq!(reported(signature), ResticFailureKind::BackendAuthFailed);
    assert!(
        conclusive_retry_error(
            "Load(<lock/1>) returned error, retrying after 1.4s: unexpected HTTP 500"
        )
        .is_none()
    );
    assert!(conclusive_retry_error("Stat: The specified bucket does not exist").is_none());
    // M5-S01: a server's banner, passed on as a line of ssh, stops no probe.
    assert!(
        conclusive_retry_error("subprocess ssh: Maintenance, retrying after 1s: 401 Unauthorized")
            .is_none()
    );
    let refused_on_port = "Stat(<config/>) returned error, retrying after 508.8ms: Stat: Get \"http://127.0.0.1:40312/bucket/?location=\": dial tcp 127.0.0.1:40312: connect: connection refused";
    assert_eq!(
        crate::restic::classify_exit(1, Some(refused_on_port), Vec::new(), "").kind,
        ResticFailureKind::DestinationUnreachable
    );
    assert!(
    conclusive_retry_error(
        "Stat(<config/>) returned error, retrying after 1.403s: Stat: Please reduce your request rate."
    )
    .is_none()
);
}

/// Whether the process `pid` ends within 3 s; a zombie that waits to be reaped by its new
/// parent counts as ended.
fn process_ends(pid: &str) -> bool {
    for _ in 0..60 {
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => return true,
            Ok(stat)
                if stat
                    .rsplit(") ")
                    .next()
                    .is_some_and(|rest| rest.starts_with('Z')) =>
            {
                return true;
            }
            Ok(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    false
}

/// A restic that ignores SIGTERM (a backend program trapping it) is killed after the grace
/// period: the check still ends with «the server does not respond» and leaves no process.
#[test]
fn connection_test_kills_restic_that_ignores_sigterm() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("restic.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\ntrap '' TERM\necho $$ > '{}'\nsleep 60\n",
            pid_file.display()
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Stubborn",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_secs(1),
        ),
    );

    assert!(
        matches!(res, Err(DestinationError::NotResponding(_))),
        "a restic that ignores SIGTERM ends as not responding"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "killed after the grace period, took {:?}",
        started.elapsed()
    );
    let pid = fs::read_to_string(&pid_file).expect("restic started");
    assert!(
        !Path::new(&format!("/proc/{}", pid.trim())).exists(),
        "restic still runs"
    );
}

/// A process the backend leaves below restic (here a subshell) that keeps restic's output
/// open does not stretch the time limit: the whole process group is stopped.
#[test]
fn connection_test_stops_processes_below_restic() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("grandchild.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\n(echo $$ > /dev/null; sh -c 'echo $$ > \"{}\"; exec sleep 25'; true) &\nwait\n",
            pid_file.display()
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Wrapped",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_secs(1),
        ),
    );

    assert!(
        matches!(res, Err(DestinationError::NotResponding(_))),
        "the check ends as not responding"
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "the process below restic kept the check waiting {:?}",
        started.elapsed()
    );
    let pid = fs::read_to_string(&pid_file).expect("process below restic started");
    assert!(
        process_ends(pid.trim()),
        "the process below restic still runs"
    );
}

/// restic that ends by itself while a process it started keeps its output open: the check
/// gives up waiting for the output after the time limit and reports restic's own result.
#[test]
fn connection_test_does_not_wait_for_output_held_after_restic_ended() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("left-behind.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\nsh -c 'echo $$ > \"{}\"; exec sleep 30' &\nexit 0\n",
            pid_file.display()
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Lingering",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_secs(1),
        ),
    );

    assert!(
        res.is_ok_and(|r| r.result.exit_code == 0),
        "restic's own result counts"
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "waited {:?} for output held by a left-behind process",
        started.elapsed()
    );
    // The test started the left-behind process, so it ends it by its PID.
    let pid = fs::read_to_string(&pid_file).expect("left-behind process started");
    Command::new("kill")
        .arg(pid.trim())
        .status()
        .expect("stop the left-behind process");
}

/// #485-1b: when a probe exits early while a process-group member holds stderr open, `Watchdog`
/// kills the process group immediately at the time limit before `Watchdog::stop` can cancel it.
#[test]
fn connection_test_kills_left_behind_group_member_after_early_exit() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("holder.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\nsh -c 'echo $$ > \"{}\"; exec sleep 60' &\n\
             while [ ! -s \"{}\" ]; do sleep 0.01; done\nexit 1\n",
            pid_file.display(),
            pid_file.display(),
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "EarlyExit",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_millis(200),
        ),
    );

    assert!(
        res.is_ok_and(|r| r.result.exit_code == 1),
        "#485-1b: probe reports restic's own exit code"
    );
    let pid = fs::read_to_string(&pid_file).expect("holder pid");
    assert!(
        process_ends(pid.trim()),
        "#485-1b: Watchdog must kill the left-behind group member at the time limit"
    );
}

/// #485-1b: if a short-lived probe exits with stderr closed while a background child still holds
/// stdout open, `execute_probe_command` bounds the stdout wait to `timeout`, kills the lingering
/// process group, and reports restic's own exit code.
#[test]
fn connection_test_does_not_hang_when_stdout_held_open_after_stderr_closes() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("stdout-holder.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             sh -c 'echo $$ > \"{}\"; exec 2>/dev/null; exec sleep 30' &\n\
             while [ ! -s \"{}\" ]; do sleep 0.01; done\n\
             exit 0\n",
            pid_file.display(),
            pid_file.display(),
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "StdoutHolder",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_millis(200),
        ),
    );

    assert!(
        res.is_ok_and(|r| r.result.exit_code == 0),
        "#485-1b: probe reports restic's own exit code"
    );
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "#485-1b: stdout wait bounded by timeout (took {:?})",
        started.elapsed()
    );
    let pid = fs::read_to_string(&pid_file).expect("holder pid");
    assert!(
        process_ends(pid.trim()),
        "#485-1b: lingering stdout holder must be killed after timeout"
    );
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
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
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
        fn set_secret(&self, _: &str, _: &str, _: &SecretValue) -> Result<(), SecretError> {
            Err(SecretError::LockedOrPromptRequired("locked".to_string()))
        }
        fn get_secret(&self, _: &str, _: &str) -> Result<Option<SecretValue>, SecretError> {
            Err(SecretError::LockedOrPromptRequired("locked".to_string()))
        }
        fn delete_secret(&self, _: &str, _: &str) -> Result<(), SecretError> {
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
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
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
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &helper,
        secret_store: &LockedStore,
        clock: &clock,
        cache_dir: None,
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };

    assert!(
        preflight_check_with_restic(&dest, &runtime).is_ok(),
        "a locked password store is no unreachable destination"
    );
    assert!(
        !marker.exists(),
        "restic started without the secret variable"
    );
}

/// A connection test whose restic does not answer ends after the time limit with «the server
/// does not respond» and stops restic.
#[test]
fn connection_test_stops_restic_that_does_not_answer() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("restic.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n",
            pid_file.display()
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Slow",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_secs(1),
        ),
    );

    assert!(
        matches!(res, Err(DestinationError::NotResponding(_))),
        "expected DestinationError::NotResponding"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "waited {:?}",
        started.elapsed()
    );
    let pid = fs::read_to_string(&pid_file).expect("restic started");
    assert!(
        !Path::new(&format!("/proc/{}", pid.trim())).exists(),
        "restic still runs"
    );
}

/// The connection test waits at most 15 s for restic; setup has no limit.
#[test]
fn connection_test_limit_is_15_seconds() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let resolved = ResolvedRestic {
        binary: dir.path().join("restic"),
        version: semver::Version::new(0, 18, 0),
    };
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
    assert_eq!(
        ProbeRuntime::connection_test(&runtime).timeout,
        Some(Duration::from_secs(15))
    );
    assert_eq!(ProbeRuntime::without_timeout(&runtime).timeout, None);
    assert_eq!(
        ProbeRuntime::setup(DestinationSetupMode::ConnectExisting, &runtime).timeout,
        Some(Duration::from_secs(15)),
        "connecting an existing repository has the same limit"
    );
    assert_eq!(
        ProbeRuntime::setup(DestinationSetupMode::InitNew, &runtime).timeout,
        None,
        "init has no limit"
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
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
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

/// Updating the stored repository password reads the repository like connecting does: a
/// conclusive retry error stops restic at once, and the stored password stays.
#[test]
fn password_update_stops_early_and_keeps_the_stored_password() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(
        &script,
        "#!/bin/sh\n\
         echo 'Stat(<config/>) returned error, retrying after 1.2s: Stat: The request signature we calculated does not match the signature you provided.' >&2\n\
         sleep 30\n\
         exit 1\n",
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).expect("repo dir");
    let dest =
        Destination::new("Revoked", DestinationKind::Local { path: repo }).expect("destination");
    let store = crate::secrets::InMemorySecretStore::new();
    let old_password = strong_password();
    store
        .set_secret(
            dest.id.as_str(),
            SECRET_KIND_REPO,
            &SecretValue::from_str_secret(&old_password),
        )
        .expect("store password");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let started = std::time::Instant::now();

    let kestic_binary = dir.path().join("kestic");
    let res = verify_and_update_stored_password(
        &dest,
        &SecretValue::from_str_secret(strong_password()),
        &ResticRuntime {
            resolved: &resolved,
            kestic_binary: &kestic_binary,
            secret_store: &store,
            clock: &clock,
            cache_dir: None,
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        },
    );

    assert!(
        matches!(res, Err(DestinationError::AuthFailed(_))),
        "a rejected login ends the check with AuthFailed"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "stopped early, took {:?}",
        started.elapsed()
    );
    assert!(
        store
            .get_secret(dest.id.as_str(), SECRET_KIND_REPO)
            .expect("read store")
            .is_some_and(|v| v.as_str().expect("utf-8") == old_password),
        "stored password unchanged"
    );
}

/// A line that is no UTF-8 does not end the reading: the time limit still stops restic.
#[test]
fn connection_test_reads_on_after_a_line_that_is_no_utf8() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(
        &script,
        "#!/bin/sh\nprintf '\\377\\n' >&2\nexec sleep 60\n",
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Slow",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let res = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_secs(1),
        ),
    );

    assert!(
        matches!(res, Err(DestinationError::NotResponding(_))),
        "expected DestinationError::NotResponding"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "waited {:?}",
        started.elapsed()
    );
}

/// A runtime directory of its own (mode 0700), so its `kestic/pw/` holds only this test's files.
fn own_runtime_dir() -> tempfile::TempDir {
    let dir = tempfile::TempDir::new().expect("runtime dir");
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    dir
}

/// Runs a connection probe with `script` as restic and `runtime_dir` as `$XDG_RUNTIME_DIR`.
fn probe_with_script(
    work: &Path,
    script: &str,
    runtime_dir: Option<&Path>,
    password: &str,
) -> Result<ProbeOutput, DestinationError> {
    let binary = work.join("restic");
    kestic_test_support::tools::write_executable(&binary, script);
    let resolved = ResolvedRestic {
        binary,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Probe",
        DestinationKind::Local {
            path: work.to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let store = crate::secrets::InMemorySecretStore::default();
    let kestic_bin = work.join("kestic");
    run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(password),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &kestic_bin,
            &store,
            &clock,
            runtime_dir,
            Duration::from_secs(1),
        ),
    )
}

/// The names in `<runtime>/kestic/pw/`.
fn password_files(runtime: &Path) -> Vec<String> {
    fs::read_dir(runtime.join("kestic/pw"))
        .expect("pw dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect()
}

/// AC-M6-02-9: a connection probe passes the repository password to restic through a private
/// file in `$XDG_RUNTIME_DIR/kestic/pw/`, never through argv, and removes it afterwards.
#[test]
fn ac_m6_02_9_probe_password_file_in_runtime_dir() {
    let work = tempfile::TempDir::new().expect("work dir");
    let runtime = own_runtime_dir();
    let rec = work.path().join("rec");
    fs::create_dir(&rec).expect("rec dir");
    let script = format!(
        "#!/bin/sh\nrec='{rec}'\nprintf '%s\\n' \"$@\" > \"$rec/argv\"\n\
         while [ $# -gt 0 ]; do [ \"$1\" = --password-file ] && f=\"$2\"; shift; done\n\
         printf '%s' \"$f\" > \"$rec/path\"\nstat -c %a \"$f\" > \"$rec/mode\"\n\
         cp \"$f\" \"$rec/content\"\nexit 1\n",
        rec = rec.display()
    );
    let password = strong_password();

    let res = probe_with_script(work.path(), &script, Some(runtime.path()), &password);

    assert!(res.is_ok(), "the probe ran restic");
    let path = PathBuf::from(fs::read_to_string(rec.join("path")).expect("path recorded"));
    // (a) the file lies in the runtime directory's `kestic/pw/`
    assert_eq!(
        path.parent(),
        Some(runtime.path().join("kestic/pw").as_path()),
        "password file directory"
    );
    // (b) only the owner can read it
    assert_eq!(
        fs::read_to_string(rec.join("mode")).expect("mode").trim(),
        "600"
    );
    // (c) it holds exactly the password, without a newline
    assert!(
        fs::read(rec.join("content")).expect("content") == password.as_bytes(),
        "password file content differs"
    );
    // (d) the password is not in restic's arguments
    assert_no_secret(
        &fs::read_to_string(rec.join("argv")).expect("argv"),
        &password,
        "(d) restic's arguments",
    );
    // (e) the file is gone after the probe
    assert!(!path.exists(), "password file left behind");
    assert!(password_files(runtime.path()).is_empty(), "pw/ is empty");
}

/// AC-M6-02-9: a probe stopped at its time limit leaves no password file.
#[test]
fn ac_m6_02_9_probe_killed_at_limit_leaves_no_password_file() {
    let work = tempfile::TempDir::new().expect("work dir");
    let runtime = own_runtime_dir();
    let marker = work.path().join("started");
    let script = format!(
        "#!/bin/sh\ntrap '' TERM\ntouch '{}'\nsleep 60\n",
        marker.display()
    );

    let res = probe_with_script(
        work.path(),
        &script,
        Some(runtime.path()),
        &strong_password(),
    );

    assert!(
        matches!(res, Err(DestinationError::NotResponding(_))),
        "stopped at the time limit"
    );
    assert!(marker.exists(), "restic ran");
    assert!(
        password_files(runtime.path()).is_empty(),
        "no password file after the kill"
    );
}

/// AC-M6-02-9: without a usable `$XDG_RUNTIME_DIR` a probe ends with a defined error before
/// restic starts; there is no fallback to `/tmp`.
#[test]
fn ac_m6_02_9_probe_without_runtime_dir_runs_no_restic() {
    let work = tempfile::TempDir::new().expect("work dir");
    let marker = work.path().join("started");
    let script = format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display());
    let open = tempfile::TempDir::new().expect("open dir");
    fs::set_permissions(open.path(), fs::Permissions::from_mode(0o755)).expect("chmod 0755");
    let missing = work.path().join("missing");
    let cases: [(&str, Option<&Path>); 4] = [
        ("unset", None),
        ("relative", Some(Path::new("run/user"))),
        ("nonexistent", Some(&missing)),
        ("others can enter", Some(open.path())),
    ];
    for (label, runtime_dir) in cases {
        let res = probe_with_script(work.path(), &script, runtime_dir, &strong_password());
        assert!(
            matches!(res, Err(DestinationError::PasswordFile(_))),
            "{label}: defined error"
        );
        assert!(!marker.exists(), "{label}: restic did not start");
    }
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
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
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

/// AC-M6-20-3: when restic exits on `unable to start the sftp session` before forwarding ssh's
/// stderr, `login_failure` against a server without `Subsystem sftp` recovers `SubsystemRefused`.
#[test]
fn ac_m6_20_3_login_failure_recovers_refused_subsystem() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let server = kestic_test_support::sftp_server::SftpServerGuard::start_without_sftp(
        &dir.path().join("sshd"),
    );
    let known_hosts = dir.path().join("known_hosts");
    fs::write(&known_hosts, format!("{}\n", server.known_hosts_line())).expect("write known_hosts");
    let paths = KnownHostsPaths {
        kestic: known_hosts,
        user: dir.path().join("user_known_hosts"),
        system: dir.path().join("missing_sys_known_hosts"),
        ssh_config: Some(server.ssh_config.clone()),
    };
    let failure = known_hosts::login_failure("127.0.0.1", server.port, &server.user, &paths);
    assert!(
        matches!(
            failure,
            Some(SshFailure::SubsystemRefused(ref line))
                if line.contains("subsystem request failed on channel")
        ),
        "expected SubsystemRefused, got {failure:?}"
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

#[test]
fn abort_on_conclusive_retry_error_does_not_wait_for_lingering_stdout_and_kills_group() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    let pid_file = dir.path().join("grandchild.pid");
    kestic_test_support::tools::write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             sh -c 'trap \"\" TERM; echo $$ > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; exec sleep 30' _ '{}' &\n\
             until [ -s '{}' ]; do sleep 0.01; done\n\
             echo 'Stat(<config/>) returned error, retrying after 1.0s: unexpected HTTP response (403): 403 Forbidden' >&2\n\
             sleep 30\n",
            pid_file.display(),
            pid_file.display(),
        ),
    );
    let resolved = ResolvedRestic {
        binary: script,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "AbortHang",
        DestinationKind::Local {
            path: dir.path().to_path_buf(),
        },
    )
    .expect("destination");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let helper = dir.path().join("kestic");
    let started = std::time::Instant::now();

    let store = crate::secrets::InMemorySecretStore::default();
    let out = run_with_temp_repo_password_file(
        &dest,
        mode_subcommand(DestinationSetupMode::ConnectExisting),
        &SecretValue::from_str_secret(strong_password()),
        &BackendCredentials::none(),
        probe_with_timeout(
            &resolved,
            &helper,
            &store,
            &clock,
            Some(private_runtime_dir()),
            Duration::from_secs(10),
        ),
    )
    .expect("abort should return conclusive probe output");

    assert_ne!(out.result.exit_code, 0);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "aborted probe hung waiting on lingering stdout: {:?}",
        started.elapsed()
    );
    let pid = fs::read_to_string(&pid_file).expect("grandchild pid file");
    assert!(
        process_ends(pid.trim()),
        "grandchild must be killed after abort"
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

/// AC-M7-470-2 (b): Real `restic dump --no-lock` on an oversized `/kestic-meta.json` across both
/// restic 0.18.0 and latest returns `Ok` with `max_bytes + 1` bytes without failing on SIGPIPE.
#[test]
fn ac_m7_470_2_dump_real_restic_oversized_file_returns_capped_bytes() {
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let store = crate::secrets::InMemorySecretStore::default();
    let payload = vec![b'M'; 200 * 1024];

    for (label, restic_bin) in
        restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M7-470-2"))
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let cache_dir = dir.path().join("cache");
        let home_dir = dir.path().join("home");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");
        fs::create_dir_all(&cache_dir).expect("mkdir cache");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let pw = strong_password();

        let init_status = Command::new(&restic_bin)
            .args(["--no-cache", "-r"])
            .arg(&repo_dir)
            .arg("init")
            .env("HOME", &home_dir)
            .env("XDG_CACHE_HOME", &cache_dir)
            .env("RESTIC_PASSWORD", &pw)
            .stdin(Stdio::null())
            .status()
            .expect("run restic init");
        assert!(init_status.success(), "{label}: restic init must succeed");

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
