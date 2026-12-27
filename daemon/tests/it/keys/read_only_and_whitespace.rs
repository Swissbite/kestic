// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only repository fallback (`AC-M6-06-10`) and edge-whitespace existing-password fallback
//! (`AC-M6-06-11`) over D-Bus with real restic.

use crate::common;

use common::VersionDependent;
use common::daemon_rig::{DaemonRig, TestDaemon, TestDaemonOpts, TickClock, spawn_test_daemon};
use common::fakes::{NotificationCapture, notifications_for, start_fake_notifications};
use common::fixtures::small_tree;
use common::isolation::{
    ResticVariant, isolated_secret_store, latest_variant, restic_variants_all, run_isolated_test,
};
use common::state_wait::{
    assert_dbus_error_name, backup_revision, backup_summary, dest_summary, destination_revision,
    runtime_state, wait_for_state, wait_run_status,
};
use kestic_core::config::save_config;
use kestic_core::keys::list::KeyList;
use kestic_core::keys::password::is_acceptable_password;
use kestic_core::keys::recovery_kit::{KitHint, new_kit_passphrase};
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, KeyId, KeyOwner,
    MaintenanceEntrySchedule, PendingKeyRemoval, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::provider::check_binary_version;
use kestic_core::restic::command_kinds::{
    CommandContext, CommandKind, shell_environment, show_command,
};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretKind, SecretStore};
use kestic_daemon::dbus_api::{
    BackendSecrets, KesticClient, KesticDbusError, RestoreOverwrite, RestoreRequest, RestoreTarget,
};
use kestic_i18n::codes::{DestinationUpdateOutcome, KeyRole};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::{copy_template_repo_with_passwords, write_exclusive_lock};
use kestic_test_support::tools::{RestServerGuard, write_executable};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);
const READ_ONLY_ERR: &str = "net.daester.Kestic.Error.ReadOnlyDestination";

struct ReadOnlyRestProxy {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ReadOnlyRestProxy {
    fn start_with_status(upstream_port: u16, status: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind read-only proxy");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("proxy addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let upstream = SocketAddr::from(([127, 0, 0, 1], upstream_port));
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        thread::spawn(move || handle_proxy_conn(stream, upstream, status));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    fn repo_url(&self, repo_name: &str) -> String {
        format!("http://{}/{repo_name}", self.addr)
    }
}

impl Drop for ReadOnlyRestProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_proxy_conn(mut client: TcpStream, upstream_addr: SocketAddr, deny_status: &str) {
    let mut reader = BufReader::new(client.try_clone().expect("clone stream"));
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let method = request_line.split_whitespace().next().unwrap_or("");
    let mut headers = Vec::new();
    let mut content_len: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_len = v.trim().parse().unwrap_or(0);
        }
        headers.push(line);
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body).is_err() {
        return;
    }
    if !matches!(method, "GET" | "HEAD") {
        let resp = format!(
            "HTTP/1.1 {deny_status}\r\nContent-Length: 9\r\nConnection: close\r\n\r\nReadOnly\n"
        );
        let _ = client.write_all(resp.as_bytes());
        return;
    }
    let Ok(mut upstream) = TcpStream::connect(upstream_addr) else {
        return;
    };
    let _ = upstream.write_all(request_line.as_bytes());
    for h in headers {
        if !h.to_ascii_lowercase().starts_with("connection:") {
            let _ = upstream.write_all(h.as_bytes());
        }
    }
    let _ = upstream.write_all(b"Connection: close\r\n\r\n");
    if !body.is_empty() {
        let _ = upstream.write_all(&body);
    }
    let _ = std::io::copy(&mut upstream, &mut client);
}

struct EnvSpyWrapper {
    path: PathBuf,
    work: PathBuf,
}

impl EnvSpyWrapper {
    fn create(work: &Path, bin: &Path) -> Self {
        fs::create_dir_all(work).expect("mkdir spy");
        let path = work.join("env-spy");
        let calls = quote_shell(&work.join("calls.log").to_string_lossy());
        let cmdlines = quote_shell(&work.join("cmdlines.log").to_string_lossy());
        let bin_q = quote_shell(&bin.to_string_lossy());
        let script = format!(
            "#!/bin/sh\n\
             has_env=no\n\
             [ -n \"${{RESTIC_PASSWORD+x}}\" ] && has_env=yes\n\
             printf 'ENV_PASS=%s ARGS=%s\\n' \"$has_env\" \"$*\" >> {calls}\n\
             tr '\\0' ' ' < /proc/$$/cmdline >> {cmdlines}\n\
             printf '\\n' >> {cmdlines}\n\
             exec {bin_q} \"$@\"\n"
        );
        write_executable(&path, &script);
        Self {
            path,
            work: work.to_path_buf(),
        }
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn cmdlines(&self) -> String {
        fs::read_to_string(self.work.join("cmdlines.log")).unwrap_or_default()
    }
}

fn restic_env(bin: &Path, repo: &str, password: &str, args: &[&str], dir: &Path) -> Output {
    fs::create_dir_all(dir).expect("mkdir direct");
    Command::new(bin)
        .arg("-r")
        .arg(repo)
        .args(args)
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .output()
        .expect("spawn restic")
}

fn repo_keys_env(bin: &Path, repo: &str, password: &str, dir: &Path) -> KeyList {
    let out = restic_env(bin, repo, password, &["key", "list", "--json"], dir);
    assert!(out.status.success());
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("parse key list")
}

fn chmod_recursive_readonly(path: &Path) {
    for entry in fs::read_dir(path).expect("read_dir") {
        let p = entry.expect("dir entry").path();
        if p.is_dir() {
            chmod_recursive_readonly(&p);
        } else {
            fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).expect("chmod 0444");
        }
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o555)).expect("chmod 0555");
}

fn chmod_recursive_writable(path: &Path) {
    if !path.exists() {
        return;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).ok();
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                chmod_recursive_writable(&p);
            } else {
                fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).ok();
            }
        }
    }
}

struct ReadOnlyGuard(PathBuf);
impl Drop for ReadOnlyGuard {
    fn drop(&mut self) {
        chmod_recursive_writable(&self.0);
    }
}

fn stored_repo_password(dest_id: &str) -> Option<String> {
    let dest_id = DestinationId::parse(dest_id).expect("valid dest id");
    isolated_secret_store()
        .get_secret(&dest_id, &SecretKind::Repo)
        .expect("read repo secret")
        .and_then(|v| v.as_str().ok().map(str::to_owned))
}

fn local_dest(name: &str, repo: &Path) -> Destination {
    Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("local dest")
}

fn start_rig(root: &Path, variant: &ResticVariant, base: &str) -> DaemonRig {
    DaemonRig::start(root, variant, base, START, |o| {
        o.enable_monitors = false;
        o.enable_scheduler = false;
    })
}

fn start_spy_daemon(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    spy_bin: &Path,
) -> TestDaemon {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let mut opts = TestDaemonOpts::new(&sub, &bus, spy_bin, Arc::new(TickClock::new(START)));
    opts.enable_monitors = false;
    opts.enable_scheduler = false;
    spawn_test_daemon(root, opts)
}

fn seed_repo_with_snapshot_and_kit(
    bin: &Path,
    repo: &Path,
    src: &Path,
    daily_pw: &str,
    kit_pw: &str,
    work: &Path,
) {
    copy_template_repo_with_passwords(bin, repo, daily_pw, Some(kit_pw));
    let repo_s = repo.to_string_lossy().into_owned();
    let src_s = src.to_string_lossy().into_owned();
    assert!(
        restic_env(
            bin,
            &repo_s,
            daily_pw,
            &[
                "backup",
                "--host",
                "other-host",
                "--tag",
                "kestic:aaaa2222",
                &src_s
            ],
            work,
        )
        .status
        .success()
    );
}

fn verify_ro_connect_and_restore(
    root: &Path,
    variant: &ResticVariant,
    sub: &str,
    dest: &Destination,
    password: &str,
    as_recovery_passphrase: bool,
    expected_file: &[u8],
) {
    let rig = start_rig(root, variant, sub);
    let client = &rig.daemon.client;
    let res = client
        .connect_destination(
            dest,
            password,
            &BackendSecrets::default(),
            as_recovery_passphrase,
        )
        .expect("read-only connect succeeds");

    assert!(res.read_only && !res.new_daily_key_added);
    assert!(res.old_daily_key.is_none() && res.removal_token.is_none());
    let current_key = res
        .keys
        .iter()
        .find(|k| k.current)
        .expect("current key dto");
    let expected_role = if as_recovery_passphrase {
        KeyRole::Recovery
    } else {
        KeyRole::Daily
    };
    assert_eq!(current_key.role, expected_role);
    assert_eq!(
        stored_repo_password(&res.destination_id).as_deref(),
        Some(password)
    );

    let state = client.get_state().expect("get state");
    let dest_id = DestinationId::parse(&res.destination_id).expect("dest id");
    let summary = dest_summary(&state, &dest_id);
    assert!(summary.destination.read_only);
    assert_eq!(summary.destination.recovery_kit_key(), None);
    assert_eq!(
        summary.destination.maintenance.prune,
        MaintenanceEntrySchedule::ManualOnly
    );
    assert_eq!(
        summary.destination.maintenance.check,
        MaintenanceEntrySchedule::ManualOnly
    );
    assert_eq!(summary.kit_hint(false), KitHint::HasKit);

    let snaps = client
        .list_destination_snapshots(&res.destination_id)
        .expect("list snapshots");
    let snap_id = snaps
        .described
        .first()
        .and_then(|d| d.snapshots.first())
        .or_else(|| snaps.orphaned.first().and_then(|o| o.snapshots.first()))
        .or_else(|| snaps.unassigned.first())
        .expect("at least one snapshot")
        .id
        .clone();
    let restore_dir = root.join(format!("{}-restored", variant.sub(sub)));
    let run_id = client
        .start_restore(&RestoreRequest {
            destination_id: res.destination_id.clone(),
            snapshot_id: snap_id.clone(),
            selection: Vec::new(),
            target: RestoreTarget::NewFolder {
                dir: restore_dir.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Never,
            preview_id: None,
        })
        .expect("start restore on read-only destination");
    assert_eq!(wait_run_status(client, &run_id, TIMEOUT), RunStatus::Ok);
    assert_eq!(
        fs::read(restore_dir.join("a.txt")).expect("read"),
        expected_file
    );
    if !as_recovery_passphrase {
        let ro_backup = Backup::new(
            "EverydayROCheck",
            Source::folder(restore_dir),
            dest_id.clone(),
        )
        .expect("b");
        assert_dbus_error_name(
            &client
                .add_backup(&ro_backup)
                .expect_err("AddBackup refused on everyday read-only connect"),
            READ_ONLY_ERR,
        );
    }
    rig.daemon.stop();

    let rig2 = start_rig(root, variant, sub);
    let state2 = rig2.daemon.client.get_state().expect("state after restart");
    assert!(dest_summary(&state2, &dest_id).destination.read_only);
    let restore_dir2 = root.join(format!("{}-restored2", variant.sub(sub)));
    let run_id2 = rig2
        .daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: res.destination_id,
            snapshot_id: snap_id,
            selection: Vec::new(),
            target: RestoreTarget::NewFolder {
                dir: restore_dir2.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Never,
            preview_id: None,
        })
        .expect("start restore after restart");
    assert_eq!(
        wait_run_status(&rig2.daemon.client, &run_id2, TIMEOUT),
        RunStatus::Ok
    );
    assert_eq!(
        fs::read(restore_dir2.join("a.txt")).expect("read 2"),
        expected_file
    );
    rig2.daemon.stop();
}

/// AC-M6-06-10 (a, b, c): read-only local repo (`chmod a-w`) with recovery or everyday password
/// falls back to `read_only = true` and restores across restarts (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_10_local_read_only_connect_fallback_and_restore() {
    run_isolated_test(
        "ac_m6_06_10_local_read_only_connect_fallback_and_restore",
        "KESTIC_M6_06_10_LOCAL_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-10"))
            {
                let work = root.join(format!("work-local-{}", variant.label));
                let src = small_tree(&work);
                let expected = fs::read(src.join("a.txt")).expect("read a.txt");
                let daily_pw = strong_password();
                let kit_pw = new_kit_passphrase().expect("kit pw");

                let local_repo = work.join("local-ro");
                seed_repo_with_snapshot_and_kit(
                    &variant.bin,
                    &local_repo,
                    &src,
                    &daily_pw,
                    &kit_pw,
                    &work,
                );
                chmod_recursive_readonly(&local_repo);
                let _ro_guard = ReadOnlyGuard(local_repo.clone());
                let dest_local = local_dest("LocalRO", &local_repo);
                verify_ro_connect_and_restore(
                    root,
                    &variant,
                    "S06B10L",
                    &dest_local,
                    &kit_pw,
                    true,
                    &expected,
                );
                verify_ro_connect_and_restore(
                    root,
                    &variant,
                    "S06B10LD",
                    &dest_local,
                    &daily_pw,
                    false,
                    &expected,
                );
            }
        },
    );
}

/// AC-M6-06-10 (a, b, c): read-only REST proxy (`403 Forbidden` and `405 Method Not Allowed`)
/// falls back to `read_only = true` promptly and restores cleanly.
#[test]
fn ac_m6_06_10_rest_read_only_403_405_connect_and_restore() {
    run_isolated_test(
        "ac_m6_06_10_rest_read_only_403_405_connect_and_restore",
        "KESTIC_M6_06_10_REST_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work-rest");
            let src = small_tree(&work);
            let expected = fs::read(src.join("a.txt")).expect("read a.txt");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");

            let rest_data = work.join("rest-data");
            seed_repo_with_snapshot_and_kit(
                &variant.bin,
                &rest_data.join("repo"),
                &src,
                &daily_pw,
                &kit_pw,
                &work,
            );
            let server = RestServerGuard::start_no_auth(&rest_data);
            let proxy = ReadOnlyRestProxy::start_with_status(server.port, "403 Forbidden");
            let dest_rest = Destination::new(
                "RestRO",
                DestinationKind::Rest {
                    url: proxy.repo_url("repo"),
                    username: None,
                },
            )
            .expect("rest dest");
            verify_ro_connect_and_restore(
                root, &variant, "S06B10R", &dest_rest, &kit_pw, true, &expected,
            );

            let proxy_405 =
                ReadOnlyRestProxy::start_with_status(server.port, "405 Method Not Allowed");
            let dest_405 = Destination::new(
                "Rest405RO",
                DestinationKind::Rest {
                    url: proxy_405.repo_url("repo"),
                    username: None,
                },
            )
            .expect("rest 405 dest");
            let rig = start_rig(root, &variant, "S06B10Edge");
            let t0 = std::time::Instant::now();
            let res_daily = rig
                .daemon
                .client
                .connect_destination(&dest_405, &daily_pw, &BackendSecrets::default(), false)
                .expect("405 daily");
            assert!(t0.elapsed() < Duration::from_secs(10));
            assert!(res_daily.read_only && !res_daily.new_daily_key_added);
            rig.daemon
                .client
                .remove_destination(&res_daily.destination_id)
                .expect("rm");
            let res_kit = rig
                .daemon
                .client
                .connect_destination(&dest_405, &kit_pw, &BackendSecrets::default(), true)
                .expect("405 kit");
            assert!(res_kit.read_only && !res_kit.new_daily_key_added);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-06-10 (a, b, c): local read-only repo with stale exclusive lock falls back to
/// `read_only = true` and restores with both everyday and recovery passphrases.
#[test]
fn ac_m6_06_10_locked_read_only_local_repo_connect_and_restore() {
    run_isolated_test(
        "ac_m6_06_10_locked_read_only_local_repo_connect_and_restore",
        "KESTIC_M6_06_10_LOCKED_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work-locked");
            let src = small_tree(&work);
            let expected = fs::read(src.join("a.txt")).expect("read a.txt");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");

            let locked_repo = work.join("local-locked-ro");
            seed_repo_with_snapshot_and_kit(
                &variant.bin,
                &locked_repo,
                &src,
                &daily_pw,
                &kit_pw,
                &work,
            );
            let lock_id = write_exclusive_lock(&locked_repo, &daily_pw);
            assert!(locked_repo.join("locks").join(&lock_id).is_file());
            let repo_s = locked_repo.to_string_lossy().into_owned();
            assert_eq!(
                restic_env(&variant.bin, &repo_s, &daily_pw, &["cat", "config"], &work)
                    .status
                    .code(),
                Some(11),
            );

            chmod_recursive_readonly(&locked_repo);
            let _ro_guard = ReadOnlyGuard(locked_repo.clone());
            verify_ro_connect_and_restore(
                root,
                &variant,
                "S06B10Lock",
                &local_dest("LocalLockedRO", &locked_repo),
                &daily_pw,
                false,
                &expected,
            );
            verify_ro_connect_and_restore(
                root,
                &variant,
                "S06B10LockKit",
                &local_dest("LocalLockedKitRO", &locked_repo),
                &kit_pw,
                true,
                &expected,
            );
        },
    );
}

/// AC-M6-06-10 (a): read-only local repo whose path contains a quote (`my"repo`) connects cleanly.
#[test]
fn ac_m6_06_10_quoted_path_read_only_connect() {
    run_isolated_test(
        "ac_m6_06_10_quoted_path_read_only_connect",
        "KESTIC_M6_06_10_QUOTED_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work-quoted");
            let src = small_tree(&work);
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");

            let quoted_repo = work.join("my\"repo");
            seed_repo_with_snapshot_and_kit(
                &variant.bin,
                &quoted_repo,
                &src,
                &daily_pw,
                &kit_pw,
                &work,
            );
            chmod_recursive_readonly(&quoted_repo);
            let _ro_quoted = ReadOnlyGuard(quoted_repo.clone());
            let dest_quoted = local_dest("QuotedRO", &quoted_repo);

            let rig = start_rig(root, &variant, "S06B10Quote");
            let res = rig
                .daemon
                .client
                .connect_destination(&dest_quoted, &kit_pw, &BackendSecrets::default(), true)
                .expect("read-only local repo with quote in path");
            assert!(res.read_only && !res.new_daily_key_added);
            rig.daemon.stop();
        },
    );
}

fn assert_read_only_write_methods_refused(
    client: &KesticClient,
    ro_id: &DestinationId,
    ro_backup_id: &BackupId,
    writable_backup_id: &str,
    src: &Path,
) {
    let new_backup =
        Backup::new("NewOnRO", Source::folder(src.to_path_buf()), ro_id.clone()).expect("b");
    assert_dbus_error_name(
        &client.add_backup(&new_backup).expect_err("AddBackup"),
        READ_ONLY_ERR,
    );
    assert_dbus_error_name(
        &client
            .reassign_backup(writable_backup_id, ro_id.as_str())
            .expect_err("ReassignBackup"),
        READ_ONLY_ERR,
    );
    assert_dbus_error_name(
        &client
            .start_backup(ro_backup_id.as_str())
            .expect_err("StartBackup"),
        READ_ONLY_ERR,
    );
    assert_dbus_error_name(
        &client
            .start_backup_override(ro_backup_id.as_str())
            .expect_err("StartBackupOverride"),
        READ_ONLY_ERR,
    );
    assert_dbus_error_name(
        &client
            .run_destination_maintenance(ro_id.as_str())
            .expect_err("Maintenance"),
        READ_ONLY_ERR,
    );
    let fresh_kit = new_kit_passphrase().expect("fresh kit");
    assert_dbus_error_name(
        &client
            .activate_recovery_kit(ro_id.as_str(), &fresh_kit, true, "")
            .expect_err("Kit"),
        READ_ONLY_ERR,
    );
    assert_dbus_error_name(
        &client
            .remove_key(ro_id.as_str(), &"a".repeat(64))
            .expect_err("RemoveKey"),
        READ_ONLY_ERR,
    );
    let adopt_err = client
        .adopt_backups(ro_id.as_str(), &["aaaa2222"])
        .expect_err("AdoptBackups");
    assert!(matches!(adopt_err, KesticDbusError::ReadOnlyDestination(_)));
    assert_dbus_error_name(
        &client
            .remove_old_daily_key(ro_id.as_str(), &"b".repeat(64), "tok")
            .expect_err("RemoveOldDailyKey"),
        READ_ONLY_ERR,
    );
    assert_dbus_error_name(
        &client
            .unlock_destination(ro_id.as_str())
            .expect_err("UnlockDestination"),
        READ_ONLY_ERR,
    );
}

fn assert_start_all_and_daily_slot_skip_read_only(
    client: &KesticClient,
    clock: &TickClock,
    notif: &NotificationCapture,
    state_dir: &Path,
    writable_backup_id: &BackupId,
    ro_backup_id: &BackupId,
    ro_id: &DestinationId,
) {
    let all = client.start_all_backups().expect("StartAllBackups");
    assert_eq!(all.started_run_ids.len(), 1);
    assert!(all.queued_backup_ids.is_empty());
    assert!(
        !all.skipped
            .iter()
            .any(|s| s.backup_id == ro_backup_id.as_str())
    );

    let state = wait_for_state(client, TIMEOUT, "writable backup finished", |s| {
        backup_summary(s, writable_backup_id)
            .last_run
            .as_ref()
            .is_some_and(|r| r.status() != RunStatus::Running)
    });
    assert!(backup_summary(&state, ro_backup_id).last_run.is_none());
    assert!(
        !state
            .recent_runs
            .iter()
            .any(|r| r.destination_id() == ro_id)
    );

    // Advance past 00:00 (both Europe/Zurich and UTC) so Daily { 00:00 } fires for the
    // writable backup while the read-only destination remains skipped.
    clock.set(datetime!(2026-12-02 00:05:00 UTC));
    wait_for_state(client, TIMEOUT, "scheduled writable backup ran", |s| {
        let distinct_ok: std::collections::BTreeSet<&str> = s
            .recent_runs
            .iter()
            .filter(|r| r.backup_id() == Some(writable_backup_id) && r.status() == RunStatus::Ok)
            .map(|r| r.id().as_str())
            .collect();
        distinct_ok.len() >= 2
    });
    clock.wait_ticks(3);
    let state = client.get_state().expect("GetState after daily slot");
    assert!(backup_summary(&state, ro_backup_id).last_run.is_none());
    assert!(
        !state
            .recent_runs
            .iter()
            .any(|r| r.destination_id() == ro_id),
        "AC-M6-06-10 (c): read-only backup must stay skipped when Daily 00:00 fires"
    );

    // Advance to 2 missed Daily { 00:00 } slots for ro_backup (writable_backup has only 1 missed
    // slot since 2026-12-02 00:05). Removing schedule.rs's read_only skip lets
    // evaluate_single_backup_tick persist last_overdue_notified_at synchronously before spawning
    // the BackupOverdue notification thread.
    clock.set(datetime!(2026-12-03 00:05:00 UTC));
    wait_for_state(
        client,
        TIMEOUT,
        "second scheduled writable backup ran",
        |s| {
            let distinct_ok: std::collections::BTreeSet<&str> = s
                .recent_runs
                .iter()
                .filter(|r| {
                    r.backup_id() == Some(writable_backup_id) && r.status() == RunStatus::Ok
                })
                .map(|r| r.id().as_str())
                .collect();
            distinct_ok.len() >= 3
        },
    );
    clock.wait_ticks(3);
    let state = client
        .get_state()
        .expect("GetState after second daily slot");
    assert!(backup_summary(&state, ro_backup_id).last_run.is_none());
    assert!(
        !state
            .recent_runs
            .iter()
            .any(|r| r.destination_id() == ro_id),
        "AC-M6-06-10 (c): read-only backup must stay skipped when second Daily 00:00 fires"
    );
    assert!(
        runtime_state(state_dir, ro_backup_id)
            .last_overdue_notified_at
            .is_none(),
        "AC-M6-06-10 (c): skipped read-only backup must not record last_overdue_notified_at"
    );
    let overdue_seen =
        kestic_test_support::wait::try_poll_within(Duration::from_millis(250), || {
            let notices = notifications_for(notif, "BackupOverdue");
            (!notices.is_empty()).then_some(notices)
        });
    assert!(
        overdue_seen.is_none(),
        "AC-M6-06-10 (c): skipped read-only backup must not trigger BackupOverdue notifications: {overdue_seen:?}"
    );
}

/// AC-M6-06-10 (c): enforces `Error.ReadOnlyDestination` on all write D-Bus methods, skips
/// read-only destinations in `StartAllBackups` and scheduler, and allows read/config operations.
#[test]
fn ac_m6_06_10_read_only_enforcement_and_start_all_skip() {
    run_isolated_test(
        "ac_m6_06_10_read_only_enforcement_and_start_all_skip",
        "KESTIC_M6_06_10_ENFORCE_INNER",
        |root| {
            let (_notif_conn, notif) = start_fake_notifications();
            let variant = latest_variant();
            let rig = start_rig(root, &variant, "S06B10E");
            let client = &rig.daemon.client;
            let writable_fx = rig.add_backup("WritableBackup", |_| {});

            let work = root.join("ro-enforce");
            let src = small_tree(&work);
            let ro_repo = work.join("ro-repo");
            let daily_pw = strong_password();
            let kit_pw = new_kit_passphrase().expect("kit pw");
            seed_repo_with_snapshot_and_kit(
                &variant.bin,
                &ro_repo,
                &src,
                &daily_pw,
                &kit_pw,
                &work,
            );
            chmod_recursive_readonly(&ro_repo);
            let _ro_guard = ReadOnlyGuard(ro_repo.clone());

            let ro_res = client
                .connect_destination(
                    &local_dest("ReadOnlyTarget", &ro_repo),
                    &kit_pw,
                    &BackendSecrets::default(),
                    true,
                )
                .expect("connect read-only");
            let ro_id = DestinationId::parse(&ro_res.destination_id).expect("ro id");
            let config_path = rig.daemon.config_path.clone();
            rig.daemon.stop();

            let mut cfg = load_config(&config_path).expect("load cfg");
            let daily_midnight = Schedule::Daily {
                time: TimeOfDay::new(0, 0).expect("valid time"),
            };
            cfg.backups
                .iter_mut()
                .find(|b| b.id == writable_fx.backup.id)
                .expect("writable backup")
                .schedule = daily_midnight.clone();
            let mut ro_backup =
                Backup::new("ReadOnlyBackup", Source::folder(src.clone()), ro_id.clone())
                    .expect("ro backup");
            ro_backup.schedule = daily_midnight;
            let ro_backup_id = ro_backup.id.clone();
            cfg.backups.push(ro_backup);
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == ro_id)
                .expect("ro dest")
                .set_pending_kit_removal(PendingKeyRemoval {
                    key_id: KeyId::parse("a".repeat(64)).expect("key id"),
                    owner: KeyOwner::new("u", "h").expect("owner"),
                    created: "2026-12-01T00:00:00Z".to_string(),
                });
            save_config(&config_path, &cfg).expect("save cfg");

            let sub = variant.sub("S06B10E");
            let clock = Arc::new(TickClock::new(START));
            let mut opts = TestDaemonOpts::new(
                &sub,
                "net.daester.Kestic.S06B10E_sched",
                &rig.wrapper.path,
                Arc::clone(&clock) as Arc<dyn kestic_core::clock::Clock>,
            );
            opts.enable_monitors = false;
            opts.enable_scheduler = true;
            opts.scheduler_tick_counter = Some(clock.tick_counter());
            let daemon = spawn_test_daemon(root, opts);
            let client = &daemon.client;
            let starts_before = rig.wrapper.started_repo_count();
            assert_read_only_write_methods_refused(
                client,
                &ro_id,
                &ro_backup_id,
                &writable_fx.backup_id_str,
                &src,
            );

            let mut moved_backup = writable_fx.backup.clone();
            moved_backup.destination_id = ro_id.clone();
            let b_rev = backup_revision(client, &writable_fx.backup);
            assert_dbus_error_name(
                &client
                    .update_backup(&moved_backup, &b_rev)
                    .expect_err("UpdateBackup"),
                READ_ONLY_ERR,
            );
            assert_eq!(
                backup_summary(
                    &client
                        .get_state()
                        .expect("state after UpdateBackup refusal"),
                    &writable_fx.backup.id
                )
                .backup
                .destination_id,
                writable_fx.backup.destination_id,
                "AC-M6-06-10 (c): refused UpdateBackup left backup destination unchanged"
            );
            assert_eq!(rig.wrapper.started_repo_count(), starts_before);

            assert_start_all_and_daily_slot_skip_read_only(
                client,
                &clock,
                &notif,
                &daemon.state_dir,
                &writable_fx.backup.id,
                &ro_backup_id,
                &ro_id,
            );
            let state = client.get_state().expect("GetState for read-only edit");

            assert!(client.list_destination_snapshots(ro_id.as_str()).is_ok());
            let mut moved = dest_summary(&state, &ro_id).destination.clone();
            moved.name = "ReadOnlyRenamed".to_string();
            let rev = destination_revision(client, &moved);
            let upd = client
                .update_destination(
                    &moved,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    true,
                    &rev,
                )
                .expect("UpdateDestination on read-only succeeds");
            assert_eq!(upd.outcome, DestinationUpdateOutcome::Saved);
            client
                .remove_backup(ro_backup_id.as_str())
                .expect("remove backup");
            client
                .remove_destination(ro_id.as_str())
                .expect("remove read-only dest");
            daemon.stop();
        },
    );
}

/// AC-M6-06-11 (a, b, e): edge-whitespace everyday password and recovery passphrase connect via
/// single `RESTIC_PASSWORD` fallback on writable repos and rotate to a clean everyday key
/// (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_edge_whitespace_connect_writable_dual_restic() {
    run_isolated_test(
        "ac_m6_06_11_edge_whitespace_connect_writable_dual_restic",
        "KESTIC_M6_06_11_WRITABLE_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let work = root.join(format!("w-{}", variant.label));
                let src = small_tree(&work);
                let repo = work.join("repo-w");
                let edge_pw = format!("  {}  ", strong_password());
                copy_template_repo_with_passwords(&variant.bin, &repo, &edge_pw, None);

                let spy = EnvSpyWrapper::create(&work.join("spy-w"), &variant.bin);
                let daemon = start_spy_daemon(root, &variant, "S06B11W", &spy.path);
                let client = &daemon.client;
                let none = BackendSecrets::default();
                let dest = local_dest("WritableWS", &repo);

                assert!(
                    client
                        .test_destination_connection(&dest, "connect", &edge_pw, &none)
                        .expect("probe")
                        .ok
                );
                let before_connect = spy.calls().len();
                let res = client
                    .connect_destination(&dest, &edge_pw, &none, false)
                    .expect("ConnectDestination writable edge-whitespace");
                let calls = spy.calls();
                let connect_calls = &calls[before_connect..];
                let first_no = connect_calls
                    .iter()
                    .position(|c| c.starts_with("ENV_PASS=no"))
                    .expect("no");
                let first_yes = connect_calls
                    .iter()
                    .position(|c| c.starts_with("ENV_PASS=yes"))
                    .expect("yes");
                assert!(first_no < first_yes);
                assert!(res.new_daily_key_added && !res.read_only && !res.password_via_env);
                let stored = stored_repo_password(&res.destination_id).expect("stored pw");
                assert!(is_acceptable_password(&stored) && stored != edge_pw);
                assert_no_secret(
                    &fs::read_to_string(&daemon.config_path).expect("cfg"),
                    &edge_pw,
                    "cfg",
                );
                assert_no_secret(&spy.cmdlines(), &edge_pw, "/proc/cmdline");

                check_writable_edge_whitespace_recovery(client, &variant, &work, &src, &spy);
                daemon.stop();
            }
        },
    );
}

fn check_writable_edge_whitespace_recovery(
    client: &KesticClient,
    variant: &ResticVariant,
    work: &Path,
    src: &Path,
    spy: &EnvSpyWrapper,
) {
    let rec_edge_pw = format!("\t{} ", strong_password());
    let rec_repo = work.join("repo-rec-ws");
    let normal_old_daily = strong_password();
    let tpl = copy_template_repo_with_passwords(
        &variant.bin,
        &rec_repo,
        &normal_old_daily,
        Some(&rec_edge_pw),
    );
    let old_daily_id = KeyId::parse(&tpl.daily_key_id).expect("old daily key id");
    let rec_id = KeyId::parse(tpl.kit_key_id.as_deref().expect("kit key id")).expect("rec key id");
    let meta_backup = Backup::with_id(
        BackupId::parse("aaaa2222").expect("id"),
        "Docs",
        Source::folder(src.to_path_buf()),
        local_dest("A", &rec_repo).id,
    )
    .expect("backup");
    let meta_doc = MetaDocument::new(
        &meta_backup,
        MetaKeys {
            daily_key_id: Some(old_daily_id),
            recovery_key_id: Some(rec_id),
        },
    );
    let mut meta_cmd = Command::new(&variant.bin);
    meta_cmd
        .args([
            "-r",
            &rec_repo.to_string_lossy(),
            "backup",
            "--stdin",
            "--stdin-filename",
            "kestic-meta.json",
            "--tag",
            "kestic-meta:aaaa2222",
            "--host",
            "other-host",
        ])
        .env("RESTIC_PASSWORD", &rec_edge_pw)
        .env("RESTIC_CACHE_DIR", work.join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let mut child = meta_cmd.spawn().expect("spawn meta");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(&meta_doc.to_bytes())
        .expect("write");
    assert!(child.wait().expect("wait").success());

    let res_rec = client
        .connect_destination(
            &local_dest("RecWS", &rec_repo),
            &rec_edge_pw,
            &BackendSecrets::default(),
            false,
        )
        .expect("connect with edge-whitespace recovery passphrase");
    assert!(
        res_rec.used_recovery_passphrase
            && res_rec.new_daily_key_added
            && !res_rec.password_via_env
    );
    let stored = stored_repo_password(&res_rec.destination_id).expect("stored pw");
    assert!(is_acceptable_password(&stored) && stored != rec_edge_pw);
    let token = res_rec.removal_token.expect("removal token");
    let old_dto = res_rec.old_daily_key.expect("old daily key");
    client
        .remove_old_daily_key(&res_rec.destination_id, &old_dto.id, &token)
        .expect("RemoveOldDailyKey works");
    assert_no_secret(&spy.cmdlines(), &rec_edge_pw, "/proc/cmdline");
}

/// AC-M6-06-11 (a, b): UTF-8 BOM (`\u{feff}`), `--password-file` BOM-stripped repos, and
/// pure-whitespace passwords (`" "`, `"   "`) connect and rotate cleanly (dual-version 0.18.0 +
/// latest).
#[test]
fn ac_m6_06_11_bom_and_pure_whitespace_connect() {
    run_isolated_test(
        "ac_m6_06_11_bom_and_pure_whitespace_connect",
        "KESTIC_M6_06_11_BOM_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let work = root.join(format!("bom-{}", variant.label));
                let spy = EnvSpyWrapper::create(&work.join("spy-bom"), &variant.bin);
                let daemon = start_spy_daemon(root, &variant, "S06B11B", &spy.path);
                let client = &daemon.client;

                for (idx, bom_pw) in [
                    format!("\u{feff}{}", strong_password()),
                    "\u{feff}".to_string(),
                ]
                .iter()
                .enumerate()
                {
                    let bom_repo = work.join(format!("repo-bom-ws-{idx}"));
                    copy_template_repo_with_passwords(&variant.bin, &bom_repo, bom_pw, None);
                    let res = client
                        .connect_destination(
                            &local_dest(&format!("BomWS{idx}"), &bom_repo),
                            bom_pw,
                            &BackendSecrets::default(),
                            false,
                        )
                        .expect("BOM connect");
                    assert!(!res.new_daily_key_added && !res.read_only && !res.password_via_env);
                    assert_eq!(
                        stored_repo_password(&res.destination_id).as_deref(),
                        Some(bom_pw.as_str())
                    );
                    if idx == 0 {
                        assert_no_secret(&spy.cmdlines(), bom_pw, "/proc/cmdline");
                    } else {
                        assert!(
                            !spy.cmdlines().contains('\u{feff}'),
                            "BOM-only password leaked into /proc/cmdline"
                        );
                    }
                    client
                        .list_destination_snapshots(&res.destination_id)
                        .expect("list snapshots");
                }

                let stripped_repo = work.join("repo-bom-pf-stripped");
                fs::create_dir_all(&stripped_repo).expect("mkdir stripped repo");
                let plain_pw = strong_password();
                let bom_padded = format!("\u{feff}{plain_pw}");
                let pf_path = work.join("bom-init.pw");
                fs::write(&pf_path, &bom_padded).expect("write bom file");
                fs::set_permissions(&pf_path, fs::Permissions::from_mode(0o600)).expect("chmod");
                assert!(
                    Command::new(&variant.bin)
                        .args([
                            "-r",
                            &stripped_repo.to_string_lossy(),
                            "init",
                            "--password-file"
                        ])
                        .arg(&pf_path)
                        .env("RESTIC_CACHE_DIR", work.join("cache-pf"))
                        .status()
                        .expect("init")
                        .success()
                );
                let _ = fs::remove_file(&pf_path);

                assert_dbus_error_name(
                    &client
                        .connect_destination(
                            &local_dest("BomStripped", &stripped_repo),
                            &bom_padded,
                            &BackendSecrets::default(),
                            false,
                        )
                        .expect_err("BOM-padded password must not match stripped key"),
                    "net.daester.Kestic.Error.WrongPassword",
                );
                let ok_res = client
                    .connect_destination(
                        &local_dest("BomStrippedOk", &stripped_repo),
                        &plain_pw,
                        &BackendSecrets::default(),
                        false,
                    )
                    .expect("stripped key connects cleanly");
                assert!(!ok_res.read_only && !ok_res.password_via_env);

                for (idx, ws_pw) in [" ", "   "].iter().enumerate() {
                    let ws_repo = work.join(format!("repo-only-ws-{idx}"));
                    copy_template_repo_with_passwords(&variant.bin, &ws_repo, ws_pw, None);
                    let ws_res = client
                        .connect_destination(
                            &local_dest(&format!("OnlyWS{idx}"), &ws_repo),
                            ws_pw,
                            &BackendSecrets::default(),
                            false,
                        )
                        .expect("connect pure-whitespace");
                    assert!(
                        ws_res.new_daily_key_added && !ws_res.password_via_env && !ws_res.read_only
                    );
                    assert!(is_acceptable_password(
                        &stored_repo_password(&ws_res.destination_id).expect("stored pw")
                    ));
                }
                daemon.stop();
            }
        },
    );
}

/// AC-M6-06-11 (c, e): edge-whitespace password on a read-only repository keeps the entered
/// password (`password_via_env = true`), restores via `RESTIC_PASSWORD`, renders
/// `RESTIC_PASSWORD="$(kestic secret get <id>)"`, and never leaks into `/proc/<pid>/cmdline`
/// (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_edge_whitespace_connect_read_only_dual_restic() {
    run_isolated_test(
        "ac_m6_06_11_edge_whitespace_connect_read_only_dual_restic",
        "KESTIC_M6_06_11_READONLY_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let work = root.join(format!("ro-ws-{}", variant.label));
                let src = small_tree(&work);
                let expected = fs::read(src.join("a.txt")).expect("read a.txt");
                let edge_pw = format!(" {} ", strong_password());
                let repo = work.join("repo-ro-ws");
                copy_template_repo_with_passwords(&variant.bin, &repo, &edge_pw, None);
                assert!(
                    restic_env(
                        &variant.bin,
                        &repo.to_string_lossy(),
                        &edge_pw,
                        &["backup", &src.to_string_lossy()],
                        &work,
                    )
                    .status
                    .success()
                );
                chmod_recursive_readonly(&repo);
                let _ro_guard = ReadOnlyGuard(repo.clone());

                let spy = EnvSpyWrapper::create(&work.join("spy-ro"), &variant.bin);
                let daemon = start_spy_daemon(root, &variant, "S06B11R", &spy.path);
                let client = &daemon.client;
                let res = client
                    .connect_destination(
                        &local_dest("ReadOnlyWS", &repo),
                        &edge_pw,
                        &BackendSecrets::default(),
                        false,
                    )
                    .expect("connect read-only edge-whitespace");
                assert!(res.read_only && res.password_via_env && !res.new_daily_key_added);
                assert_eq!(
                    stored_repo_password(&res.destination_id).as_deref(),
                    Some(edge_pw.as_str())
                );
                assert_no_secret(
                    &fs::read_to_string(&daemon.config_path).expect("cfg"),
                    &edge_pw,
                    "config.toml",
                );
                let post_connect_calls = spy.calls().len();

                let snaps = client
                    .list_destination_snapshots(&res.destination_id)
                    .expect("list snapshots");
                let restore_dir = work.join("restored");
                let run_id = client
                    .start_restore(&RestoreRequest {
                        destination_id: res.destination_id.clone(),
                        snapshot_id: snaps.unassigned[0].id.clone(),
                        selection: Vec::new(),
                        target: RestoreTarget::NewFolder {
                            dir: restore_dir.to_string_lossy().into_owned(),
                        },
                        overwrite: RestoreOverwrite::Never,
                        preview_id: None,
                    })
                    .expect("start restore");
                assert_eq!(wait_run_status(client, &run_id, TIMEOUT), RunStatus::Ok);
                assert_eq!(fs::read(restore_dir.join("a.txt")).expect("read"), expected);
                let detail = client.get_run_detail(&run_id).expect("run detail");
                assert!(
                    detail.run.commands()[0]
                        .env_keys
                        .iter()
                        .any(|k| k == "RESTIC_PASSWORD")
                );
                assert!(
                    !detail.run.commands()[0]
                        .env_keys
                        .iter()
                        .any(|k| k == "RESTIC_PASSWORD_COMMAND")
                );

                let state = client.get_state().expect("state");
                let saved_dest = dest_summary(
                    &state,
                    &DestinationId::parse(&res.destination_id).expect("id"),
                )
                .destination
                .clone();
                assert!(
                    client
                        .test_destination_connection(
                            &saved_dest,
                            "probe",
                            "",
                            &BackendSecrets::default()
                        )
                        .expect("probe")
                        .ok
                );
                let post_calls = spy.calls();
                let repo_calls: Vec<&String> = post_calls[post_connect_calls..]
                    .iter()
                    .filter(|c| !c.ends_with("ARGS=version --json"))
                    .collect();
                assert!(!repo_calls.is_empty());
                assert!(
                    repo_calls.iter().all(|c| c.starts_with("ENV_PASS=yes")),
                    "expected all post-connect restic repo calls to use ENV_PASS=yes: {repo_calls:?}"
                );
                verify_shell_env_opens_repo(&variant, &work, &saved_dest, &edge_pw, &spy);
                daemon.stop();
            }
        },
    );
}

fn verify_shell_env_opens_repo(
    variant: &ResticVariant,
    work: &Path,
    saved_dest: &Destination,
    edge_pw: &str,
    spy: &EnvSpyWrapper,
) {
    let resolved = check_binary_version(&variant.bin).expect("resolved restic");
    let ctx = CommandContext {
        destination: saved_dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: Path::new("kestic"),
        state_dir: work,
    };
    let shown = show_command(CommandKind::Snapshots, &ctx).expect("show command");
    assert!(shown.contains(&format!(
        "RESTIC_PASSWORD=\"$(kestic secret get {})\"",
        saved_dest.id
    )));

    fs::create_dir_all(work.join("bin")).expect("mkdir bin");
    let kestic_stub = work.join("bin/kestic");
    let pw_file = work.join("stub-secret");
    fs::write(&pw_file, edge_pw).expect("write stub pw");
    write_executable(
        &kestic_stub,
        &format!(
            "#!/bin/sh\n[ \"$1\" = secret ] && [ \"$2\" = get ] && exec cat {}\nexit 1\n",
            quote_shell(&pw_file.to_string_lossy())
        ),
    );
    let sh_env = shell_environment(saved_dest, "Paste into a new terminal.");
    let script = format!(
        "{sh_env}{} snapshots --no-lock --json >/dev/null\n",
        quote_shell(&variant.bin.to_string_lossy())
    );
    let sh_out = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", work.join("bin").display()),
        )
        .env("RESTIC_PASSWORD_COMMAND", "false")
        .env("RESTIC_CACHE_DIR", work.join("cache-sh"))
        .output()
        .expect("run shell_environment");
    assert!(sh_out.status.success());
    assert_no_secret(&spy.cmdlines(), edge_pw, "/proc/cmdline");
}

/// AC-M6-06-11 (d): a repository created earlier by Kestic with an edge-whitespace password
/// connects on the first path without `RESTIC_PASSWORD` fallback and without adding a new key
/// (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_d_kestic_created_trimmed_password_connects_without_fallback() {
    run_isolated_test(
        "ac_m6_06_11_d_kestic_created_trimmed_password_connects_without_fallback",
        "KESTIC_M6_06_11D_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let work = root.join(format!("work-d-{}", variant.label));
                let repo = work.join("repo");
                let core_pw = strong_password();
                let padded_pw = format!(" {core_pw} ");
                copy_template_repo_with_passwords(&variant.bin, &repo, &core_pw, None);
                let repo_s = repo.to_string_lossy().into_owned();
                let keys_before = repo_keys_env(&variant.bin, &repo_s, &core_pw, &work);

                let spy = EnvSpyWrapper::create(&work.join("spy-d"), &variant.bin);
                let daemon = start_spy_daemon(root, &variant, "S06B11D", &spy.path);
                let res = daemon
                    .client
                    .connect_destination(
                        &local_dest("Trimmed", &repo),
                        &padded_pw,
                        &BackendSecrets::default(),
                        false,
                    )
                    .expect("connect trimmed repo");

                assert!(!res.new_daily_key_added && !res.password_via_env && !res.read_only);
                assert!(!spy.calls().is_empty());
                assert!(!spy.calls().iter().any(|c| c.starts_with("ENV_PASS=yes")));
                assert_no_secret(&spy.cmdlines(), &padded_pw, "/proc/cmdline");
                daemon
                    .client
                    .list_destination_snapshots(&res.destination_id)
                    .expect("list snapshots");
                let keys_after = repo_keys_env(&variant.bin, &repo_s, &core_pw, &work);
                assert_eq!(keys_after.entries().len(), keys_before.entries().len());
                daemon.stop();
            }
        },
    );
}
