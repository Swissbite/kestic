// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `SIGTERM` handling (`AC-M6-36-1` to `AC-M6-36-4`), `CancelRun` (`AC-M1-10-1`, `AC-M1-10-3`),
//! `ConfirmQuit` stop reason (#482), and SFTP cancel/`SIGTERM` lock cleanup (#485-1c).

use crate::common;
use common::VersionDependent;

use common::daemon_rig::{TestDaemon, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fakes::{StdFakes, notifications_for};
use common::fixtures::{
    LocalBackupFixture, RawSnapshot, add_folder_backup, add_local_backup, backup_dir,
    connect_local_repo, seed_local_destination, write_incompressible_dataset,
};
use common::isolation::{
    ResticVariant, latest_variant, restic_binaries_latest, restic_variants_all,
    restic_variants_latest, run_isolated_test, run_isolated_test_with_keyring,
};
use common::release::serve;
use common::restic_spy::{ResticWrapper, restic_cmd, send_signal};
use common::revision::UpdateNow;
use common::state_wait::runtime_state;
use common::{
    CapturedKesticSignal, KesticSignalCollector, find_kestic_binary, start_fake_notifications,
    start_fake_sni_watcher, wait_for_file,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, ResticProvider, Run, RunKind, RunStatus,
    Schedule, Source, TimeOfDay,
};
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_core::restore::RestoreTarget;
use kestic_core::run::history::{BackupRuntimeState, RunHistory};
use kestic_daemon::dbus_api::{
    BackendSecrets, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient, RestoreRequest,
    SnapshotQueryRequest,
};
use kestic_daemon::service::{DaemonOutcome, install_stop_signal};
use kestic_test_support::process::{KillOnDrop, catches_sigterm, is_process_alive};
use kestic_test_support::release_mock::{ReleaseFiles, Route, TestSigningKey, asset_path};
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::find_lock_file;
use kestic_test_support::wait::{try_poll_every, wait_until, wait_until_within};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;

/// 09:00 in Zurich: the daily 12:00 slots of the backups are three hours away.
const NOW: time::OffsetDateTime = datetime!(2026-12-01 08:00:00 UTC);
const NOW_RFC3339: &str = "2026-12-01T08:00:00Z";
static STDERR_SEQ: AtomicUsize = AtomicUsize::new(0);

/// Processes whose command line mentions `needle` (restic working on a repository).
fn processes_mentioning(needle: &str) -> Vec<u32> {
    fs::read_dir("/proc")
        .expect("read /proc")
        .map_while(Result::ok)
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != std::process::id())
        .filter(|pid| {
            fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|cmd| String::from_utf8_lossy(&cmd).contains(needle))
        })
        .filter(|pid| is_process_alive(*pid))
        .collect()
}

fn history_runs(state_dir: &Path) -> Vec<Run> {
    RunHistory::open(state_dir)
        .expect("open history")
        .list_runs()
        .expect("list runs")
}

fn runs_of(runs: &[Run], pred: impl Fn(&Run) -> bool) -> Vec<Run> {
    runs.iter().filter(|r| pred(r)).cloned().collect()
}

fn wait_exit(child: &mut Child, limit: Duration) -> (ExitStatus, Duration) {
    let start = Instant::now();
    let status = try_poll_every(limit, Duration::from_millis(20), || {
        child.try_wait().expect("try_wait")
    })
    .unwrap_or_else(|| panic!("the daemon did not end within {limit:?}"));
    (status, start.elapsed())
}

struct BinaryDaemon {
    child: KillOnDrop,
    ready: PathBuf,
    stderr: PathBuf,
}

impl BinaryDaemon {
    fn spawn(
        binary: &Path,
        root: &Path,
        sub: &str,
        bus: &str,
        extra_args: &[&str],
        env: &[(&str, &str)],
    ) -> Self {
        let (cfg_path, state_dir) = daemon_paths(root, sub);
        let dir = root.join(sub);
        fs::create_dir_all(&dir).expect("mkdir daemon dir");
        let ready = dir.join("daemon.ready");
        let _ = fs::remove_file(&ready);
        let seq = STDERR_SEQ.fetch_add(1, Ordering::Relaxed);
        let stderr = dir.join(format!("daemon-{seq}.stderr"));
        let mut cmd = Command::new(binary);
        cmd.args([
            "daemon",
            "--no-monitors",
            "--no-job-view",
            "--no-portal-inhibit",
            "--suppress-ui-spawn",
            "--bus-name",
            bus,
            "--config-path",
            &cfg_path.to_string_lossy(),
            "--state-dir",
            &state_dir.to_string_lossy(),
            "--ready-file",
            &ready.to_string_lossy(),
        ])
        .args(extra_args)
        .envs(env.iter().copied())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr).expect("daemon stderr file"));
        let child = KillOnDrop::spawn(&mut cmd, "kestic daemon");
        Self {
            child,
            ready,
            stderr,
        }
    }

    fn wait_ready(&self) {
        wait_for_file(&self.ready, Duration::from_secs(20));
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap_or_default()
    }
}

fn seed_overdue_backup(
    root: &Path,
    variant: &ResticVariant,
    sub: &str,
) -> (Backup, PathBuf, String) {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    write_incompressible_dataset(&src_dir, 48, 1024 * 1024);
    let (dest, password) = seed_local_destination(root, &variant.bin, "Large", &repo_dir);
    let mut backup =
        Backup::new("Large", Source::folder(&src_dir), dest.id.clone()).expect("backup");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    let mut cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: variant.bin.clone(),
        },
        ..Default::default()
    };
    cfg.destinations.push(dest);
    cfg.backups.push(backup.clone());
    save_config(&cfg_path, &cfg).expect("save config");
    let history = RunHistory::open(&state_dir).expect("open history");
    let mut state = history
        .get_backup_runtime_state(&backup.id)
        .expect("runtime state");
    state.baseline_at = Some(NOW - time::Duration::days(2));
    history
        .upsert_backup_runtime_state(&backup.id, &state)
        .expect("seed baseline");
    (backup, repo_dir, password)
}

fn lock_files(repo_dir: &Path) -> usize {
    fs::read_dir(repo_dir.join("locks")).map_or(0, std::iter::Iterator::count)
}

struct PausedResticGuard(Vec<u32>);

impl PausedResticGuard {
    fn resume(mut self) {
        while let Some(pid) = self.0.pop() {
            send_signal(pid, "CONT");
        }
    }
}

impl Drop for PausedResticGuard {
    fn drop(&mut self) {
        for &pid in &self.0 {
            drop(
                Command::new("kill")
                    .args(["-CONT", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status(),
            );
        }
    }
}

/// Waits until real `restic` holds a hex lock file on `repo_dir` and pauses its PIDs.
fn wait_and_pause_restic(repo_dir: &Path, repo_needle: &str) -> PausedResticGuard {
    let locks_dir = repo_dir.join("locks");
    wait_until_within(Duration::from_secs(20), "restic holds a lock", || {
        find_lock_file(&locks_dir).is_some() && !processes_mentioning(repo_needle).is_empty()
    });
    let pids = processes_mentioning(repo_needle);
    assert!(!pids.is_empty(), "precondition: restic runs");
    let guard = PausedResticGuard(pids);
    for &pid in &guard.0 {
        send_signal(pid, "STOP");
    }
    guard
}

/// AC-M6-36-1 (a)–(e): a scheduled backup ends cleanly when the daemon process gets `SIGTERM`.
#[test]
fn ac_m6_36_1_sigterm_ends_a_backup_cleanly() {
    run_isolated_test_with_keyring(
        "ac_m6_36_1_sigterm_ends_a_backup_cleanly",
        "KESTIC_M6_36_1_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let (_notif_conn, notifications) = start_fake_notifications();
            let binary = find_kestic_binary();
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-36-1"))
            {
                let sub = variant.sub("S36A");
                let bus = variant.bus_name("S36A");
                let (backup, repo_dir, password) = seed_overdue_backup(root, &variant, &sub);
                let (_, state_dir) = daemon_paths(root, &sub);
                let repo_text = repo_dir.to_string_lossy().into_owned();

                let mut daemon = BinaryDaemon::spawn(
                    &binary,
                    root,
                    &sub,
                    &bus,
                    &["--fake-now", NOW_RFC3339],
                    &[],
                );
                daemon.wait_ready();
                let paused = wait_and_pause_restic(&repo_dir, &repo_text);

                send_signal(daemon.pid(), "TERM");
                paused.resume();
                let (status, _) = wait_exit(&mut daemon.child, Duration::from_secs(15));

                assert!(
                    processes_mentioning(&repo_text).is_empty(),
                    "AC-M6-36-1 (a): no restic left on {repo_text} ({}):\n{}",
                    variant.label,
                    daemon.log()
                );
                let runs = history_runs(&state_dir);
                let run = runs_of(&runs, |r| r.backup_id() == Some(&backup.id))
                    .into_iter()
                    .next()
                    .expect("the backup's run");
                let log = run
                    .log_path()
                    .as_ref()
                    .and_then(|p| fs::read_to_string(p).ok())
                    .unwrap_or_default();
                assert!(
                    log.contains("signal terminated received"),
                    "AC-M6-36-1 (a): restic logs the SIGTERM ({}): {log}",
                    variant.label
                );
                let locks = restic_cmd(&variant.bin, &repo_dir, &password)
                    .args(["list", "locks", "--no-lock", "--no-cache"])
                    .output()
                    .expect("restic list locks");
                assert!(locks.status.success(), "restic list locks");
                assert_eq!(
                    String::from_utf8_lossy(&locks.stdout).trim(),
                    "",
                    "AC-M6-36-1 (b): no lock in the repository ({})",
                    variant.label
                );
                assert_eq!(
                    run.status(),
                    RunStatus::Interrupted,
                    "AC-M6-36-1 (c) ({})",
                    variant.label
                );
                assert_eq!(
                    run.interruption_reason(),
                    Some(kestic_i18n::codes::InterruptionReason::Stop),
                    "AC-M6-36-1 (c): stop interruption_reason ({})",
                    variant.label
                );
                assert!(
                    run.finished_at().is_some(),
                    "AC-M6-36-1 (c): end time ({})",
                    variant.label
                );
                let rs = runtime_state(&state_dir, &backup.id);
                assert_eq!(rs.backoff_attempt, 0, "AC-M6-36-1 (d): no backoff");
                assert_eq!(rs.last_failure_at, None, "AC-M6-36-1 (d): no failure");
                for event in ["backupFailed", "backupWarning"] {
                    assert!(
                        notifications_for(&notifications, event).is_empty(),
                        "AC-M6-36-1 (d): no {event} notification"
                    );
                }
                assert_eq!(status.code(), Some(0), "AC-M6-36-1 (e) ({})", variant.label);

                let mut again = BinaryDaemon::spawn(
                    &binary,
                    root,
                    &sub,
                    &bus,
                    &["--fake-now", NOW_RFC3339],
                    &[],
                );
                again.wait_ready();
                wait_until_within(Duration::from_secs(20), "the backup runs again", || {
                    runs_of(&history_runs(&state_dir), |r| {
                        r.backup_id() == Some(&backup.id) && r.id() != run.id()
                    })
                    .iter()
                    .any(|r| r.status() != RunStatus::Pending)
                });
                send_signal(again.pid(), "TERM");
                let (again_status, _) = wait_exit(&mut again.child, Duration::from_secs(15));
                assert_eq!(again_status.code(), Some(0));
            }
        },
    );
}

/// AC-M1-10-1 & AC-M1-10-3: `CancelRun` sends `SIGTERM` to real restic while it holds a lock,
/// ends the run `Cancelled` (in `RunUpdated` and `GetRunDetail`), and leaves zero locks.
#[test]
fn ac_m1_10_1_and_10_3_cancel_run_sends_sigterm_and_leaves_zero_locks() {
    run_isolated_test(
        "ac_m1_10_1_and_10_3_cancel_run_sends_sigterm_and_leaves_zero_locks",
        "KESTIC_M1_S10_CANCEL",
        |root| {
            for (label, restic_bin) in restic_binaries_latest() {
                let sub = root.join(label);
                let repo_dir = sub.join("repo");
                let src_dir = sub.join("src");
                fs::create_dir_all(&repo_dir).expect("mkdir repo");
                write_incompressible_dataset(&src_dir, 48, 1024 * 1024);

                let bus_name = kestic_test_support::bus::test_bus_name("CancelTest_", label);
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(label, &bus_name, &restic_bin),
                );
                let client = &daemon.client;

                let dest = Destination::new(
                    format!("Cancel Repo ({label})"),
                    DestinationKind::Local {
                        path: repo_dir.clone(),
                    },
                )
                .expect("valid dest");
                let repo_password = connect_local_repo(client, &restic_bin, &dest);

                let backup = Backup::new(
                    format!("Dataset ({label})"),
                    Source::folder(&src_dir),
                    dest.id,
                )
                .expect("valid backup");
                let backup_id = client.add_backup(&backup).expect("add backup");

                let signals = KesticSignalCollector::start(
                    &bus_name,
                    KESTIC_OBJECT_PATH,
                    KESTIC_INTERFACE_V1,
                );

                let run_id = client.start_backup(&backup_id).expect("StartBackup");
                let repo_text = repo_dir.to_string_lossy().into_owned();
                let paused = wait_and_pause_restic(&repo_dir, &repo_text);

                client.cancel_run(&run_id).expect("CancelRun");
                paused.resume();

                let captured = signals.wait_until(Duration::from_secs(15), |sigs| {
                    sigs.iter().any(|s| {
                        if let CapturedKesticSignal::RunUpdated(json) = s
                            && let Ok(run) = serde_json::from_str::<Run>(json)
                        {
                            return run.id().as_str() == run_id
                                && run.status() != RunStatus::Running;
                        }
                        false
                    })
                });
                let final_run = captured
                    .iter()
                    .rev()
                    .find_map(|s| {
                        if let CapturedKesticSignal::RunUpdated(json) = s
                            && let Ok(run) = serde_json::from_str::<Run>(json)
                            && run.id().as_str() == run_id
                            && run.status() != RunStatus::Running
                        {
                            return Some(run);
                        }
                        None
                    })
                    .expect("final RunUpdated");
                assert_eq!(
                    final_run.status(),
                    RunStatus::Cancelled,
                    "[{label}] expected Cancelled status after CancelRun, got {:?}",
                    final_run.status()
                );
                let detail = client.get_run_detail(&run_id).expect("GetRunDetail");
                assert_eq!(detail.run.status(), RunStatus::Cancelled);

                let locks_out = Command::new(&restic_bin)
                    .args([
                        "-r",
                        &repo_dir.to_string_lossy(),
                        "list",
                        "locks",
                        "--no-lock",
                    ])
                    .env("RESTIC_PASSWORD", &repo_password)
                    .env("RESTIC_CACHE_DIR", sub.join("restic-cache"))
                    .output()
                    .expect("restic list locks");
                assert!(
                    locks_out.status.success(),
                    "[{label}] restic list locks failed: {}",
                    String::from_utf8_lossy(&locks_out.stderr)
                );
                assert_eq!(
                    String::from_utf8_lossy(&locks_out.stdout).trim(),
                    "",
                    "[{label}] expected 0 locks after SIGTERM cancel"
                );

                daemon.stop();
                let _ = fs::remove_dir_all(&sub);
            }
        },
    );
}

struct SignalRig {
    daemon: TestDaemon,
    wrapper: ResticWrapper,
    clock: Arc<FakeClock>,
    _fakes: StdFakes,
}

fn signal_rig(root: &Path, sub: &str, bus: &str, variant: &ResticVariant) -> SignalRig {
    let stop = install_stop_signal().expect("SIGTERM handler");
    let fakes = StdFakes::start_with_power(false, 80.0);
    let wrapper = ResticWrapper::create(&root.join(sub).join("wrapper"), &variant.bin);
    let clock = Arc::new(FakeClock::new(NOW));
    let mut opts = TestDaemonOpts::new(sub, bus, &wrapper.path, clock.clone());
    opts.stop_signal = Some(stop);
    let daemon = spawn_test_daemon(root, opts);
    SignalRig {
        daemon,
        wrapper,
        clock,
        _fakes: fakes,
    }
}

fn signal_self() -> Instant {
    let at = Instant::now();
    send_signal(std::process::id(), "TERM");
    at
}

fn new_folder(root: &Path, name: &str) -> RestoreTarget {
    RestoreTarget::NewFolder {
        dir: root.join(name).to_string_lossy().into_owned(),
    }
}

fn restore_request(dest: &Destination, snapshot_id: &str, target: RestoreTarget) -> RestoreRequest {
    RestoreRequest {
        destination_id: dest.id.as_str().to_string(),
        snapshot_id: snapshot_id.to_string(),
        selection: Vec::new(),
        target,
        overwrite: Default::default(),
        preview_id: None,
    }
}

fn calls_that_would_start_restic(
    client: &KesticClient,
    a: &Destination,
    b: &Destination,
    root: &Path,
    b_password: &str,
    a_backup: &BackupId,
    snapshot_b: &str,
) -> Vec<(&'static str, bool)> {
    let new_dest = Destination::new(
        "New",
        DestinationKind::Local {
            path: root.join("new-repo"),
        },
    )
    .expect("dest");
    vec![
        (
            "StartBackup",
            client.start_backup(a_backup.as_str()).is_err(),
        ),
        (
            "StartRestore",
            client
                .start_restore(&restore_request(b, snapshot_b, new_folder(root, "after")))
                .is_err(),
        ),
        (
            "StartSnapshotQuery",
            client
                .start_snapshot_query(&SnapshotQueryRequest::ls(b.id.as_str(), snapshot_b, "/"))
                .is_err(),
        ),
        (
            "TestDestinationConnection",
            !matches!(
                client.test_destination_connection(
                    b,
                    "connect",
                    b_password,
                    &BackendSecrets::default()
                ),
                Ok(r) if r.ok
            ),
        ),
        (
            "AddDestination",
            client
                .add_destination(&new_dest, "connect", b_password, &BackendSecrets::default())
                .is_err(),
        ),
        (
            "UpdateDestination",
            client
                .update_destination_now(a, "connect", "", &BackendSecrets::default(), true)
                .is_err(),
        ),
        (
            "UpdateDestinationPassword",
            client
                .update_destination_password(b.id.as_str(), b_password)
                .is_err(),
        ),
    ]
}

struct Busy {
    a: LocalBackupFixture,
    a2: Backup,
    b: LocalBackupFixture,
    snap_b: String,
    tester: thread::JoinHandle<bool>,
    install_id: String,
    managed: PathBuf,
    a2_state_before: BackupRuntimeState,
    _mock: kestic_test_support::release_mock::ReleaseMock,
}

fn make_busy(root: &Path, rig: &SignalRig, variant: &ResticVariant) -> Busy {
    let client = &rig.daemon.client;
    let wrapper = &rig.wrapper;
    let a = add_local_backup(client, &variant.bin, root, "S36B", "A1", |_| {});
    let a2 = add_folder_backup(client, &root.join("S36B/src-A2"), &a.dest.id, "A2", |_| {});
    let snap_a = backup_dir(
        &variant.bin,
        &a.repo_dir,
        &a.password,
        &a.src_dir,
        &RawSnapshot {
            tag: "",
            time: "2026-11-30 12:00:00",
            host: "h",
        },
    );
    wrapper.fail("forget", 1, "forget fails");
    client.start_backup(&a.backup_id_str).expect("A1 backup");
    wait_until("A1 ends with forget pending", || {
        client.get_state().is_ok_and(|s| {
            s.backups
                .iter()
                .any(|b| b.backup.id == a.backup.id && b.pending_forget && b.active_run.is_none())
        })
    });
    wrapper.clear_fail("forget");
    let b = add_local_backup(client, &variant.bin, root, "S36B", "B1", |_| {});
    let snap_b = backup_dir(
        &variant.bin,
        &b.repo_dir,
        &b.password,
        &b.src_dir,
        &RawSnapshot {
            tag: "",
            time: "2026-11-30 12:00:00",
            host: "h",
        },
    );

    wrapper.hold_lingering("forget", Some(Duration::from_secs(3)), false);
    client
        .run_destination_maintenance(a.dest.id.as_str())
        .expect("maintenance A");
    wrapper.wait_for('P', "forget", 1, Duration::from_secs(10));
    client
        .start_restore(&restore_request(
            &a.dest,
            &snap_a,
            new_folder(root, "restore-a"),
        ))
        .expect("restore A waits");
    wrapper.hold("backup");
    client.start_backup(&b.backup_id_str).expect("B1 backup");
    wrapper.wait_for('S', "backup", 2, Duration::from_secs(10));
    wrapper.hold("restore");
    client
        .start_restore(&restore_request(
            &b.dest,
            &snap_b,
            new_folder(root, "restore-b"),
        ))
        .expect("restore B");
    wrapper.wait_for('S', "restore", 1, Duration::from_secs(10));
    wrapper.hold("ls");
    client
        .start_snapshot_query(&SnapshotQueryRequest::ls(b.dest.id.as_str(), &snap_b, "/"))
        .expect("query");
    wrapper.wait_for('S', "ls", 1, Duration::from_secs(10));
    wrapper.hold("cat");
    let test_client = KesticClient::connect("net.daester.Kestic.S36B", KESTIC_OBJECT_PATH)
        .expect("second client");
    let (b_dest, b_pw) = (b.dest.clone(), b.password.clone());
    let tester = thread::spawn(move || {
        test_client
            .test_destination_connection(&b_dest, "connect", &b_pw, &BackendSecrets::default())
            .is_ok_and(|r| r.ok)
    });
    wrapper.wait_for('S', "cat", 1, Duration::from_secs(10));
    let key = TestSigningKey::generate("kestic-test-release");
    let files = ReleaseFiles::signed("0.99.0", &key);
    let archive = asset_path("0.99.0", &files.archive_name("amd64"));
    let mock = serve(
        &files,
        &key,
        vec![(archive.clone(), Route::StallAfterHeaders)],
    );
    let install_id = client.start_restic_install().expect("install");
    wait_until("archive requested", || mock.requests().contains(&archive));
    let data_dir = kestic_data_dir(
        env::var_os("HOME").as_deref(),
        env::var_os("XDG_DATA_HOME").as_deref(),
    )
    .expect("data dir");
    let managed = app_managed_binary(&data_dir);
    fs::create_dir_all(managed.parent().expect("managed dir")).expect("mkdir managed dir");
    fs::write(&managed, b"previous restic").expect("write previous app-managed restic");
    client.start_all_backups().expect("start all");
    let a2_state_before = runtime_state(&rig.daemon.state_dir, &a2.id);

    Busy {
        a,
        a2,
        b,
        snap_b,
        tester,
        install_id,
        managed,
        a2_state_before,
        _mock: mock,
    }
}

/// AC-M6-36-2 (a)–(d): every restic process gets `SIGTERM`, the runs end as interrupted, nothing
/// starts after the signal, and a running restic installation is cancelled.
#[test]
fn ac_m6_36_2_sigterm_stops_every_restic_process() {
    run_isolated_test_with_keyring(
        "ac_m6_36_2_sigterm_stops_every_restic_process",
        "KESTIC_M6_36_2_INNER",
        |root| {
            let variant = latest_variant();
            let rig = signal_rig(root, "S36B", "net.daester.Kestic.S36B", &variant);
            let client = &rig.daemon.client;
            let wrapper = &rig.wrapper;

            let Busy {
                a,
                a2,
                b,
                snap_b,
                tester,
                install_id,
                managed,
                a2_state_before,
                _mock,
            } = make_busy(root, &rig, &variant);

            let repo_calls_before = wrapper.started_repo_count();
            signal_self();
            wait_until_within(Duration::from_secs(5), "restic forget gets SIGTERM", || {
                !wrapper.of('T', "forget").is_empty()
            });
            let install = client
                .get_restic_install_status(&install_id)
                .expect("install status");
            rig.clock.advance(Duration::from_hours(3));
            let refused = calls_that_would_start_restic(
                client,
                &a.dest,
                &b.dest,
                root,
                &b.password,
                &a2.id,
                &snap_b,
            );
            let still_stopping = client.get_state();
            assert!(
                still_stopping.is_ok(),
                "precondition: the calls came while the daemon was stopping: {still_stopping:?}"
            );

            let state_dir = rig.daemon.state_dir.clone();
            let outcome = rig.daemon.wait_stopped(Duration::from_secs(15));
            assert_eq!(outcome, Ok(DaemonOutcome::RanAndStopped));
            assert!(!tester.join().expect("connection test thread"));

            for sub in ["forget", "backup", "restore", "ls", "cat"] {
                assert!(
                    !wrapper.of('T', sub).is_empty(),
                    "AC-M6-36-2 (a): restic {sub} got SIGTERM: {:?}",
                    wrapper.entries()
                );
            }
            let runs = history_runs(&state_dir);
            let maintenance = runs_of(&runs, |r| {
                r.kind() == RunKind::Maintenance && r.destination_id() == &a.dest.id
            });
            let restores_a = runs_of(&runs, |r| {
                matches!(r.kind(), RunKind::Restore { .. }) && r.destination_id() == &a.dest.id
            });
            let restores_b = runs_of(&runs, |r| {
                matches!(r.kind(), RunKind::Restore { .. }) && r.destination_id() == &b.dest.id
            });
            let backups_b = runs_of(&runs, |r| r.backup_id() == Some(&b.backup.id));
            for (what, list) in [
                ("maintenance A", &maintenance),
                ("waiting restore A", &restores_a),
                ("restore B", &restores_b),
                ("backup B", &backups_b),
            ] {
                assert_eq!(list.len(), 1, "AC-M6-36-2 (b): one {what} run: {list:?}");
                assert_eq!(
                    list[0].status(),
                    RunStatus::Interrupted,
                    "AC-M6-36-2 (b): {what} interrupted"
                );
                assert_eq!(
                    list[0].interruption_reason(),
                    Some(kestic_i18n::codes::InterruptionReason::Stop),
                    "AC-M6-36-2 (b): {what} stop interruption_reason"
                );
                assert!(
                    list[0].finished_at().is_some(),
                    "AC-M6-36-2 (b): {what} has an end time"
                );
            }
            assert!(
                runs_of(&runs, |r| r.backup_id() == Some(&a2.id)).is_empty(),
                "AC-M6-36-2 (b): the queued backup has no row"
            );
            assert_eq!(
                runtime_state(&state_dir, &a2.id),
                a2_state_before,
                "AC-M6-36-2 (b): the queued backup stays due"
            );
            assert_eq!(
                wrapper.started_repo_count(),
                repo_calls_before,
                "AC-M6-36-2 (c): no restic after SIGTERM: {:?}",
                wrapper.entries()
            );
            for (call, refused) in refused {
                assert!(
                    refused,
                    "AC-M6-36-2 (c): {call} is refused while the daemon stops"
                );
            }
            assert_eq!(install.state, "cancelled", "AC-M6-36-2 (d)");
            assert_eq!(
                fs::read(&managed).expect("app-managed restic"),
                b"previous restic",
                "AC-M6-36-2 (d): the app-managed restic is unchanged"
            );
        },
    );
}

/// AC-M6-36-2 (e): a backup stopped in its `forget` keeps that `forget` pending.
#[test]
fn ac_m6_36_2_e_forget_interrupted_keeps_forget_pending() {
    run_isolated_test_with_keyring(
        "ac_m6_36_2_e_forget_interrupted_keeps_forget_pending",
        "KESTIC_M6_36_2E_INNER",
        |root| {
            let variant = latest_variant();
            let rig = signal_rig(root, "S36E", "net.daester.Kestic.S36E", &variant);
            let client = &rig.daemon.client;
            let fx = add_local_backup(client, &variant.bin, root, "S36E", "F", |_| {});
            rig.wrapper.hold("forget");
            client.start_backup(&fx.backup_id_str).expect("backup");
            rig.wrapper
                .wait_for('S', "forget", 1, Duration::from_secs(20));
            signal_self();
            assert_eq!(
                rig.daemon.wait_stopped(Duration::from_secs(15)),
                Ok(DaemonOutcome::RanAndStopped)
            );
            let state_dir = daemon_paths(root, "S36E").1;
            let runs = runs_of(&history_runs(&state_dir), |r| {
                r.backup_id() == Some(&fx.backup.id)
            });
            assert_eq!(runs.len(), 1, "{runs:?}");
            assert_eq!(runs[0].status(), RunStatus::Interrupted, "AC-M6-36-2 (e)");
            assert_eq!(
                runs[0].exit_code(),
                Some(0),
                "precondition: the backup itself ended"
            );
            assert!(
                runtime_state(&state_dir, &fx.backup.id).pending_forget,
                "AC-M6-36-2 (e): forget stays pending"
            );
        },
    );
}

/// AC-M6-36-3 (a)–(e): one deadline for all restic processes, then `SIGKILL` of what is left.
#[test]
fn ac_m6_36_3_one_deadline_then_sigkill_of_the_tree() {
    run_isolated_test_with_keyring(
        "ac_m6_36_3_one_deadline_then_sigkill_of_the_tree",
        "KESTIC_M6_36_3_INNER",
        |root| {
            let variant = latest_variant();
            let rig = signal_rig(root, "S36C", "net.daester.Kestic.S36C", &variant);
            let client = &rig.daemon.client;
            let wrapper = &rig.wrapper;
            let first = add_local_backup(client, &variant.bin, root, "S36C", "Slow", |_| {});
            let second = add_local_backup(client, &variant.bin, root, "S36C", "Stuck", |_| {});
            wrapper.fail("forget", 1, "forget fails");
            client
                .start_backup(&second.backup_id_str)
                .expect("forget pending");
            wait_until("second ends", || {
                client.get_state().is_ok_and(|s| {
                    s.backups.iter().any(|b| {
                        b.backup.id == second.backup.id
                            && b.pending_forget
                            && b.active_run.is_none()
                    })
                })
            });
            wrapper.clear_fail("forget");
            wrapper.hold_lingering("backup", Some(Duration::from_secs(4)), true);
            wrapper.hold_lingering("forget", None, true);
            client
                .start_backup(&first.backup_id_str)
                .expect("slow backup");
            client
                .run_destination_maintenance(second.dest.id.as_str())
                .expect("stuck maintenance");
            wrapper.wait_for('C', "forget", 1, Duration::from_secs(10));
            wrapper.wait_for('P', "backup", 1, Duration::from_secs(10));
            let stuck = wrapper.lingering_pids("forget");
            assert_eq!(stuck.len(), 2, "precondition: call and child: {stuck:?}");

            let signal_at = signal_self();
            wait_until_within(Duration::from_secs(13), "the stuck tree is killed", || {
                stuck.iter().all(|pid| !is_process_alive(*pid))
            });
            let killed_after = signal_at.elapsed();
            let ended_itself = |sub: &str| {
                wrapper
                    .of('E', sub)
                    .into_iter()
                    .filter(|e| e.detail.trim() == "143")
                    .count()
            };
            let outcome = rig.daemon.wait_stopped(Duration::from_secs(15));
            let ended_after = signal_at.elapsed();

            assert_eq!(
                ended_itself("backup"),
                1,
                "AC-M6-36-3 (a): no SIGKILL: {:?}",
                wrapper.entries()
            );
            assert!(
                !wrapper.lock_marker("backup").exists(),
                "AC-M6-36-3 (a): marker removed"
            );
            assert!(
                killed_after >= Duration::from_secs(9) && killed_after <= Duration::from_secs(11),
                "AC-M6-36-3 (b): killed {killed_after:?} after the signal"
            );
            assert_eq!(
                ended_itself("forget"),
                0,
                "AC-M6-36-3 (b): killed, not ended: {:?}",
                wrapper.entries()
            );
            for pid in stuck.iter().chain(wrapper.lingering_pids("backup").iter()) {
                assert!(!is_process_alive(*pid), "AC-M6-36-3 (c): {pid} is gone");
            }
            let runs = history_runs(&daemon_paths(root, "S36C").1);
            let slow = runs_of(&runs, |r| r.backup_id() == Some(&first.backup.id));
            let maint = runs_of(&runs, |r| {
                r.kind() == RunKind::Maintenance && r.destination_id() == &second.dest.id
            });
            assert_eq!(slow.len(), 1);
            assert_eq!(
                slow[0].status(),
                RunStatus::Interrupted,
                "AC-M6-36-3 (d) backup"
            );
            assert_eq!(maint.len(), 1);
            assert_eq!(
                maint[0].status(),
                RunStatus::Interrupted,
                "AC-M6-36-3 (d) maintenance"
            );
            assert_eq!(outcome, Ok(DaemonOutcome::RanAndStopped), "AC-M6-36-3 (e)");
            assert!(
                ended_after <= Duration::from_secs(15),
                "AC-M6-36-3 (e): {ended_after:?}"
            );
        },
    );
}

/// AC-M6-36-4 (d): a second `SIGTERM` does not move the deadline.
#[test]
fn ac_m6_36_4_d_second_sigterm_keeps_the_deadline() {
    run_isolated_test_with_keyring(
        "ac_m6_36_4_d_second_sigterm_keeps_the_deadline",
        "KESTIC_M6_36_4D_INNER",
        |root| {
            let variant = latest_variant();
            let rig = signal_rig(root, "S36D", "net.daester.Kestic.S36D", &variant);
            let fx = add_local_backup(
                &rig.daemon.client,
                &variant.bin,
                root,
                "S36D",
                "Stuck",
                |_| {},
            );
            rig.wrapper.hold_lingering("backup", None, false);
            rig.daemon
                .client
                .start_backup(&fx.backup_id_str)
                .expect("backup");
            rig.wrapper
                .wait_for('P', "backup", 1, Duration::from_secs(10));
            let stuck = rig.wrapper.lingering_pids("backup");

            let signal_at = signal_self();
            // quiet window: the second signal comes 4 s into the common 10 s limit
            thread::sleep(Duration::from_secs(4));
            signal_self();
            wait_until_within(Duration::from_secs(13), "the stuck call is killed", || {
                stuck.iter().all(|pid| !is_process_alive(*pid))
            });
            let killed_after = signal_at.elapsed();
            assert!(
                killed_after >= Duration::from_secs(9) && killed_after <= Duration::from_secs(11),
                "AC-M6-36-4 (d): the deadline counts from the first signal: {killed_after:?}"
            );
            assert_eq!(
                rig.daemon.wait_stopped(Duration::from_secs(15)),
                Ok(DaemonOutcome::RanAndStopped)
            );
        },
    );
}

/// AC-M6-36-4 (a)–(c), (e): the daemon process ends with exit code 0 when idle, during its start
/// and when its binary was just replaced; a second daemon takes over at once.
#[test]
fn ac_m6_36_4_sigterm_lifecycle() {
    run_isolated_test_with_keyring(
        "ac_m6_36_4_sigterm_lifecycle",
        "KESTIC_M6_36_4_INNER",
        |root| {
            let sni = start_fake_sni_watcher();
            let binary = find_kestic_binary();
            let bus = "net.daester.Kestic.S36L";

            let mut idle =
                BinaryDaemon::spawn(&binary, root, "idle", bus, &["--no-scheduler"], &[]);
            idle.wait_ready();
            send_signal(idle.pid(), "TERM");
            let (status, took) = wait_exit(&mut idle.child, Duration::from_secs(10));
            assert_eq!(status.code(), Some(0), "AC-M6-36-4 (a): exit code");
            assert!(
                took <= Duration::from_secs(2),
                "AC-M6-36-4 (a): ended after {took:?}"
            );

            let mut second =
                BinaryDaemon::spawn(&binary, root, "idle", bus, &["--no-scheduler"], &[]);
            second.wait_ready();
            let client = KesticClient::from_connection(sni.clone(), bus, KESTIC_OBJECT_PATH);
            assert!(
                client.is_bus_owned().expect("bus owned"),
                "AC-M6-36-4 (b): the second daemon owns the name"
            );
            send_signal(second.pid(), "TERM");
            let (second_status, _) = wait_exit(&mut second.child, Duration::from_secs(10));
            assert_eq!(second_status.code(), Some(0));

            let mut starting = BinaryDaemon::spawn(
                &binary,
                root,
                "starting",
                "net.daester.Kestic.S36S",
                &["--no-scheduler"],
                &[("KESTIC_TEST_DAEMON_START_DELAY_MS", "2000")],
            );
            wait_until_within(Duration::from_secs(5), "the SIGTERM handler", || {
                catches_sigterm(starting.pid())
            });
            send_signal(starting.pid(), "TERM");
            let (status, took) = wait_exit(&mut starting.child, Duration::from_secs(10));
            assert_eq!(status.code(), Some(0), "AC-M6-36-4 (c): exit code");
            assert!(
                took <= Duration::from_secs(5),
                "AC-M6-36-4 (c): ended after {took:?}"
            );
            assert!(
                !starting.ready.exists(),
                "AC-M6-36-4 (c): it never got ready"
            );

            let bin_dir = root.join("bin");
            fs::create_dir_all(&bin_dir).expect("mkdir bin");
            let installed = bin_dir.join("kestic");
            fs::copy(&binary, &installed).expect("copy binary");
            let mut watched = BinaryDaemon::spawn(
                &installed,
                root,
                "watched",
                "net.daester.Kestic.S36W",
                &["--no-scheduler"],
                &[],
            );
            watched.wait_ready();
            fs::remove_file(&watched.ready).expect("rm ready");
            let replacement = bin_dir.join("kestic.new");
            fs::copy(&binary, &replacement).expect("copy replacement");
            fs::rename(&replacement, &installed).expect("replace binary");
            send_signal(watched.pid(), "TERM");
            let (status, _) = wait_exit(&mut watched.child, Duration::from_secs(10));
            assert_eq!(status.code(), Some(0), "AC-M6-36-4 (e): exit code");
            // quiet window: no daemon started from the replaced binary takes the name
            thread::sleep(Duration::from_secs(1));
            let watched_client =
                KesticClient::from_connection(sni, "net.daester.Kestic.S36W", KESTIC_OBJECT_PATH);
            assert!(
                !watched_client.is_bus_owned().expect("bus owned"),
                "AC-M6-36-4 (e): no new daemon"
            );
            assert!(!watched.ready.exists(), "AC-M6-36-4 (e): no restart");
        },
    );
}

/// Issue #482: confirming quit (`ConfirmQuit`) while a backup is running interrupts it with
/// `InterruptionReason::Stop`.
#[test]
fn issue_482_confirm_quit_interrupts_active_backup_with_stop_reason() {
    run_isolated_test_with_keyring(
        "issue_482_confirm_quit_interrupts_active_backup_with_stop_reason",
        "KESTIC_ISSUE_482_CONFIRM_QUIT_INNER",
        |root| {
            let variant = latest_variant();
            let rig = signal_rig(root, "I482Q", "net.daester.Kestic.I482Q", &variant);
            let client = &rig.daemon.client;
            let fx = add_local_backup(client, &variant.bin, root, "I482Q", "Q", |_| {});
            rig.wrapper.hold("backup");
            client.start_backup(&fx.backup_id_str).expect("backup");
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(20));

            client.confirm_quit().expect("ConfirmQuit");
            assert_eq!(
                rig.daemon.wait_stopped(Duration::from_secs(15)),
                Ok(DaemonOutcome::RanAndStopped)
            );
            let state_dir = daemon_paths(root, "I482Q").1;
            let runs = runs_of(&history_runs(&state_dir), |r| {
                r.backup_id() == Some(&fx.backup.id)
            });
            assert_eq!(runs.len(), 1, "{runs:?}");
            assert_eq!(runs[0].status(), RunStatus::Interrupted, "status");
            assert_eq!(
                runs[0].interruption_reason(),
                Some(kestic_i18n::codes::InterruptionReason::Stop),
                "interruption_reason"
            );
        },
    );
}

fn direct_children_of(parent: u32) -> Vec<u32> {
    fs::read_dir("/proc")
        .expect("read /proc")
        .map_while(Result::ok)
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| {
                    let rest = &stat[stat.rfind(')')? + 1..];
                    rest.split_whitespace().nth(1)?.parse::<u32>().ok()
                })
                == Some(parent)
        })
        .filter(|pid| is_process_alive(*pid))
        .collect()
}

fn wait_and_pause_sftp_backup(repo_dir: &Path, repo_needle: &str) -> (PausedResticGuard, Vec<u32>) {
    let locks_dir = repo_dir.join("locks");
    wait_until_within(
        Duration::from_secs(30),
        "SFTP backup holds a lock with live ssh child",
        || {
            find_lock_file(&locks_dir).is_some()
                && processes_mentioning(repo_needle)
                    .into_iter()
                    .any(|p| !direct_children_of(p).is_empty())
        },
    );
    let restic_pids = processes_mentioning(repo_needle);
    let ssh_pids: Vec<u32> = restic_pids
        .iter()
        .flat_map(|p| direct_children_of(*p))
        .collect();
    assert!(!restic_pids.is_empty(), "precondition: restic runs");
    assert!(!ssh_pids.is_empty(), "precondition: ssh transport runs");
    let guard = PausedResticGuard(restic_pids);
    for &pid in &guard.0 {
        send_signal(pid, "STOP");
    }
    (guard, ssh_pids)
}

fn assert_no_sftp_locks_and_exclusive_ok(
    restic_bin: &Path,
    repo_dir: &Path,
    password: &str,
    context: &str,
) {
    assert_eq!(
        lock_files(repo_dir),
        0,
        "{context}: lock directory must be empty"
    );
    let locks = restic_cmd(restic_bin, repo_dir, password)
        .args(["list", "locks", "--no-lock", "--no-cache"])
        .output()
        .expect("restic list locks");
    assert!(locks.status.success(), "{context}: restic list locks");
    assert_eq!(
        String::from_utf8_lossy(&locks.stdout).trim(),
        "",
        "{context}: restic list locks must return zero locks"
    );
    let check = restic_cmd(restic_bin, repo_dir, password)
        .args(["check", "--no-cache"])
        .output()
        .expect("restic check");
    assert!(
        check.status.success(),
        "{context}: exclusive restic check must succeed (exit {:?}): {}",
        check.status.code(),
        String::from_utf8_lossy(&check.stderr)
    );
}

/// #485-1c: cancelling a running SFTP backup (`CancelRun`) and sending `SIGTERM` to `kestic daemon`
/// during a running SFTP backup both keep `ssh` alive while `restic` removes its lock.
#[test]
fn sftp_cancel_and_daemon_sigterm_leave_no_stale_locks() {
    run_isolated_test_with_keyring(
        "sftp_cancel_and_daemon_sigterm_leave_no_stale_locks",
        "KESTIC_M6_485_SFTP_SIGTERM_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let (_notif_conn, _notifications) = start_fake_notifications();
            let binary = find_kestic_binary();
            for variant in restic_variants_latest() {
                run_sftp_cancel_and_sigterm_case(root, &binary, &variant);
            }
        },
    );
}

fn run_sftp_cancel_and_sigterm_case(root: &Path, binary: &Path, variant: &ResticVariant) {
    let sub = variant.sub("S485SFTP");
    let bus = variant.bus_name("S485SFTP");
    let dir = root.join(&sub);
    let repo_dir = dir.join("repo");
    let src_dir = dir.join("src");
    write_incompressible_dataset(&src_dir, 48, 1024 * 1024);

    let server = SftpServerGuard::start(&dir.join("sshd"));
    let kh_paths = KnownHostsPaths::from_env().expect("known_hosts paths");
    fs::create_dir_all(kh_paths.kestic.parent().expect("kestic known_hosts dir"))
        .expect("mkdir known_hosts dir");
    fs::write(&kh_paths.kestic, format!("{}\n", server.known_hosts_line()))
        .expect("write known_hosts");

    let template = copy_template_repo(&variant.bin, &repo_dir);
    let (cfg_path, state_dir) = daemon_paths(root, &sub);
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: variant.bin.clone(),
        },
        ..Default::default()
    };
    save_config(&cfg_path, &cfg).expect("save initial config");

    let ssh_cfg_str = server.ssh_config.to_string_lossy().into_owned();
    let mut daemon = BinaryDaemon::spawn(
        binary,
        root,
        &sub,
        &bus,
        &["--no-scheduler"],
        &[("KESTIC_TEST_SSH_CONFIG", &ssh_cfg_str)],
    );
    daemon.wait_ready();

    let client = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("connect daemon");
    let dest = Destination::new(
        "Sftp485",
        DestinationKind::Sftp {
            host: "127.0.0.1".to_string(),
            port: server.port,
            user: server.user,
            path: repo_dir.to_string_lossy().into_owned(),
        },
    )
    .expect("sftp dest");
    client
        .add_destination(
            &dest,
            "connect",
            &template.password,
            &BackendSecrets::default(),
        )
        .expect("add SFTP destination");
    let backup = Backup::new("SftpLarge", Source::folder(&src_dir), dest.id).expect("backup");
    client.add_backup(&backup).expect("add backup");

    let repo_needle = repo_dir.to_string_lossy().into_owned();

    // Part A: CancelRun during active SFTP backup leaves 0 locks.
    let cancel_run_id = client
        .start_backup(backup.id.as_str())
        .expect("start backup for cancel");
    let (paused_cancel, ssh_pids_cancel) = wait_and_pause_sftp_backup(&repo_dir, &repo_needle);
    client.cancel_run(&cancel_run_id).expect("cancel SFTP run");
    paused_cancel.resume();
    wait_until_within(Duration::from_secs(20), "cancelled SFTP run ends", || {
        history_runs(&state_dir)
            .iter()
            .any(|r| r.id().as_str() == cancel_run_id && r.status() != RunStatus::Running)
    });
    let cancel_run = history_runs(&state_dir)
        .into_iter()
        .find(|r| r.id().as_str() == cancel_run_id)
        .expect("cancelled run in history");
    assert_eq!(
        cancel_run.status(),
        RunStatus::Cancelled,
        "#485-1c (cancel): run ends Cancelled ({})",
        variant.label
    );
    assert!(
        processes_mentioning(&repo_needle).is_empty(),
        "#485-1c (cancel): no restic left ({})",
        variant.label
    );
    for pid in ssh_pids_cancel {
        wait_until_within(Duration::from_secs(5), "ssh exits after cancel", || {
            !is_process_alive(pid)
        });
    }
    assert_no_sftp_locks_and_exclusive_ok(
        &variant.bin,
        &repo_dir,
        &template.password,
        &format!("#485-1c (cancel, {})", variant.label),
    );

    // Part B: SIGTERM to daemon during active SFTP backup leaves 0 locks.
    let term_run_id = client
        .start_backup(backup.id.as_str())
        .expect("start backup for SIGTERM");
    let (paused_term, ssh_pids_term) = wait_and_pause_sftp_backup(&repo_dir, &repo_needle);
    send_signal(daemon.pid(), "TERM");
    paused_term.resume();
    let (status, _) = wait_exit(&mut daemon.child, Duration::from_secs(15));
    assert_eq!(
        status.code(),
        Some(0),
        "#485-1c (SIGTERM): daemon exits 0 ({}):\n{}",
        variant.label,
        daemon.log()
    );
    assert!(
        processes_mentioning(&repo_needle).is_empty(),
        "#485-1c (SIGTERM): no restic left ({}):\n{}",
        variant.label,
        daemon.log()
    );
    for pid in ssh_pids_term {
        wait_until_within(Duration::from_secs(5), "ssh exits after SIGTERM", || {
            !is_process_alive(pid)
        });
    }
    let term_run = history_runs(&state_dir)
        .into_iter()
        .find(|r| r.id().as_str() == term_run_id)
        .expect("interrupted run in history");
    assert_eq!(
        term_run.status(),
        RunStatus::Interrupted,
        "#485-1c (SIGTERM): run recorded as Interrupted ({})",
        variant.label
    );
    assert!(
        term_run.finished_at().is_some(),
        "#485-1c (SIGTERM): run has end time ({})",
        variant.label
    );
    assert_no_sftp_locks_and_exclusive_ok(
        &variant.bin,
        &repo_dir,
        &template.password,
        &format!("#485-1c (SIGTERM, {})", variant.label),
    );
}
