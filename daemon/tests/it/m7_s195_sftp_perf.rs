// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #195: SFTP backup runs verify the host key at most once (`verify_sftp_host_key`), and
//! background restic availability checks run concurrently without `ssh-keyscan`.

use crate::common;

use common::m3::{
    M3DaemonOpts, ResticVariant, ResticWrapper, assert_dbus_error_name, backup_summary,
    dest_summary, latest_variant, spawn_m3_daemon, wait_for_state,
};
use common::{SYSTEM_PROGRAMS_DIR, run_isolated_test_with_system_programs};
use kestic_core::model::{Backup, Destination, DestinationKind, RunStatus, Source};
use kestic_daemon::dbus_api::{BackendSecrets, ConnectionTestResultDto, KesticClient};
use kestic_i18n::codes::{ConnectionTestCode, ErrorKind};
use kestic_test_support::password::strong_password;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::write_executable;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn real_program(name: &str) -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .filter(|dir| !dir.ends_with(SYSTEM_PROGRAMS_DIR))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} in PATH"))
}

/// Installs an `ssh-keyscan` spy in `root/system-programs/ssh-keyscan` that logs one line per
/// invocation, optionally sleeps `delay_ms`, and delegates to the real `ssh-keyscan`.
fn install_keyscan_spy(root: &Path, delay_ms: u64) -> PathBuf {
    let programs = root.join(SYSTEM_PROGRAMS_DIR);
    fs::create_dir_all(&programs).expect("mkdir system-programs");
    let log = root.join("keyscan-calls.log");
    let real = real_program("ssh-keyscan");
    let sleep_cmd = if delay_ms > 0 {
        format!("sleep {:.3}\n", delay_ms as f64 / 1000.0)
    } else {
        String::new()
    };
    write_executable(
        &programs.join("ssh-keyscan"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{}exec '{}' \"$@\"\n",
            log.display(),
            sleep_cmd,
            real.display()
        ),
    );
    log
}

fn keyscan_call_count(log: &Path) -> usize {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
}

fn clear_log(log: &Path) {
    let _ = fs::remove_file(log);
}

fn sftp_dest(name: &str, server: &SftpServerGuard, path: &Path) -> Destination {
    Destination::new(
        name,
        DestinationKind::Sftp {
            host: "127.0.0.1".to_string(),
            port: server.port,
            user: server.user.clone(),
            path: path.to_string_lossy().into_owned(),
        },
    )
    .expect("SFTP destination")
}

fn trust_and_add(client: &KesticClient, dest: &Destination, password: &str) {
    let tested: ConnectionTestResultDto = client
        .test_destination_connection(dest, "init", "", &BackendSecrets::default())
        .expect("TestDestinationConnection");
    if tested.error_kind == Some(ConnectionTestCode::UnknownHostKey) {
        let key = tested.host_key.expect("host key");
        client
            .trust_host_key(&key.host_key_id)
            .expect("TrustHostKey");
    } else {
        assert!(tested.ok, "unexpected connection test failure: {tested:?}");
    }
    client
        .add_destination(dest, "init", password, &BackendSecrets::default())
        .expect("AddDestination");
}

#[test]
fn r1_sftp_backup_verifies_host_key_at_most_once() {
    run_isolated_test_with_system_programs(
        "r1_sftp_backup_verifies_host_key_at_most_once",
        "KESTIC_M7_195_R1_INNER",
        |root| {
            let variant = latest_variant();
            let keyscan_log = install_keyscan_spy(root, 0);

            let dir = root.join(variant.sub("sftp-once"));
            let mut server = SftpServerGuard::start(&dir.join("sshd"));
            let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
            let sub = variant.sub("sftp-once");
            let bus = variant.bus_name("sftp-once");
            let opts = M3DaemonOpts {
                ssh_config: Some(server.ssh_config.clone()),
                enable_meta_snapshots: true,
                ..M3DaemonOpts::on_request(&sub, &bus, &wrapper.path)
            };
            let daemon = spawn_m3_daemon(root, opts);

            let repo_dir = dir.join("repo");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            let dest = sftp_dest("SFTP-Once", &server, &repo_dir);
            let pw = strong_password();
            trust_and_add(&daemon.client, &dest, &pw);

            let src_dir = dir.join("src");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("hello.txt"), b"hello sftp\n").expect("write src");
            let backup =
                Backup::new("SFTP Backup", Source::folder(src_dir), dest.id).expect("backup");
            daemon.client.add_backup(&backup).expect("AddBackup");

            // (a) Normal backup run: at most 1x ssh-keyscan across preflight + backup + post-run.
            clear_log(&keyscan_log);
            clear_log(&wrapper.log);
            let started = Instant::now();
            daemon
                .client
                .start_backup(backup.id.as_str())
                .expect("StartBackup (a)");
            let ok_state =
                wait_for_state(&daemon.client, Duration::from_secs(30), "backup ok", |s| {
                    backup_summary(s, &backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
            let elapsed = started.elapsed();
            let calls_a = keyscan_call_count(&keyscan_log);
            eprintln!(
                "[M1 measurement] normal SFTP backup: keyscan_calls={calls_a}, elapsed={elapsed:?}"
            );
            assert_eq!(
                calls_a, 1,
                "(a) expected exactly 1 ssh-keyscan per backup run, got {calls_a}; state={ok_state:?}"
            );

            // (b) Changed host key: stops before `restic backup` with HostKeyChanged, <= 1x keyscan.
            server.change_host_key();
            clear_log(&keyscan_log);
            clear_log(&wrapper.log);
            daemon
                .client
                .start_backup(backup.id.as_str())
                .expect("StartBackup (b)");
            let err_state = wait_for_state(
                &daemon.client,
                Duration::from_secs(20),
                "host key changed",
                |s| {
                    backup_summary(s, &backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.error_kind() == Some(ErrorKind::HostKeyChanged))
                },
            );
            let calls_b = keyscan_call_count(&keyscan_log);
            let backup_ran = fs::read_to_string(&wrapper.log)
                .unwrap_or_default()
                .lines()
                .any(|line| line.split_whitespace().nth(2) == Some("backup"));
            assert!(
                !backup_ran,
                "(b) restic backup must not start on changed host key"
            );
            assert_eq!(
                calls_b, 1,
                "(b) expected exactly 1 ssh-keyscan on changed host key, got {calls_b}; state={err_state:?}"
            );

            // (c) Stopped sshd: preflight fails with ManualRunBlocked and <= 1 ssh-keyscan call.
            server.stop();
            clear_log(&keyscan_log);
            let err = daemon
                .client
                .start_backup(backup.id.as_str())
                .expect_err("(c) stopped sshd must block start_backup");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");
            let calls_c = keyscan_call_count(&keyscan_log);
            assert!(
                calls_c <= 1,
                "(c) unreachable SFTP server must invoke ssh-keyscan at most once, got {calls_c}"
            );
            daemon.stop();
        },
    );
}

/// Creates a restic wrapper that sleeps `cat_delay_ms` whenever `cat` is invoked.
fn install_slow_cat_restic_wrapper(dir: &Path, real_restic: &Path, cat_delay_ms: u64) -> PathBuf {
    fs::create_dir_all(dir).expect("mkdir slow wrapper");
    let wrapper = dir.join("restic-slow-cat.sh");
    let delay_s = format!("{:.3}", cat_delay_ms as f64 / 1000.0);
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = \"cat\" ]; then\n    sleep {delay_s}\n    break\n  fi\ndone\nexec '{}' \"$@\"\n",
            real_restic.display()
        ),
    );
    wrapper
}

#[test]
fn r2_concurrent_availability_skips_keyscan_and_maps_ids() {
    run_isolated_test_with_system_programs(
        "r2_concurrent_availability_skips_keyscan_and_maps_ids",
        "KESTIC_M7_195_R2_INNER",
        |root| {
            let variant: ResticVariant = latest_variant();
            let keyscan_log = install_keyscan_spy(root, 150);

            let dir = root.join(variant.sub("avail-conc"));
            let server_ok = SftpServerGuard::start(&dir.join("sshd-ok"));
            let mut server_down = SftpServerGuard::start(&dir.join("sshd-down"));

            let slow_restic =
                install_slow_cat_restic_wrapper(&dir.join("slow-bin"), &variant.bin, 1000);
            let wrapper = ResticWrapper::create(&dir.join("wrapper"), &slow_restic);

            // Merge ssh_config of both servers into one file for the daemon.
            let combined_ssh_config = dir.join("combined_ssh_config");
            let cfg_ok = fs::read_to_string(&server_ok.ssh_config).expect("read ssh_config ok");
            let cfg_down =
                fs::read_to_string(&server_down.ssh_config).expect("read ssh_config down");
            fs::write(&combined_ssh_config, format!("{cfg_ok}\n{cfg_down}\n"))
                .expect("write combined ssh_config");

            let sub = variant.sub("avail-conc");
            let bus = variant.bus_name("avail-conc");
            let opts = M3DaemonOpts {
                ssh_config: Some(combined_ssh_config),
                ..M3DaemonOpts::on_request(&sub, &bus, &wrapper.path)
            };
            let daemon = spawn_m3_daemon(root, opts);
            let pw = strong_password();

            // 3 reachable destinations on server_ok + 1 unreachable destination on server_down.
            let mut ok_ids = Vec::new();
            for i in 1..=3 {
                let repo = dir.join(format!("repo-ok-{i}"));
                fs::create_dir_all(&repo).expect("mkdir repo ok");
                let dest = sftp_dest(&format!("SFTP-OK-{i}"), &server_ok, &repo);
                trust_and_add(&daemon.client, &dest, &pw);
                ok_ids.push(dest.id);
            }
            let repo_down = dir.join("repo-down");
            fs::create_dir_all(&repo_down).expect("mkdir repo down");
            let dest_down = sftp_dest("SFTP-DOWN", &server_down, &repo_down);
            trust_and_add(&daemon.client, &dest_down, &pw);

            // Stop server_down so its availability probe fails while the 3 ok probes succeed.
            server_down.stop();

            clear_log(&keyscan_log);
            let started = Instant::now();
            let _ = daemon
                .client
                .check_availability(true)
                .expect("CheckAvailability");

            // Wait until all 3 ok destinations are marked reachable and checked_at advances,
            // and dest_down is marked unreachable.
            let before_unix = time::OffsetDateTime::now_utc().unix_timestamp() - 1;
            let state = wait_for_state(
                &daemon.client,
                Duration::from_secs(10),
                "concurrent availability",
                |s| {
                    let all_ok = ok_ids.iter().all(|id| {
                        let a = &dest_summary(s, id).availability;
                        a.reachable && a.checked_at_unix >= before_unix
                    });
                    let down_ok = {
                        let a = &dest_summary(s, &dest_down.id).availability;
                        !a.reachable && a.checked_at_unix >= before_unix
                    };
                    all_ok && down_ok
                },
            );
            let elapsed = started.elapsed();
            let keyscan_calls = keyscan_call_count(&keyscan_log);
            eprintln!(
                "[M1 measurement] 4 SFTP availability checks (1000ms probe + 150ms keyscan spy): elapsed={elapsed:?}, keyscan_calls={keyscan_calls}"
            );

            // (a) Concurrent execution: 4 probes of 1000ms must finish well below sequential (>= 4s).
            assert!(
                elapsed < Duration::from_millis(2500),
                "(a) expected concurrent availability checks < 2500ms, took {elapsed:?}"
            );
            // (b) 0 ssh-keyscan calls during background availability checks.
            assert_eq!(
                keyscan_calls, 0,
                "(b) expected 0 ssh-keyscan calls during background availability checks, got {keyscan_calls}"
            );
            // (c) Each DestinationId received its matching reachability result.
            for id in &ok_ids {
                assert!(
                    dest_summary(&state, id).availability.reachable,
                    "(c) reachable destination {id} marked unreachable"
                );
            }
            assert!(
                !dest_summary(&state, &dest_down.id).availability.reachable,
                "(c) stopped destination {} marked reachable",
                dest_down.id
            );
            daemon.stop();
        },
    );
}

#[test]
fn r3_proxy_jump_availability_is_reachable_without_keyscan() {
    run_isolated_test_with_system_programs(
        "r3_proxy_jump_availability_is_reachable_without_keyscan",
        "KESTIC_M7_195_R3_INNER",
        |root| {
            let variant = latest_variant();
            let keyscan_log = install_keyscan_spy(root, 0);

            let dir = root.join(variant.sub("proxy-jump"));
            let mut server = SftpServerGuard::start(&dir.join("sshd"));
            let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
            let ssh_cfg = dir.join("jump_ssh_config");
            fs::copy(&server.ssh_config, &ssh_cfg).expect("copy ssh_config");

            let sub = variant.sub("proxy-jump");
            let bus = variant.bus_name("proxy-jump");
            let opts = M3DaemonOpts {
                ssh_config: Some(ssh_cfg.clone()),
                ..M3DaemonOpts::on_request(&sub, &bus, &wrapper.path)
            };
            let daemon = spawn_m3_daemon(root, opts);

            let repo_dir = dir.join("repo");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            let dest = sftp_dest("SFTP-Jump", &server, &repo_dir);
            let pw = strong_password();
            trust_and_add(&daemon.client, &dest, &pw);

            // Force `dest` into `reachable == false` first so the ProxyJump transition is
            // proven to come from the background probe rather than the initial fallback.
            server.stop();
            let _ = daemon
                .client
                .check_availability(true)
                .expect("CheckAvailability (down)");
            wait_for_state(
                &daemon.client,
                Duration::from_secs(10),
                "SFTP unreachable",
                |s| !dest_summary(s, &dest.id).availability.reachable,
            );

            // Switch ssh_config to use ProxyJump; background availability must now mark it
            // reachable again without invoking ssh-keyscan.
            let orig_cfg = fs::read_to_string(&ssh_cfg).expect("read ssh_config");
            fs::write(
                &ssh_cfg,
                format!("Host *\n  ProxyJump gateway.invalid\n{orig_cfg}"),
            )
            .expect("write ProxyJump ssh_config");

            clear_log(&keyscan_log);
            let _ = daemon
                .client
                .check_availability(true)
                .expect("CheckAvailability (ProxyJump)");
            let state = wait_for_state(
                &daemon.client,
                Duration::from_secs(10),
                "ProxyJump availability",
                |s| dest_summary(s, &dest.id).availability.reachable,
            );
            assert!(
                dest_summary(&state, &dest.id).availability.reachable,
                "ProxyJump SFTP destination must be treated as reachable"
            );
            assert_eq!(
                keyscan_call_count(&keyscan_log),
                0,
                "background availability must not invoke ssh-keyscan"
            );
            daemon.stop();
        },
    );
}
