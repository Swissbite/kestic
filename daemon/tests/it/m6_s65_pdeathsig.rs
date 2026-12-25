// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S65 (#140): `SIGKILL` of `kestic daemon` delivers `SIGTERM` to running `restic` children
//! (backup and restore) via `PR_SET_PDEATHSIG`, releases repository locks, and next daemon
//! startup marks interrupted runs and cleans orphaned mountpoints.

use crate::common;
use common::VersionDependent;
use common::m3::{
    ResticVariant, ResticWrapper, daemon_paths, latest_variant, restic_cmd, restic_variants_all,
    seed_local_destination, send_signal, write_incompressible_dataset,
};
use common::m4::{RawSnapshot, backup_dir};
use common::{
    find_kestic_binary, run_isolated_test_with_keyring, start_fake_notifications,
    start_fake_sni_watcher, wait_for_file,
};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, ResticProvider, Run, RunKind, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::restore::RestoreTarget;
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{KESTIC_OBJECT_PATH, KesticClient, RestoreOverwrite, RestoreRequest};
use kestic_test_support::process::{KillOnDrop, is_process_alive};
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::{try_poll_every, wait_until_within};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time after epoch")
        .as_millis()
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

fn lock_files(repo_dir: &Path) -> usize {
    fs::read_dir(repo_dir.join("locks")).map_or(0, std::iter::Iterator::count)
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
    fn spawn(binary: &Path, root: &Path, sub: &str, bus: &str) -> Self {
        let (cfg_path, state_dir) = daemon_paths(root, sub);
        let dir = root.join(sub);
        fs::create_dir_all(&dir).expect("mkdir daemon dir");
        let ready = dir.join("daemon.ready");
        let _ = fs::remove_file(&ready);
        let stderr = dir.join(format!("daemon-{}.stderr", now_ms()));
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

fn seed_overdue_large_backup(
    root: &Path,
    variant: &ResticVariant,
    sub: &str,
) -> (Backup, PathBuf, String) {
    let (cfg_path, state_dir) = daemon_paths(root, sub);
    let repo_dir = root.join(sub).join("repo");
    let src_dir = root.join(sub).join("src");
    write_incompressible_dataset(&src_dir, 192, 4 * 1024 * 1024);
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
    state.baseline_at = Some(time::OffsetDateTime::now_utc() - time::Duration::days(2));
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
/// removes orphaned empty mountpoint directories. (On `SIGKILL`, Go's `dieFromSignal(SIGPIPE)` on
/// closed stdout/stderr may win the race before `SIGTERM` finishes unlocking; stale locks are
/// recovered via `P16` and `UnlockDestination`.)
#[test]
fn ac_m6_65_1_daemon_sigkill_stops_backup_releases_lock_and_marks_interrupted() {
    run_isolated_test_with_keyring(
        "ac_m6_65_1_daemon_sigkill_stops_backup_releases_lock_and_marks_interrupted",
        "KESTIC_M6_65_1_BACKUP_INNER",
        |root| {
            let _sni = start_fake_sni_watcher();
            let _notif = start_fake_notifications();
            let binary = find_kestic_binary();

            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-65-1"))
            {
                let sub = variant.sub("S65B");
                let bus = variant.bus_name("S65B");
                let (backup, repo_dir, password) = seed_overdue_large_backup(root, &variant, &sub);
                let (_, state_dir) = daemon_paths(root, &sub);
                let repo_text = repo_dir.to_string_lossy().into_owned();

                let daemon = BinaryDaemon::spawn(&binary, root, &sub, &bus);
                daemon.wait_ready();
                // Wait until at least one data pack exists so restic has finished lockRepository()
                // and is actively archiving before SIGKILL arrives.
                wait_until_within(
                    Duration::from_secs(20),
                    "backup holds lock and started archiving",
                    || lock_files(&repo_dir) > 0 && data_pack_files(&repo_dir) > 0,
                );
                wait_until_within(Duration::from_secs(5), "restic running", || {
                    !processes_mentioning(&repo_text).is_empty()
                });

                send_signal(daemon.pid(), "KILL");
                let mut child = daemon.child;
                try_poll_every(Duration::from_secs(10), Duration::from_millis(20), || {
                    child.try_wait().expect("try_wait")
                })
                .expect("daemon exits on SIGKILL");

                wait_until_within(
                    Duration::from_secs(10),
                    "restic exited after SIGTERM",
                    || processes_mentioning(&repo_text).is_empty(),
                );

                // Verify the backup did not complete before daemon SIGKILL stopped it.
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

                // Record the exact run ID before restarting daemon2 so a new scheduled run
                // cannot shadow it in newest-first history ordering.
                let interrupted_run_id = history_runs(&state_dir)
                    .iter()
                    .find(|r| r.backup_id() == Some(&backup.id))
                    .expect("backup run recorded before restart")
                    .id()
                    .clone();

                // Seed an orphaned empty mount directory, then restart daemon to verify startup
                // cleanup + mark_interrupted_on_startup.
                let runtime_dir =
                    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
                let orphan_mount = runtime_dir.join("kestic/mounts/orphan-s65");
                fs::create_dir_all(&orphan_mount).expect("mkdir orphan mount");

                let daemon2 = BinaryDaemon::spawn(&binary, root, &sub, &bus);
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

                let daemon = BinaryDaemon::spawn(&binary, root, &sub, &bus);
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

                let daemon2 = BinaryDaemon::spawn(&binary, root, &sub, &bus);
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
    // Wait until `sleep` reaches sleeping state `S` (inside `nanosleep`) so dynamic-linker
    // constructors (such as `libselinux` opening `/proc/filesystems`) have closed their transient
    // startup descriptors before `/proc/<pid>/fd` is inspected.
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rfind(')')
            .and_then(|pos| stat[pos + 1..].split_whitespace().next())
            == Some("S")
    })
}

/// Captures any non-`FD_CLOEXEC` file descriptors inherited from the outer test environment
/// (empty in a clean environment) so only descriptors leaked by Kestic itself are flagged.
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
/// stdout and stderr during its `SIGTERM` teardown exits within 5 s (no 64 KiB pipe deadlock) and
/// leaks no file descriptors `> 2` to grandchildren.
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

            let daemon = BinaryDaemon::spawn(&binary, root, &sub, &bus);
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
