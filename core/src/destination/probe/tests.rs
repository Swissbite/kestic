// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for `destination::probe`: timeouts, process-group stops, and runtime password files.

use super::super::setup::{DestinationError, DestinationSetupMode, mode_subcommand};
use super::*;
use crate::destination::credentials::BackendCredentials;
use crate::model::{Destination, DestinationKind};
use crate::provider::ResolvedRestic;
use crate::restic::ResticRuntime;
use crate::secrets::{SecretStore, SecretValue};
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::runtime_dir::private_runtime_dir;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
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

fn probe_with_timeout<'a>(
    resolved: &'a ResolvedRestic,
    kestic_binary: &'a Path,
    secret_store: &'a dyn SecretStore,
    clock: &'a dyn crate::clock::Clock,
    runtime_dir: Option<&'a Path>,
    timeout: Duration,
) -> ProbeRuntime<'a> {
    let runtime = test_runtime(resolved, kestic_binary, secret_store, clock, runtime_dir);
    ProbeRuntime {
        timeout: Some(timeout),
        ..ProbeRuntime::connection_test(&runtime)
    }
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
    let resolved = fake_resolved(script);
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
    let resolved = fake_resolved(script);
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
    let resolved = fake_resolved(script);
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
    let resolved = fake_resolved(script);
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
    let resolved = fake_resolved(script);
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
    let resolved = fake_resolved(script);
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

/// A line that is no UTF-8 does not end the reading: the time limit still stops restic.
#[test]
fn connection_test_reads_on_after_a_line_that_is_no_utf8() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let script = dir.path().join("restic");
    kestic_test_support::tools::write_executable(
        &script,
        "#!/bin/sh\nprintf '\\377\\n' >&2\nexec sleep 60\n",
    );
    let resolved = fake_resolved(script);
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
    let resolved = fake_resolved(script);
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
