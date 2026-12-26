// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Daemon autostart (`AC-M1-12-1` .. `-3`), binary replacement watch (`AC-M3-11-1` .. `-4`), and
//! `PR_SET_PDEATHSIG` cleanup on `SIGKILL` (`AC-M6-65-1`).

use crate::common;
use common::VersionDependent;

use common::daemon_rig::daemon_paths;
use common::fixtures::{
    RawSnapshot, backup_dir, connect_local_repo, seed_local_destination,
    seed_local_destination_with_clock, write_incompressible_dataset,
};
use common::isolation::{
    ResticVariant, latest_variant, restic_binaries_latest, restic_variants_all,
    run_isolated_test_with_keyring,
};
use common::restic_spy::{ResticWrapper, restic_cmd, send_signal};
use common::state_wait::backup_summary;
use common::{
    DAEMON_READY_TIMEOUT, connect_default_client, find_kestic_binary, start_fake_notifications,
    start_fake_sni_watcher, wait_for_file, wait_for_sni_service,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, ResticProvider, Run, RunKind, RunStatus,
    Schedule, Source, TimeOfDay,
};
use kestic_core::restore::RestoreTarget;
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{KESTIC_OBJECT_PATH, KesticClient, RestoreOverwrite, RestoreRequest};
use kestic_test_support::config::load_config;
use kestic_test_support::process::{KillOnDrop, is_process_alive};
use kestic_test_support::tools::{find_lock_file, write_executable};
use kestic_test_support::wait::{try_poll_every, wait_until_within};
use kestic_test_support::workspace::workspace_root;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;

const NOW: time::OffsetDateTime = datetime!(2026-12-01 08:00:00 UTC);
const NOW_RFC3339: &str = "2026-12-01T08:00:00Z";
static STDERR_SEQ: AtomicUsize = AtomicUsize::new(0);

#[test]
fn ac_m1_12_1_12_2_12_3_daemon_autostart_lifecycle() {
    run_isolated_test_with_keyring(
        "ac_m1_12_1_12_2_12_3_daemon_autostart_lifecycle",
        "KESTIC_M1_S12_AUTOSTART",
        |root| {
            let kestic_bin = find_kestic_binary();
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");
            let cfg_path = root.join("cfg").join("kestic").join("config.toml");

            assert!(!cfg_path.exists());
            let start_t = Instant::now();
            let autostart_empty = Command::new(&kestic_bin)
                .args([
                    "daemon",
                    "--autostart",
                    "--no-job-view",
                    "--no-portal-inhibit",
                    "--suppress-ui-spawn",
                ])
                .output()
                .expect("run kestic daemon --autostart without config");
            assert!(
                autostart_empty.status.success(),
                "autostart without config must exit 0, got {:?}",
                autostart_empty.status.code()
            );
            assert!(
                start_t.elapsed() < Duration::from_secs(3),
                "autostart without config must exit immediately"
            );

            let client = connect_default_client().expect("connect client");
            assert!(
                !client.is_bus_owned().expect("is_bus_owned"),
                "autostart without config must not claim bus name"
            );

            let ready_no_auto = root.join("daemon-manual.ready");
            let mut manual_child = KillOnDrop::spawn(
                Command::new(&kestic_bin)
                    .args([
                        "daemon",
                        "--no-job-view",
                        "--no-portal-inhibit",
                        "--suppress-ui-spawn",
                        "--ready-file",
                    ])
                    .arg(&ready_no_auto)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped()),
                "kestic daemon without --autostart",
            );

            wait_for_file(&ready_no_auto, DAEMON_READY_TIMEOUT);
            assert!(client.is_bus_owned().expect("is_bus_owned"));

            let init_state = client.get_state().expect("GetState");
            assert!(!init_state.has_config_file);

            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: restic_bin.clone(),
                })
                .expect("SetResticProvider");

            let repo_dir = root.join("repo-autostart");
            let src_dir = root.join("src-autostart");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");

            let dest =
                Destination::new("Autostart Repo", DestinationKind::Local { path: repo_dir })
                    .expect("dest");
            connect_local_repo(&client, &restic_bin, &dest);
            let backup = Backup::new("Docs", Source::folder(&src_dir), dest.id).expect("backup");
            client.add_backup(&backup).expect("AddBackup");

            assert!(cfg_path.is_file(), "daemon must persist config.toml");
            assert_eq!(
                load_config(&cfg_path).expect("load config").backups.len(),
                1
            );

            client.confirm_quit().expect("ConfirmQuit manual daemon");
            let (manual_status, manual_stderr) = manual_child.wait_with_stderr();
            assert!(
                manual_status.success(),
                "manual daemon exited with error ({manual_status:?}): {manual_stderr}"
            );
            wait_until_within(
                Duration::from_secs(5),
                "the manual daemon releases the bus name",
                || !client.is_bus_owned().expect("is_bus_owned"),
            );

            let watcher_conn = start_fake_sni_watcher();
            let ready_auto = root.join("daemon-autostart.ready");
            let mut auto_child = KillOnDrop::spawn(
                Command::new(&kestic_bin)
                    .args([
                        "daemon",
                        "--autostart",
                        "--require-sni",
                        "--no-job-view",
                        "--no-portal-inhibit",
                        "--suppress-ui-spawn",
                        "--ready-file",
                    ])
                    .arg(&ready_auto)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped()),
                "kestic daemon --autostart with valid config",
            );

            wait_for_file(&ready_auto, DAEMON_READY_TIMEOUT);
            assert!(
                auto_child
                    .try_wait()
                    .expect("try_wait autostart daemon")
                    .is_none(),
                "autostart daemon with config.toml must stay running"
            );
            assert!(client.is_bus_owned().expect("is_bus_owned"));

            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            assert!(
                sni_svc.starts_with("org.kde.StatusNotifierItem-"),
                "expected SNI registration, got {sni_svc}"
            );

            let state_after = client.get_state().expect("GetState");
            assert!(state_after.has_config_file);
            assert_eq!(state_after.backups.len(), 1);

            client.confirm_quit().expect("ConfirmQuit autostart daemon");
            let (auto_status, auto_stderr) = auto_child.wait_with_stderr();
            assert!(
                auto_status.success(),
                "autostart daemon exited with error ({auto_status:?}): {auto_stderr}"
            );
        },
    );
}

/// AC-M1-12-3: shutting down an autostart daemon with `ConfirmQuit` while availability probes are
/// active exits cleanly with status 0 and `kestic-daemon: stopped` on stderr.
#[test]
fn ac_m1_12_3_clean_autostart_shutdown_while_probes_active() {
    run_isolated_test_with_keyring(
        "ac_m1_12_3_clean_autostart_shutdown_while_probes_active",
        "KESTIC_M1_S12_AUTOSTART_PROBES",
        |root| {
            let kestic_bin = find_kestic_binary();
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");
            let ready_setup = root.join("daemon-setup.ready");
            let mut setup_child = KillOnDrop::spawn(
                Command::new(&kestic_bin)
                    .args([
                        "daemon",
                        "--no-job-view",
                        "--no-portal-inhibit",
                        "--suppress-ui-spawn",
                        "--ready-file",
                    ])
                    .arg(&ready_setup)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped()),
                "setup daemon",
            );
            wait_for_file(&ready_setup, DAEMON_READY_TIMEOUT);
            let client = connect_default_client().expect("connect client");
            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: restic_bin.clone(),
                })
                .expect("SetResticProvider");
            let repo_dir = root.join("repo-probe-shutdown");
            let src_dir = root.join("src-probe-shutdown");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            let dest = Destination::new("ProbeRepo", DestinationKind::Local { path: repo_dir })
                .expect("dest");
            connect_local_repo(&client, &restic_bin, &dest);
            let backup = Backup::new("Docs", Source::folder(&src_dir), dest.id).expect("backup");
            client.add_backup(&backup).expect("AddBackup");
            client.confirm_quit().expect("ConfirmQuit setup");
            let (setup_status, setup_stderr) = setup_child.wait_with_stderr();
            assert!(
                setup_status.success(),
                "setup daemon exited with error ({setup_status:?}): {setup_stderr}"
            );
            wait_until_within(Duration::from_secs(5), "setup releases bus name", || {
                !client.is_bus_owned().expect("is_bus_owned")
            });

            let watcher_conn = start_fake_sni_watcher();
            let ready_auto = root.join("daemon-auto-probe.ready");
            let mut auto_child = KillOnDrop::spawn(
                Command::new(&kestic_bin)
                    .args([
                        "daemon",
                        "--autostart",
                        "--require-sni",
                        "--no-job-view",
                        "--no-portal-inhibit",
                        "--suppress-ui-spawn",
                        "--ready-file",
                    ])
                    .arg(&ready_auto)
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped()),
                "autostart daemon",
            );
            wait_for_file(&ready_auto, DAEMON_READY_TIMEOUT);
            let _sni = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));

            let c1 = connect_default_client().expect("c1");
            let probe_thread = thread::spawn(move || {
                let _ = c1.check_availability(true);
            });
            thread::sleep(Duration::from_millis(5));
            client.confirm_quit().expect("ConfirmQuit autostart");
            let _ = probe_thread.join();

            let (auto_status, auto_stderr) = auto_child.wait_with_stderr();
            assert!(
                auto_status.success(),
                "autostart daemon exited with error ({auto_status:?}): {auto_stderr}"
            );
            assert!(
                auto_stderr.contains("kestic-daemon: stopped"),
                "expected clean stop line in stderr: {auto_stderr}"
            );
            wait_until_within(
                Duration::from_secs(5),
                "autostart releases bus name",
                || !client.is_bus_owned().expect("is_bus_owned"),
            );
        },
    );
}

/// AC-M3-11-1, AC-M3-11-2, AC-M3-11-3: binary replacement restarts the daemon when idle or
/// after a running backup completes, and ignores sibling file renames.
#[test]
fn ac_m3_11_1_to_11_3_binary_replacement_restarts_daemon_idle_or_after_backup() {
    run_isolated_test_with_keyring(
        "ac_m3_11_1_to_11_3_binary_replacement_restarts_daemon_idle_or_after_backup",
        "KESTIC_M3_S11_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let bin_dir = root.join("bin");
            fs::create_dir_all(&bin_dir).expect("mkdir bin");
            let real_bin = find_kestic_binary();
            let installed_bin = bin_dir.join("kestic");
            let sibling_file = bin_dir.join("other_helper");
            fs::copy(&real_bin, &installed_bin).expect("copy kestic binary");
            fs::write(&sibling_file, b"v1").expect("write sibling");

            let cfg_path = root.join("cfg/kestic/config.toml");
            let state_dir = root.join("state/kestic");
            let ready_file = root.join("daemon.ready");
            let stderr_log = root.join("daemon.stderr");
            let bus_name = "net.daester.Kestic.M3S11";
            let restic_bin = latest_variant().bin;
            let wrapper = ResticWrapper::create(&root.join("wrapper"), &restic_bin);

            let child = Command::new(&installed_bin)
                .args([
                    "daemon",
                    "--no-monitors",
                    "--no-scheduler",
                    "--no-job-view",
                    "--no-portal-inhibit",
                    "--suppress-ui-spawn",
                    "--bus-name",
                    bus_name,
                    "--config-path",
                    &cfg_path.to_string_lossy(),
                    "--state-dir",
                    &state_dir.to_string_lossy(),
                    "--ready-file",
                    &ready_file.to_string_lossy(),
                ])
                .stdout(Stdio::null())
                .stderr(fs::File::create(&stderr_log).expect("create daemon stderr log"))
                .spawn()
                .expect("spawn installed kestic --daemon");

            let child_guard = KillOnDrop::new(child);
            wait_for_file(&ready_file, Duration::from_secs(10));
            let pid_before = child_guard.id();

            // AC-M3-11-3: Rename sibling file in same directory -> NO restart.
            fs::remove_file(&ready_file).expect("rm ready");
            let sibling_new = bin_dir.join("other_helper.new");
            fs::write(&sibling_new, b"v2").expect("write sibling new");
            fs::rename(&sibling_new, &sibling_file).expect("rename sibling");
            // quiet window: the binary check runs every 500 ms and must not restart the daemon
            thread::sleep(Duration::from_millis(800));
            assert!(
                !ready_file.exists(),
                "AC-M3-11-3: sibling file rename must NOT restart daemon"
            );

            // AC-M3-11-1: Rename kestic binary while idle -> restarts itself via exec() in same PID.
            let bin_new = bin_dir.join("kestic.new");
            fs::copy(&real_bin, &bin_new).expect("copy new bin");
            fs::rename(&bin_new, &installed_bin).expect("rename kestic binary");
            wait_for_file(&ready_file, Duration::from_secs(10));
            assert_eq!(child_guard.id(), pid_before);
            let log = fs::read_to_string(&stderr_log).expect("read daemon stderr log");
            let label = kestic_daemon::log_label();
            assert!(
                log.contains(&format!("{label}: event loop ends: binary replaced")),
                "re-exec line must name version and build commit, got:\n{log}"
            );

            // AC-M3-11-2: Busy backup delays restart until completion, then restarts.
            let client = KesticClient::connect(bus_name, KESTIC_OBJECT_PATH).expect("connect");
            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: wrapper.path.clone(),
                })
                .expect("set restic");
            let repo_dir = root.join("repo");
            let src_dir = root.join("src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), b"busy backup payload\n").expect("write src");

            let dest =
                Destination::new("LocalS11", DestinationKind::Local { path: repo_dir }).expect("d");
            connect_local_repo(&client, &restic_bin, &dest);
            let mut bk = Backup::new("BusyBk", Source::folder(&src_dir), dest.id).expect("bk");
            bk.schedule = Schedule::ManualOnly;
            let bid_str = client.add_backup(&bk).expect("add");
            let bid = BackupId::parse(&bid_str).expect("bid");

            wrapper.hold("backup");
            fs::remove_file(&ready_file).expect("rm ready before busy backup");
            let _rid = client.start_backup(&bid_str).expect("start busy bk");
            wait_until_within(Duration::from_secs(10), "held backup armed", || {
                wrapper.hold_armed_marker("backup").exists()
            });

            // Replace binary mid-backup -> must NOT restart while backup is active!
            fs::copy(&real_bin, &bin_new).expect("copy bin v3");
            fs::rename(&bin_new, &installed_bin).expect("rename v3");
            // quiet window: exceeds 500 ms binary-watch interval to prove no mid-backup restart
            thread::sleep(Duration::from_millis(800));
            assert!(
                !ready_file.exists(),
                "AC-M3-11-2: daemon must not restart before the active backup completes"
            );

            wrapper.release("backup");
            wait_for_file(&ready_file, Duration::from_secs(20));
            let client_after =
                KesticClient::connect(bus_name, KESTIC_OBJECT_PATH).expect("reconnect");
            let s_after = client_after.get_state().expect("GetState after exec");
            let last = backup_summary(&s_after, &bid)
                .last_run
                .as_ref()
                .expect("last run");
            assert_eq!(
                last.status(),
                RunStatus::Ok,
                "AC-M3-11-2: busy backup must complete Ok before daemon self-exec restart"
            );
            client_after.confirm_quit().expect("quit");
        },
    );
}

fn checkout_short_commit() -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(workspace_root())
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .expect("run git rev-parse");
    assert!(out.status.success(), "git rev-parse failed");
    String::from_utf8(out.stdout)
        .expect("git output is UTF-8")
        .trim()
        .to_owned()
}

/// AC-M3-11-4 (a), (b), (e): the daemon's startup line in the journal names version, commit, PID.
#[test]
fn s11_startup_line_names_version_and_build_commit() {
    run_isolated_test_with_keyring(
        "s11_startup_line_names_version_and_build_commit",
        "KESTIC_M3_S11_STARTUP_LINE",
        |root| {
            let _sni = start_fake_sni_watcher();
            let child = Command::new(find_kestic_binary())
                .args([
                    "daemon",
                    "--once",
                    "--no-monitors",
                    "--no-scheduler",
                    "--no-job-view",
                    "--no-portal-inhibit",
                    "--no-binary-watch",
                    "--suppress-ui-spawn",
                    "--bus-name",
                    "net.daester.Kestic.M3S11Startup",
                    "--config-path",
                    &root.join("cfg/kestic/config.toml").to_string_lossy(),
                    "--state-dir",
                    &root.join("state/kestic").to_string_lossy(),
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn kestic daemon --once");
            let pid = child.id();
            let out = child.wait_with_output().expect("wait for kestic daemon");
            assert!(out.status.success(), "kestic daemon --once failed");
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stderr
                .lines()
                .find(|l| l.contains(": started (pid "))
                .unwrap_or_else(|| panic!("no startup line in:\n{stderr}"));

            let version = kestic_daemon::daemon_version();
            let commit = kestic_daemon::build_commit();
            assert!(
                line.starts_with(&format!("kestic-daemon {version} (")),
                "(a) version missing: {line}"
            );
            assert!(
                line.contains(&format!(" ({commit}): ")),
                "(b) build commit {commit} missing: {line}"
            );
            assert_eq!(
                commit.strip_suffix("-dirty").unwrap_or(commit),
                checkout_short_commit(),
                "(b) build commit is not the checked-out commit"
            );
            assert!(
                line.ends_with(&format!("(pid {pid})")),
                "(e) pid {pid} missing: {line}"
            );
        },
    );
}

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

fn data_pack_files(repo_dir: &Path) -> usize {
    fs::read_dir(repo_dir.join("data"))
        .into_iter()
        .flatten()
        .map_while(Result::ok)
        .flat_map(|bucket| fs::read_dir(bucket.path()).into_iter().flatten())
        .map_while(Result::ok)
        .count()
}

struct BinaryDaemon {
    child: KillOnDrop,
    ready: PathBuf,
}

impl BinaryDaemon {
    fn spawn(binary: &Path, root: &Path, sub: &str, bus: &str, extra_args: &[&str]) -> Self {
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
        .stdout(Stdio::null())
        .stderr(fs::File::create(&stderr).expect("daemon stderr file"));
        let child = KillOnDrop::spawn(&mut cmd, "kestic daemon");
        Self { child, ready }
    }

    fn wait_ready(&self) {
        wait_for_file(&self.ready, Duration::from_secs(20));
    }

    fn pid(&self) -> u32 {
        self.child.id()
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

fn history_runs(state_dir: &Path) -> Vec<Run> {
    RunHistory::open(state_dir)
        .expect("open history")
        .list_runs()
        .expect("list runs")
}

/// AC-M6-65-1 (a): `SIGKILL`ing `kestic daemon` while a real `restic backup` runs stops `restic`
/// promptly before creating a snapshot, and next daemon startup marks the run `Interrupted` and
/// removes orphaned empty mountpoint directories.
#[test]
fn ac_m6_65_1_daemon_sigkill_stops_backup_and_marks_interrupted() {
    run_isolated_test_with_keyring(
        "ac_m6_65_1_daemon_sigkill_stops_backup_and_marks_interrupted",
        "KESTIC_M6_65_1_BACKUP_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let _notif = start_fake_notifications();
            let binary = find_kestic_binary();

            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-65-1"))
            {
                let sub = variant.sub("S65B");
                let bus = variant.bus_name("S65B");
                let (backup, repo_dir, password) = seed_overdue_backup(root, &variant, &sub);
                let (_, state_dir) = daemon_paths(root, &sub);
                let repo_text = repo_dir.to_string_lossy().into_owned();
                let locks_dir = repo_dir.join("locks");

                let daemon =
                    BinaryDaemon::spawn(&binary, root, &sub, &bus, &["--fake-now", NOW_RFC3339]);
                daemon.wait_ready();
                wait_until_within(
                    Duration::from_secs(20),
                    "backup holds lock and started archiving",
                    || {
                        find_lock_file(&locks_dir).is_some()
                            && data_pack_files(&repo_dir) > 0
                            && !processes_mentioning(&repo_text).is_empty()
                    },
                );
                struct PausedResticGuard(Vec<u32>);
                impl Drop for PausedResticGuard {
                    fn drop(&mut self) {
                        for &pid in &self.0 {
                            // Best-effort resume in case pdeathsig delivered SIGTERM while stopped;
                            // SIGKILL terminated the daemon so -CONT lets restic handle the queued signal if still alive.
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

                let restic_pids = processes_mentioning(&repo_text);
                assert!(!restic_pids.is_empty(), "precondition: restic runs");
                let _paused = PausedResticGuard(restic_pids);
                for &pid in &_paused.0 {
                    send_signal(pid, "STOP");
                }

                send_signal(daemon.pid(), "KILL");
                let mut child = daemon.child;
                try_poll_every(Duration::from_secs(10), Duration::from_millis(20), || {
                    child.try_wait().expect("try_wait")
                })
                .expect("daemon exits on SIGKILL");
                drop(_paused);

                wait_until_within(
                    Duration::from_secs(10),
                    "restic exited after SIGTERM",
                    || processes_mentioning(&repo_text).is_empty(),
                );

                let snaps = restic_cmd(&variant.bin, &repo_dir, &password)
                    .args(["snapshots", "--no-lock", "--no-cache", "--json"])
                    .output()
                    .expect("restic snapshots");
                assert!(snaps.status.success(), "restic snapshots");
                assert_eq!(
                    String::from_utf8_lossy(&snaps.stdout).trim(),
                    "[]",
                    "AC-M6-65-1 (a): backup must be stopped before completing ({})",
                    variant.label
                );

                let interrupted_run_id = history_runs(&state_dir)
                    .iter()
                    .find(|r| r.backup_id() == Some(&backup.id))
                    .expect("backup run recorded before restart")
                    .id()
                    .clone();

                let runtime_dir =
                    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
                let orphan_mount = runtime_dir.join("kestic/mounts/orphan-s65");
                fs::create_dir_all(&orphan_mount).expect("mkdir orphan mount");

                let daemon2 =
                    BinaryDaemon::spawn(&binary, root, &sub, &bus, &["--fake-now", NOW_RFC3339]);
                daemon2.wait_ready();
                assert!(
                    !orphan_mount.exists(),
                    "startup cleanup must remove empty orphaned mountpoint ({})",
                    variant.label
                );

                let runs = history_runs(&state_dir);
                let run = runs
                    .iter()
                    .find(|r| r.id() == &interrupted_run_id)
                    .expect("interrupted backup run in history");
                assert_eq!(
                    run.status(),
                    RunStatus::Interrupted,
                    "AC-M6-65-1 (b): mark_interrupted_on_startup marks run Interrupted ({})",
                    variant.label
                );
            }
        },
    );
}

/// AC-M6-65-1 (b): `SIGKILL`ing `kestic daemon` while `restic restore` runs delivers `SIGTERM`
/// specifically to the restore child (R1) and next daemon startup marks the restore `Interrupted`.
#[test]
fn ac_m6_65_1_daemon_sigkill_stops_restore_and_marks_interrupted() {
    run_isolated_test_with_keyring(
        "ac_m6_65_1_daemon_sigkill_stops_restore_and_marks_interrupted",
        "KESTIC_M6_65_1_RESTORE_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let _notif = start_fake_notifications();
            let binary = find_kestic_binary();

            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-65-1"))
            {
                let sub = variant.sub("S65R");
                let bus = variant.bus_name("S65R");
                let (cfg_path, state_dir) = daemon_paths(root, &sub);
                let repo_dir = root.join(&sub).join("repo");
                let (dest, password) =
                    seed_local_destination(root, &variant.bin, "Restore", &repo_dir);
                let src = root.join(&sub).join("src");
                fs::create_dir_all(&src).expect("mkdir src");
                fs::write(src.join("file.txt"), b"hello").expect("write src");
                let snap_id = backup_dir(
                    &variant.bin,
                    &repo_dir,
                    &password,
                    &src,
                    &RawSnapshot {
                        tag: "",
                        time: "2026-11-15 12:00:00",
                        host: "test-host",
                    },
                );

                let wrapper = ResticWrapper::create(&root.join(&sub).join("wrap"), &variant.bin);
                wrapper.hold("restore");

                let mut cfg = AppConfig {
                    restic_provider: ResticProvider::Custom {
                        path: wrapper.path.clone(),
                    },
                    ..Default::default()
                };
                cfg.destinations.push(dest.clone());
                save_config(&cfg_path, &cfg).expect("save config");

                let daemon = BinaryDaemon::spawn(&binary, root, &sub, &bus, &[]);
                daemon.wait_ready();

                let target_dir = root.join(&sub).join("restored");
                let client = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("client");
                client
                    .start_restore(&RestoreRequest {
                        destination_id: dest.id.as_str().to_string(),
                        snapshot_id: snap_id,
                        selection: vec![],
                        target: RestoreTarget::NewFolder {
                            dir: target_dir.to_string_lossy().into_owned(),
                        },
                        overwrite: RestoreOverwrite::Never,
                        preview_id: None,
                    })
                    .expect("start_restore");

                wait_until_within(Duration::from_secs(10), "restore started", || {
                    fs::read_to_string(&wrapper.log)
                        .is_ok_and(|s| s.lines().any(|l| l.contains(" restore ")))
                });

                send_signal(daemon.pid(), "KILL");
                let mut child = daemon.child;
                try_poll_every(Duration::from_secs(10), Duration::from_millis(20), || {
                    child.try_wait().expect("try_wait")
                })
                .expect("daemon exits on SIGKILL");

                wait_until_within(Duration::from_secs(10), "restore received SIGTERM", || {
                    fs::read_to_string(&wrapper.log)
                        .is_ok_and(|s| s.lines().any(|l| l.contains(" restore SIGTERM")))
                });

                let daemon2 = BinaryDaemon::spawn(&binary, root, &sub, &bus, &[]);
                daemon2.wait_ready();

                let runs = history_runs(&state_dir);
                let restore_run = runs
                    .iter()
                    .find(|r| matches!(r.kind(), RunKind::Restore { .. }))
                    .expect("restore run in history");
                assert_eq!(
                    restore_run.status(),
                    RunStatus::Interrupted,
                    "AC-M6-65-1 (b): orphaned restore marked Interrupted on startup ({})",
                    variant.label
                );
            }
        },
    );
}

struct PidKillGuard(u32);

impl Drop for PidKillGuard {
    fn drop(&mut self) {
        if is_process_alive(self.0) {
            send_signal(self.0, "KILL");
        }
    }
}

fn read_pid_file(path: &Path) -> Option<u32> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
}

fn open_fds_above_stdio(pid: u32) -> BTreeMap<u32, PathBuf> {
    let mut fds = BTreeMap::new();
    let entries = fs::read_dir(format!("/proc/{pid}/fd")).expect("read /proc/<pid>/fd");
    for entry in entries.map_while(Result::ok) {
        let Some(fd_num) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if fd_num > 2
            && let Ok(target) = fs::read_link(entry.path())
        {
            fds.insert(fd_num, target);
        }
    }
    fds
}

fn process_is_sleep(pid: u32) -> bool {
    let cmd_ok = fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|cmd| {
        cmd.starts_with(b"sleep\0")
            || cmd.starts_with(b"/usr/bin/sleep\0")
            || cmd.starts_with(b"/bin/sleep\0")
    });
    if !cmd_ok {
        return false;
    }
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rfind(')')
            .and_then(|pos| stat[pos + 1..].split_whitespace().next())
            == Some("S")
    })
}

fn baseline_inherited_fds_above_stdio() -> BTreeMap<u32, PathBuf> {
    let mut cmd = Command::new("sleep");
    cmd.arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = KillOnDrop::spawn(&mut cmd, "baseline sleep");
    wait_until_within(Duration::from_secs(5), "baseline sleep exec", || {
        process_is_sleep(child.id())
    });
    open_fds_above_stdio(child.id())
}

/// AC-M6-65-1 (a): after `SIGKILL`ing `kestic daemon`, a `restic` child writing >128 KiB to both
/// stdout and stderr during its `SIGTERM` teardown exits within 5 s and leaks no fds `> 2`.
#[test]
fn ac_m6_65_1_daemon_sigkill_pipe_flood_exits_and_leaks_no_fds() {
    run_isolated_test_with_keyring(
        "ac_m6_65_1_daemon_sigkill_pipe_flood_exits_and_leaks_no_fds",
        "KESTIC_M6_65_1_PIPE_FLOOD_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let _notif = start_fake_notifications();
            let binary = find_kestic_binary();
            let variant = latest_variant();
            let sub = variant.sub("S65F");
            let bus = variant.bus_name("S65F");
            let (cfg_path, _) = daemon_paths(root, &sub);
            let repo_dir = root.join(&sub).join("repo");
            let src_dir = root.join(&sub).join("src");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), b"payload").expect("write src");

            let (dest, _) = seed_local_destination(root, &variant.bin, "PipeFlood", &repo_dir);
            let backup = Backup::new("PipeFlood", Source::folder(&src_dir), dest.id.clone())
                .expect("backup");

            let work_dir = root.join(&sub).join("fake");
            fs::create_dir_all(&work_dir).expect("mkdir fake");
            let fake_restic = work_dir.join("fake-restic.sh");
            let child_pid_file = work_dir.join("child.pid");
            let gc_pid_file = work_dir.join("grandchild.pid");
            let done_file = work_dir.join("teardown.done");

            let script = format!(
                "#!/bin/sh\n\
                 sub=\"\"\n\
                 for a in \"$@\"; do\n\
                   case \"$a\" in\n\
                     backup|version|snapshots|cat|list|unlock|forget|prune|check) sub=\"$a\"; break ;;\n\
                   esac\n\
                 done\n\
                 if [ \"$sub\" != \"backup\" ]; then\n\
                   exec '{}' \"$@\"\n\
                 fi\n\
                 sh -c 'echo $$ > \"{}\"; exec sleep 60' </dev/null >/dev/null 2>&1 &\n\
                 GC_PID=$!\n\
                 trap '\n\
                   dd if=/dev/zero bs=4096 count=64 2>/dev/null\n\
                   dd if=/dev/zero bs=4096 count=64 1>&2 2>/dev/null\n\
                   echo done > \"{}\"\n\
                   kill \"$GC_PID\" 2>/dev/null || true\n\
                   exit 0\n\
                 ' TERM\n\
                 echo $$ > \"{}\"\n\
                 while :; do sleep 0.05; done\n",
                variant.bin.display(),
                gc_pid_file.display(),
                done_file.display(),
                child_pid_file.display(),
            );
            write_executable(&fake_restic, &script);

            let mut cfg = AppConfig {
                restic_provider: ResticProvider::Custom { path: fake_restic },
                ..Default::default()
            };
            cfg.destinations.push(dest);
            cfg.backups.push(backup.clone());
            save_config(&cfg_path, &cfg).expect("save config");

            let baseline_fds = baseline_inherited_fds_above_stdio();

            let daemon = BinaryDaemon::spawn(&binary, root, &sub, &bus, &[]);
            daemon.wait_ready();

            let client = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("client");
            client
                .start_backup(backup.id.as_str())
                .expect("start_backup");

            wait_until_within(
                Duration::from_secs(10),
                "fake restic and grandchild started",
                || {
                    read_pid_file(&child_pid_file).is_some()
                        && read_pid_file(&gc_pid_file).is_some()
                },
            );
            let child_pid = read_pid_file(&child_pid_file).expect("child pid");
            let gc_pid = read_pid_file(&gc_pid_file).expect("grandchild pid");
            let _child_guard = PidKillGuard(child_pid);
            let _gc_guard = PidKillGuard(gc_pid);

            wait_until_within(Duration::from_secs(5), "grandchild exec sleep", || {
                process_is_sleep(gc_pid)
            });
            let leaked_fds: BTreeMap<u32, PathBuf> = open_fds_above_stdio(gc_pid)
                .into_iter()
                .filter(|(fd, target)| baseline_fds.get(fd) != Some(target))
                .collect();

            send_signal(daemon.pid(), "KILL");
            let mut daemon_child = daemon.child;
            try_poll_every(Duration::from_secs(10), Duration::from_millis(20), || {
                daemon_child.try_wait().expect("try_wait")
            })
            .expect("daemon exits on SIGKILL");

            let exited_in_time =
                try_poll_every(Duration::from_secs(5), Duration::from_millis(20), || {
                    (!is_process_alive(child_pid)).then_some(())
                })
                .is_some();

            assert!(
                leaked_fds.is_empty(),
                "AC-M6-65-1 (a): grandchild must not inherit leaked fds > 2 from Kestic, got {leaked_fds:?}"
            );
            assert!(
                exited_in_time,
                "AC-M6-65-1 (a): child writing >128 KiB to stdout/stderr after parent SIGKILL must exit within 5 s"
            );
            assert!(
                done_file.exists(),
                "AC-M6-65-1 (a): SIGTERM teardown must finish writing >128 KiB without dying on SIGPIPE or deadlocking"
            );
        },
    );
}

/// AC-M6-65-1 (a, b): `SIGKILL`ing `kestic daemon` while Maintenance (`check`) or `restic mount`
/// runs delivers `SIGTERM` to the child and next daemon startup marks the maintenance run
/// `Interrupted`. Uses injected [`FakeClock`] for destination seeding.
#[test]
fn ac_m6_65_1_daemon_sigkill_stops_maintenance_and_mount() {
    run_isolated_test_with_keyring(
        "ac_m6_65_1_daemon_sigkill_stops_maintenance_and_mount",
        "KESTIC_M6_65_1_MAINT_MOUNT_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let _notif = start_fake_notifications();
            let binary = find_kestic_binary();
            let clock = FakeClock::new(NOW);

            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-65-1"))
            {
                let sub = variant.sub("S65M");
                let bus = variant.bus_name("S65M");
                let (cfg_path, state_dir) = daemon_paths(root, &sub);
                let repo_dir = root.join(&sub).join("repo");
                let (dest, _) = seed_local_destination_with_clock(
                    root,
                    &variant.bin,
                    "Maint",
                    &repo_dir,
                    &clock,
                );

                let wrapper = ResticWrapper::create(&root.join(&sub).join("wrap"), &variant.bin);
                wrapper.hold("check");

                let mut cfg = AppConfig {
                    restic_provider: ResticProvider::Custom {
                        path: wrapper.path.clone(),
                    },
                    ..Default::default()
                };
                cfg.destinations.push(dest.clone());
                save_config(&cfg_path, &cfg).expect("save config");

                let daemon =
                    BinaryDaemon::spawn(&binary, root, &sub, &bus, &["--fake-now", NOW_RFC3339]);
                daemon.wait_ready();

                let client = KesticClient::connect(&bus, KESTIC_OBJECT_PATH).expect("client");
                client
                    .run_destination_maintenance(dest.id.as_str())
                    .expect("run_destination_maintenance");

                wait_until_within(Duration::from_secs(10), "maintenance check started", || {
                    fs::read_to_string(&wrapper.log)
                        .is_ok_and(|s| s.lines().any(|l| l.contains(" check ")))
                });

                send_signal(daemon.pid(), "KILL");
                let mut child = daemon.child;
                try_poll_every(Duration::from_secs(10), Duration::from_millis(20), || {
                    child.try_wait().expect("try_wait")
                })
                .expect("daemon exits on SIGKILL");

                wait_until_within(Duration::from_secs(10), "check received SIGTERM", || {
                    fs::read_to_string(&wrapper.log)
                        .is_ok_and(|s| s.lines().any(|l| l.contains(" check SIGTERM")))
                });

                let daemon2 =
                    BinaryDaemon::spawn(&binary, root, &sub, &bus, &["--fake-now", NOW_RFC3339]);
                daemon2.wait_ready();

                let runs = history_runs(&state_dir);
                let maint_run = runs
                    .iter()
                    .find(|r| matches!(r.kind(), RunKind::Maintenance))
                    .expect("maintenance run in history");
                assert_eq!(
                    maint_run.status(),
                    RunStatus::Interrupted,
                    "AC-M6-65-1 (b): orphaned maintenance marked Interrupted on startup ({})",
                    variant.label
                );

                // If /dev/fuse is present, also verify real `restic mount` exits on daemon SIGKILL.
                if Path::new("/dev/fuse").exists() {
                    let sub_mnt = variant.sub("S65FMount");
                    let bus_mnt = variant.bus_name("S65FMount");
                    let (cfg_mnt, _) = daemon_paths(root, &sub_mnt);
                    let repo_mnt = root.join(&sub_mnt).join("repo");
                    let (dest_mnt, password_mnt) = seed_local_destination_with_clock(
                        root,
                        &variant.bin,
                        "FuseMount",
                        &repo_mnt,
                        &clock,
                    );
                    let src_mnt = root.join(&sub_mnt).join("src");
                    fs::create_dir_all(&src_mnt).expect("mkdir src");
                    fs::write(src_mnt.join("file.txt"), b"mount").expect("write src");
                    let snap_id = backup_dir(
                        &variant.bin,
                        &repo_mnt,
                        &password_mnt,
                        &src_mnt,
                        &RawSnapshot {
                            tag: "",
                            time: "2026-11-15 12:00:00",
                            host: "test-host",
                        },
                    );
                    assert!(!snap_id.is_empty());
                    let mut cfg2 = AppConfig {
                        restic_provider: ResticProvider::Custom { path: variant.bin },
                        ..Default::default()
                    };
                    cfg2.destinations.push(dest_mnt.clone());
                    save_config(&cfg_mnt, &cfg2).expect("save config");

                    let d_mnt = BinaryDaemon::spawn(
                        &binary,
                        root,
                        &sub_mnt,
                        &bus_mnt,
                        &["--fake-now", NOW_RFC3339],
                    );
                    d_mnt.wait_ready();
                    let c_mnt =
                        KesticClient::connect(&bus_mnt, KESTIC_OBJECT_PATH).expect("mount client");
                    c_mnt
                        .mount_destination(dest_mnt.id.as_str(), "")
                        .expect("mount_destination");
                    let repo_text = repo_mnt.to_string_lossy().into_owned();
                    wait_until_within(Duration::from_secs(10), "restic mount running", || {
                        !processes_mentioning(&repo_text).is_empty()
                    });
                    send_signal(d_mnt.pid(), "KILL");
                    let mut ch_mnt = d_mnt.child;
                    try_poll_every(Duration::from_secs(10), Duration::from_millis(20), || {
                        ch_mnt.try_wait().expect("try_wait")
                    })
                    .expect("mount daemon exits on SIGKILL");
                    wait_until_within(Duration::from_secs(10), "restic mount exited", || {
                        processes_mentioning(&repo_text).is_empty()
                    });
                } else {
                    eprintln!("skipping real restic mount SIGKILL check: /dev/fuse unavailable");
                }
            }
        },
    );
}
