// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S06b over D-Bus with real restic (0.18.0 + latest): read-only fallback (`AC-M6-06-10`) and
//! edge-whitespace existing-password fallback (`AC-M6-06-11`).

use crate::common;

use common::VersionDependent;
use common::m3::{
    M3DaemonOpts, M3Rig, ResticVariant, assert_dbus_error_name, backup_summary, dest_summary,
    latest_variant, restic_variants_all, spawn_m3_daemon, wait_for_state,
};
use common::m4::small_tree;
use common::revision::{backup_revision, destination_revision};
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
use kestic_test_support::wait::wait_until_within;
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

/// Minimal read-only HTTP proxy in front of `RestServerGuard`: forwards `GET` and `HEAD`, and
/// refuses `POST`, `PUT`, `PATCH`, `DELETE` with HTTP 403 Forbidden (simulating a read-only REST
/// repository where `key add` / `locks` fail with 403).
struct ReadOnlyRestProxy {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ReadOnlyRestProxy {
    fn start(upstream_port: u16) -> Self {
        Self::start_with_status(upstream_port, "403 Forbidden")
    }

    fn start_with_status(upstream_port: u16, status: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind read-only proxy");
        listener
            .set_nonblocking(true)
            .expect("nonblocking proxy listener");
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

/// Restic wrapper recording invocations, whether `RESTIC_PASSWORD` was set in env, and raw
/// `/proc/$$/cmdline` bytes (never logging the password itself).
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
    assert!(
        out.status.success(),
        "key list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("parse key list")
}

fn chmod_recursive_readonly(path: &Path) {
    for entry in fs::read_dir(path).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let p = entry.path();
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
    common::isolated_secret_store()
        .get_secret(&dest_id, &SecretKind::Repo)
        .expect("read repo secret")
        .and_then(|v| v.as_str().ok().map(str::to_owned))
}

fn wait_run(client: &KesticClient, run_id: &str) -> RunStatus {
    wait_until_within(TIMEOUT, "run finishes", || {
        client
            .get_run_detail(run_id)
            .ok()
            .is_some_and(|d| !matches!(d.run.status(), RunStatus::Pending | RunStatus::Running))
    });
    client
        .get_run_detail(run_id)
        .expect("run detail")
        .run
        .status()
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

fn start_rig(root: &Path, variant: &ResticVariant, base: &str) -> M3Rig {
    M3Rig::start(root, variant, base, START, |o| {
        o.enable_monitors = false;
        o.enable_scheduler = false;
    })
}

fn start_spy_daemon(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    spy_bin: &Path,
) -> common::m3::M3Daemon {
    let sub = variant.sub(base);
    let bus = variant.bus_name(base);
    let mut opts = M3DaemonOpts::new(
        &sub,
        &bus,
        spy_bin,
        Arc::new(common::m3::TickClock::new(START)),
    );
    opts.enable_monitors = false;
    opts.enable_scheduler = false;
    spawn_m3_daemon(root, opts)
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
    let none = BackendSecrets::default();
    let res = client
        .connect_destination(dest, password, &none, as_recovery_passphrase)
        .expect("read-only connect succeeds");

    assert!(res.read_only, "AC-M6-06-10 (b): result.read_only is true");
    assert!(
        !res.new_daily_key_added,
        "AC-M6-06-10 (a): no new daily key added on read-only repo"
    );
    assert!(
        res.old_daily_key.is_none() && res.removal_token.is_none(),
        "AC-M6-06-10 (a): no old-daily-key removal offer on read-only repo"
    );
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
    assert_eq!(
        current_key.role, expected_role,
        "AC-M6-06-10 (a): current key role preserved on read-only fallback"
    );
    assert_eq!(
        stored_repo_password(&res.destination_id).as_deref(),
        Some(password),
        "AC-M6-06-10 (a): entered passphrase stored in Secret Service so restore works"
    );

    let state = client.get_state().expect("get state");
    let dest_id = DestinationId::parse(&res.destination_id).expect("dest id");
    let summary = dest_summary(&state, &dest_id);
    assert!(
        summary.destination.read_only,
        "AC-M6-06-10 (b): DestinationSummaryDto exposes read_only = true"
    );
    assert_eq!(
        summary.destination.recovery_kit_key(),
        None,
        "AC-M6-06-10 (a): no recovery kit recorded"
    );
    assert_eq!(
        summary.destination.maintenance.prune,
        MaintenanceEntrySchedule::ManualOnly,
        "AC-M6-06-10 (a): prune set to ManualOnly"
    );
    assert_eq!(
        summary.destination.maintenance.check,
        MaintenanceEntrySchedule::ManualOnly,
        "AC-M6-06-10 (a): check set to ManualOnly"
    );
    assert_eq!(
        summary.kit_hint(false),
        KitHint::HasKit,
        "AC-M6-06-10 (a): missing-recovery-kit hint hidden"
    );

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
    assert_eq!(
        wait_run(client, &run_id),
        RunStatus::Ok,
        "AC-M6-06-10 (c): restore on read-only destination succeeds"
    );
    assert_eq!(
        fs::read(restore_dir.join("a.txt")).expect("read restored file"),
        expected_file,
        "AC-M6-06-10 (c): restored file matches source"
    );
    if !as_recovery_passphrase {
        let ro_backup = Backup::new(
            "EverydayROCheck",
            Source::folder(restore_dir),
            dest_id.clone(),
        )
        .expect("backup");
        assert_dbus_error_name(
            &client
                .add_backup(&ro_backup)
                .expect_err("AddBackup refused on everyday read-only connect"),
            READ_ONLY_ERR,
        );
    }
    rig.daemon.stop();

    // Verify read_only persists across daemon restart and restore still succeeds.
    let rig2 = start_rig(root, variant, sub);
    let state2 = rig2.daemon.client.get_state().expect("state after restart");
    assert!(
        dest_summary(&state2, &dest_id).destination.read_only,
        "AC-M6-06-10 (b): read_only persists after daemon restart"
    );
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
    assert_eq!(wait_run(&rig2.daemon.client, &run_id2), RunStatus::Ok);
    assert_eq!(
        fs::read(restore_dir2.join("a.txt")).expect("read restored file 2"),
        expected_file
    );
    rig2.daemon.stop();
}

/// AC-M6-06-10 (a, b, c): connecting to a read-only local repo (`chmod a-w`) with either a
/// recovery passphrase or an everyday password falls back to `read_only = true`, stores the
/// entered password, hides the missing-kit hint, sets maintenance to `ManualOnly`, and restores
/// identical files across restarts (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_10_local_read_only_connect_fallback_and_restore() {
    common::run_isolated_test(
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

                // Same read-only repo connected with everyday password (`as_recovery_passphrase = false`).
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

/// AC-M6-06-10 (a, b, c): connecting a read-only REST proxy (`403 Forbidden` and `405 Method Not
/// Allowed` on POST/DELETE) falls back to `read_only = true` promptly, hides the missing-kit hint,
/// sets maintenance to `ManualOnly`, and restores identical files across restarts (dual-version
/// 0.18.0 + latest).
#[test]
fn ac_m6_06_10_rest_read_only_403_405_connect_and_restore() {
    common::run_isolated_test(
        "ac_m6_06_10_rest_read_only_403_405_connect_and_restore",
        "KESTIC_M6_06_10_REST_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-10"))
            {
                let work = root.join(format!("work-rest-{}", variant.label));
                let src = small_tree(&work);
                let expected = fs::read(src.join("a.txt")).expect("read a.txt");
                let daily_pw = strong_password();
                let kit_pw = new_kit_passphrase().expect("kit pw");

                // Read-only REST proxy in front of rest-server (403 on POST/DELETE).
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
                let proxy = ReadOnlyRestProxy::start(server.port);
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

                // HTTP 405 Method Not Allowed REST proxy aborts retries promptly for both keys.
                verify_ro_405_rest_proxy(root, &variant, &work, &src, &daily_pw, &kit_pw);
            }
        },
    );
}

/// AC-M6-06-10 (a, b, c): a local read-only repository that also carries a stale exclusive lock
/// (`restic cat config` exits 11) still falls back to `read_only = true` and restores cleanly with
/// both everyday password and recovery passphrase (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_10_locked_read_only_local_repo_connect_and_restore() {
    common::run_isolated_test(
        "ac_m6_06_10_locked_read_only_local_repo_connect_and_restore",
        "KESTIC_M6_06_10_LOCKED_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-10"))
            {
                let work = root.join(format!("work-locked-{}", variant.label));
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
                assert!(
                    locked_repo.join("locks").join(&lock_id).is_file(),
                    "AC-M6-06-10: stale exclusive lock remains in locks/"
                );
                let repo_s = locked_repo.to_string_lossy().into_owned();
                assert_eq!(
                    restic_env(&variant.bin, &repo_s, &daily_pw, &["cat", "config"], &work)
                        .status
                        .code(),
                    Some(11),
                    "AC-M6-06-10: cat config exits 11 on locked repo"
                );

                chmod_recursive_readonly(&locked_repo);
                let _ro_guard = ReadOnlyGuard(locked_repo.clone());
                let dest = local_dest("LocalLockedRO", &locked_repo);
                verify_ro_connect_and_restore(
                    root,
                    &variant,
                    "S06B10Lock",
                    &dest,
                    &daily_pw,
                    false,
                    &expected,
                );
                let dest_kit = local_dest("LocalLockedKitRO", &locked_repo);
                verify_ro_connect_and_restore(
                    root,
                    &variant,
                    "S06B10LockKit",
                    &dest_kit,
                    &kit_pw,
                    true,
                    &expected,
                );
            }
        },
    );
}

/// AC-M6-06-10 (a): a read-only local repository whose path contains a quote (`my"repo`) connects
/// cleanly in read-only mode without adding a new key (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_10_quoted_path_read_only_connect() {
    common::run_isolated_test(
        "ac_m6_06_10_quoted_path_read_only_connect",
        "KESTIC_M6_06_10_QUOTED_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-10"))
            {
                let work = root.join(format!("work-quoted-{}", variant.label));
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
                let res_quoted = rig
                    .daemon
                    .client
                    .connect_destination(&dest_quoted, &kit_pw, &BackendSecrets::default(), true)
                    .expect("read-only local repo with quote in path");
                assert!(res_quoted.read_only && !res_quoted.new_daily_key_added);
                rig.daemon.stop();
            }
        },
    );
}

fn verify_ro_405_rest_proxy(
    root: &Path,
    variant: &ResticVariant,
    work: &Path,
    src: &Path,
    daily_pw: &str,
    kit_pw: &str,
) {
    let rest_405_data = work.join("rest-405-data");
    seed_repo_with_snapshot_and_kit(
        &variant.bin,
        &rest_405_data.join("repo"),
        src,
        daily_pw,
        kit_pw,
        work,
    );
    let server = RestServerGuard::start_no_auth(&rest_405_data);
    let proxy_405 = ReadOnlyRestProxy::start_with_status(server.port, "405 Method Not Allowed");
    let dest_405 = Destination::new(
        "Rest405RO",
        DestinationKind::Rest {
            url: proxy_405.repo_url("repo"),
            username: None,
        },
    )
    .expect("rest 405 dest");

    let rig = start_rig(root, variant, "S06B10Edge");
    let client = &rig.daemon.client;
    let none = BackendSecrets::default();

    let t0 = std::time::Instant::now();
    let res_405_daily = client
        .connect_destination(&dest_405, daily_pw, &none, false)
        .expect("405 read-only connect with everyday password");
    assert!(
        t0.elapsed() < Duration::from_secs(10),
        "405 read-only connect must abort retries promptly"
    );
    assert!(res_405_daily.read_only && !res_405_daily.new_daily_key_added);
    client
        .remove_destination(&res_405_daily.destination_id)
        .expect("remove first 405 dest");

    let t1 = std::time::Instant::now();
    let res_405_kit = client
        .connect_destination(&dest_405, kit_pw, &none, true)
        .expect("405 read-only connect with recovery passphrase");
    assert!(
        t1.elapsed() < Duration::from_secs(10),
        "405 key add must abort retries promptly"
    );
    assert!(res_405_kit.read_only && !res_405_kit.new_daily_key_added);
    rig.daemon.stop();
}

fn assert_read_only_write_methods_refused(
    client: &KesticClient,
    ro_id: &DestinationId,
    ro_backup_id: &BackupId,
    writable_backup_id: &str,
    src: &Path,
) {
    // 1. AddBackup -> ReadOnlyDestination
    let new_backup =
        Backup::new("NewOnRO", Source::folder(src.to_path_buf()), ro_id.clone()).expect("b");
    assert_dbus_error_name(
        &client.add_backup(&new_backup).expect_err("AddBackup"),
        READ_ONLY_ERR,
    );
    // 2. ReassignBackup -> ReadOnlyDestination
    assert_dbus_error_name(
        &client
            .reassign_backup(writable_backup_id, ro_id.as_str())
            .expect_err("ReassignBackup"),
        READ_ONLY_ERR,
    );
    // 3. StartBackup & StartBackupOverride -> ReadOnlyDestination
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
    // 4. RunDestinationMaintenance -> ReadOnlyDestination
    assert_dbus_error_name(
        &client
            .run_destination_maintenance(ro_id.as_str())
            .expect_err("RunDestinationMaintenance"),
        READ_ONLY_ERR,
    );
    // 5. ActivateRecoveryKit -> ReadOnlyDestination
    let fresh_kit = new_kit_passphrase().expect("fresh kit");
    assert_dbus_error_name(
        &client
            .activate_recovery_kit(ro_id.as_str(), &fresh_kit, true, "")
            .expect_err("ActivateRecoveryKit"),
        READ_ONLY_ERR,
    );
    // 6. RemoveKey -> ReadOnlyDestination
    assert_dbus_error_name(
        &client
            .remove_key(ro_id.as_str(), &"a".repeat(64))
            .expect_err("RemoveKey"),
        READ_ONLY_ERR,
    );
    // 7. AdoptBackups -> ReadOnlyDestination
    let adopt_err = client
        .adopt_backups(ro_id.as_str(), &["aaaa2222"])
        .expect_err("AdoptBackups");
    assert!(
        matches!(adopt_err, KesticDbusError::ReadOnlyDestination(_)),
        "expected ReadOnlyDestination, got {:?}",
        adopt_err.code()
    );
    // 8. RemoveOldDailyKey -> ReadOnlyDestination
    assert_dbus_error_name(
        &client
            .remove_old_daily_key(ro_id.as_str(), &"b".repeat(64), "tok")
            .expect_err("RemoveOldDailyKey"),
        READ_ONLY_ERR,
    );
    // 9. UnlockDestination -> ReadOnlyDestination
    assert_dbus_error_name(
        &client
            .unlock_destination(ro_id.as_str())
            .expect_err("UnlockDestination"),
        READ_ONLY_ERR,
    );
}

fn assert_read_only_updates_refused(
    client: &KesticClient,
    ro_id: &DestinationId,
    writable_backup: &Backup,
) {
    let mut moved_backup = writable_backup.clone();
    moved_backup.destination_id = ro_id.clone();
    let b_rev = backup_revision(client, writable_backup);
    assert_dbus_error_name(
        &client
            .update_backup(&moved_backup, &b_rev)
            .expect_err("UpdateBackup onto read-only destination"),
        READ_ONLY_ERR,
    );
    let state = client
        .get_state()
        .expect("state after UpdateBackup refusal");
    assert_eq!(
        backup_summary(&state, &writable_backup.id)
            .backup
            .destination_id,
        writable_backup.destination_id,
        "AC-M6-06-10 (c): refused UpdateBackup left backup destination unchanged"
    );
}

/// AC-M6-06-10 (c): enforces `Error.ReadOnlyDestination` on all 8 write D-Bus methods +
/// `StartBackupOverride`, skips read-only destinations cleanly in `StartAllBackups` and in
/// scheduler / metadata planning, and still allows `ListDestinationSnapshots`, `UpdateDestination`,
/// and `RemoveDestination`.
#[test]
fn ac_m6_06_10_read_only_enforcement_and_start_all_skip() {
    common::run_isolated_test(
        "ac_m6_06_10_read_only_enforcement_and_start_all_skip",
        "KESTIC_M6_06_10_ENFORCE_INNER",
        |root| {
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

            // Seed a pre-existing backup pointing at the read-only destination with an hourly
            // schedule and PendingKeyRemoval to also verify StartBackup, StartBackupOverride,
            // StartAllBackups, RemoveKey, scheduler, and meta writes skip/refuse it cleanly.
            let mut cfg = load_config(&config_path).expect("load cfg");
            let mut ro_backup =
                Backup::new("ReadOnlyBackup", Source::folder(src.clone()), ro_id.clone())
                    .expect("ro backup");
            ro_backup.schedule = Schedule::Daily {
                time: TimeOfDay::new(0, 0).expect("valid time"),
            };
            let ro_backup_id = ro_backup.id.clone();
            cfg.backups.push(ro_backup);
            let ro_dest_mut = cfg
                .destinations
                .iter_mut()
                .find(|d| d.id == ro_id)
                .expect("ro dest");
            ro_dest_mut.set_pending_kit_removal(PendingKeyRemoval {
                key_id: KeyId::parse("a".repeat(64)).expect("key id"),
                owner: KeyOwner::new("u", "h").expect("owner"),
                created: "2026-12-01T00:00:00Z".to_string(),
            });
            save_config(&config_path, &cfg).expect("save cfg");

            let sub = variant.sub("S06B10E");
            let bus_name = "net.daester.Kestic.S06B10E_sched";
            let mut opts = M3DaemonOpts::new(
                &sub,
                bus_name,
                &rig.wrapper.path,
                std::sync::Arc::new(common::m3::TickClock::new(START)),
            );
            opts.enable_monitors = false;
            opts.enable_scheduler = true;
            let daemon = spawn_m3_daemon(root, opts);
            let client = &daemon.client;
            let starts_before = rig.wrapper.started_repo_count();
            assert_read_only_write_methods_refused(
                client,
                &ro_id,
                &ro_backup_id,
                &writable_fx.backup_id_str,
                &src,
            );
            assert_read_only_updates_refused(client, &ro_id, &writable_fx.backup);

            assert_eq!(
                rig.wrapper.started_repo_count(),
                starts_before,
                "AC-M6-06-10 (c): none of the refused write calls started restic"
            );

            // StartAllBackups skips the read-only destination cleanly while running writable backups.
            let all = client.start_all_backups().expect("StartAllBackups");
            assert_eq!(all.started_run_ids.len(), 1, "writable backup started");
            assert!(
                all.queued_backup_ids.is_empty(),
                "read-only backup not queued"
            );
            assert!(
                !all.skipped
                    .iter()
                    .any(|s| s.backup_id == ro_backup_id.as_str()),
                "AC-M6-06-10 (c): read-only destination skipped cleanly without error entry"
            );
            let state = wait_for_state(client, TIMEOUT, "writable backup finished", |s| {
                backup_summary(s, &writable_fx.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() != RunStatus::Running)
            });
            assert!(
                backup_summary(&state, &ro_backup_id).last_run.is_none(),
                "no error/warning run recorded for read-only backup"
            );
            assert!(
                !state
                    .recent_runs
                    .iter()
                    .any(|r| r.destination_id() == &ro_id),
                "scheduler & meta writes did not start runs for read-only destination"
            );

            // Read & config-only operations still work on read-only destinations.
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
                .expect("UpdateDestination rename/probe on read-only succeeds");
            assert_eq!(upd.outcome, DestinationUpdateOutcome::Saved);
            client
                .remove_backup(ro_backup_id.as_str())
                .expect("remove backup");
            client
                .remove_destination(ro_id.as_str())
                .expect("remove read-only destination");
            daemon.stop();
        },
    );
}

fn check_writable_edge_whitespace_connect(
    root: &Path,
    variant: &ResticVariant,
    sub: &str,
    work: &Path,
) {
    let src = small_tree(work);
    let repo = work.join("repo-w");
    let edge_pw = format!("  {}  ", strong_password());
    copy_template_repo_with_passwords(&variant.bin, &repo, &edge_pw, None);
    let repo_s = repo.to_string_lossy().into_owned();
    let src_s = src.to_string_lossy().into_owned();
    assert!(
        restic_env(
            &variant.bin,
            &repo_s,
            &edge_pw,
            &[
                "backup",
                "--host",
                "old-host",
                "--tag",
                "kestic:bbbb3333",
                &src_s
            ],
            work,
        )
        .status
        .success()
    );

    let spy = EnvSpyWrapper::create(&work.join("spy-w"), &variant.bin);
    let daemon = start_spy_daemon(root, variant, sub, &spy.path);
    let client = &daemon.client;
    let config_path = &daemon.config_path;
    let none = BackendSecrets::default();
    let dest = local_dest("WritableWS", &repo);

    // TestDestinationConnection("connect") succeeds via RESTIC_PASSWORD fallback and stores nothing.
    let probe = client
        .test_destination_connection(&dest, "connect", &edge_pw, &none)
        .expect("TestDestinationConnection connect");
    assert!(
        probe.ok,
        "TestDestinationConnection succeeds on edge-whitespace password"
    );

    let res = client
        .connect_destination(&dest, &edge_pw, &none, false)
        .expect("ConnectDestination writable edge-whitespace");
    let calls = spy.calls();
    let first_no = calls
        .iter()
        .position(|c| c.starts_with("ENV_PASS=no"))
        .expect("RESTIC_PASSWORD_COMMAND attempt ran first");
    let first_yes = calls
        .iter()
        .position(|c| c.starts_with("ENV_PASS=yes"))
        .expect("RESTIC_PASSWORD fallback ran after Exit 12");
    assert!(
        first_no < first_yes,
        "AC-M6-06-11 (a): RESTIC_PASSWORD_COMMAND attempt preceded RESTIC_PASSWORD fallback: {calls:?}"
    );
    assert!(
        res.new_daily_key_added && !res.read_only && !res.password_via_env,
        "AC-M6-06-11 (a): writable connect added new rule-conforming key and cleared flags"
    );
    let stored = stored_repo_password(&res.destination_id).expect("stored pw");
    assert!(
        is_acceptable_password(&stored) && stored != edge_pw,
        "AC-M6-06-11 (a, b): only the new rule-conforming password is stored, never the entered one"
    );
    assert_no_secret(
        &fs::read_to_string(config_path).expect("cfg"),
        &edge_pw,
        "config",
    );
    assert_no_secret(
        &spy.cmdlines(),
        &edge_pw,
        "AC-M6-06-11 (e) /proc/<pid>/cmdline",
    );

    check_writable_edge_whitespace_recovery(client, variant, work, &src, &spy);
    daemon.stop();
}

fn check_writable_bom_connect(client: &KesticClient, variant: &ResticVariant, work: &Path) {
    // 1. Repos created via `RESTIC_PASSWORD` with leading `\u{feff}` BOM or BOM-only password
    // connect on the first `RESTIC_PASSWORD_COMMAND` path (matching restic's own runtime behavior
    // without `--password-file` stripping) and keep working for subsequent commands.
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
            .expect("connect with leading UTF-8 BOM via RESTIC_PASSWORD_COMMAND");
        assert!(!res.read_only && !res.password_via_env);
        let state = client.get_state().expect("get state");
        let saved = dest_summary(
            &state,
            &DestinationId::parse(&res.destination_id).expect("id"),
        )
        .destination
        .clone();
        client
            .list_destination_snapshots(&res.destination_id)
            .expect("list snapshots works after BOM connect");
        assert!(
            client
                .test_destination_connection(&saved, "probe", "", &BackendSecrets::default())
                .expect("probe")
                .ok,
            "TestDestinationConnection(probe) works after BOM connect"
        );
    }

    // 2. Repo initialized via `--password-file` containing `\u{feff}<pw>`: restic stripped the BOM
    // at init, so entering `\u{feff}<pw>` must NOT silently connect into a broken WrongPassword
    // state; it must fail WrongPassword while `<pw>` succeeds.
    let stripped_repo = work.join("repo-bom-pf-stripped");
    fs::create_dir_all(&stripped_repo).expect("mkdir stripped repo");
    let plain_pw = strong_password();
    let bom_padded = format!("\u{feff}{plain_pw}");
    let pf_path = work.join("bom-init.pw");
    fs::write(&pf_path, &bom_padded).expect("write bom file");
    fs::set_permissions(&pf_path, fs::Permissions::from_mode(0o600)).expect("chmod");
    let init_pf = Command::new(&variant.bin)
        .args([
            "-r",
            &stripped_repo.to_string_lossy(),
            "init",
            "--password-file",
        ])
        .arg(&pf_path)
        .env("RESTIC_CACHE_DIR", work.join("cache-pf"))
        .status()
        .expect("spawn init --password-file");
    let _ = fs::remove_file(&pf_path);
    assert!(init_pf.success());

    let wrong_err = client
        .connect_destination(
            &local_dest("BomStripped", &stripped_repo),
            &bom_padded,
            &BackendSecrets::default(),
            false,
        )
        .expect_err("BOM-padded password must not match --password-file stripped key");
    assert_dbus_error_name(&wrong_err, "net.daester.Kestic.Error.WrongPassword");
    let ok_res = client
        .connect_destination(
            &local_dest("BomStrippedOk", &stripped_repo),
            &plain_pw,
            &BackendSecrets::default(),
            false,
        )
        .expect("stripped key connects cleanly");
    assert!(!ok_res.read_only && !ok_res.password_via_env);

    // 3. Pure-whitespace passwords (`" "` and `"   "`, where `RESTIC_PASSWORD_COMMAND` exits 1
    // "empty password is not allowed" and single `" "` must not disrupt redaction before retry)
    // fall back to `RESTIC_PASSWORD` and rotate to a clean everyday password.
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
            .expect("connect pure-whitespace password via RESTIC_PASSWORD fallback");
        assert!(ws_res.new_daily_key_added && !ws_res.password_via_env && !ws_res.read_only);
        let ws_stored = stored_repo_password(&ws_res.destination_id).expect("stored pw");
        assert!(is_acceptable_password(&ws_stored));
    }
}

fn check_writable_edge_whitespace_recovery(
    client: &KesticClient,
    variant: &ResticVariant,
    work: &Path,
    src: &Path,
    spy: &EnvSpyWrapper,
) {
    // Verify recovery passphrase with edge whitespace + RemoveOldDailyKey also works.
    let rec_edge_pw = format!("\t{} ", strong_password());
    let rec_repo = work.join("repo-rec-ws");
    let normal_old_daily = strong_password();
    let tpl = copy_template_repo_with_passwords(
        &variant.bin,
        &rec_repo,
        &normal_old_daily,
        Some(&rec_edge_pw),
    );
    let rec_repo_s = rec_repo.to_string_lossy().into_owned();
    let old_daily_id = KeyId::parse(&tpl.daily_key_id).expect("old daily key id");
    let rec_id = KeyId::parse(tpl.kit_key_id.as_deref().expect("kit key id")).expect("rec key id");
    assert!(
        restic_env(
            &variant.bin,
            &rec_repo_s,
            &normal_old_daily,
            &[
                "backup",
                "--host",
                "other-host",
                "--tag",
                "kestic:aaaa2222",
                &src.to_string_lossy()
            ],
            work,
        )
        .status
        .success()
    );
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
    let payload = serde_json::to_vec(&meta_doc).expect("meta json");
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
        .write_all(&payload)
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
    let token = res_rec.removal_token.expect("removal token");
    let old_dto = res_rec.old_daily_key.expect("old daily key");
    client
        .remove_old_daily_key(&res_rec.destination_id, &old_dto.id, &token)
        .expect("RemoveOldDailyKey works when recovery passphrase has edge whitespace");
    assert_no_secret(
        &spy.cmdlines(),
        &rec_edge_pw,
        "AC-M6-06-11 (e) recovery /proc/cmdline",
    );
}

fn check_readonly_edge_whitespace_connect(
    root: &Path,
    variant: &ResticVariant,
    sub: &str,
    work: &Path,
) {
    let src = small_tree(work);
    let expected = fs::read(src.join("a.txt")).expect("read a.txt");
    let edge_pw = format!(" {} ", strong_password());
    let repo = work.join("repo-ro-ws");
    copy_template_repo_with_passwords(&variant.bin, &repo, &edge_pw, None);
    let repo_s = repo.to_string_lossy().into_owned();
    let src_s = src.to_string_lossy().into_owned();
    assert!(
        restic_env(&variant.bin, &repo_s, &edge_pw, &["backup", &src_s], work)
            .status
            .success()
    );
    chmod_recursive_readonly(&repo);
    let _ro_guard = ReadOnlyGuard(repo.clone());

    let spy = EnvSpyWrapper::create(&work.join("spy-ro"), &variant.bin);
    let daemon = start_spy_daemon(root, variant, sub, &spy.path);
    let client = &daemon.client;
    let dest = local_dest("ReadOnlyWS", &repo);
    let res = client
        .connect_destination(&dest, &edge_pw, &BackendSecrets::default(), false)
        .expect("connect read-only edge-whitespace");
    assert!(res.read_only && res.password_via_env && !res.new_daily_key_added);
    assert_eq!(
        stored_repo_password(&res.destination_id).as_deref(),
        Some(edge_pw.as_str()),
        "AC-M6-06-11 (c): entered edge-whitespace password kept in Secret Service"
    );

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
    assert_eq!(wait_run(client, &run_id), RunStatus::Ok);
    assert_eq!(fs::read(restore_dir.join("a.txt")).expect("read"), expected);
    let detail = client.get_run_detail(&run_id).expect("run detail");
    assert!(
        detail.run.commands()[0]
            .env_keys
            .iter()
            .any(|k| k == "RESTIC_PASSWORD"),
        "AC-M6-06-11 (c): restore command used RESTIC_PASSWORD"
    );
    assert!(
        !detail.run.commands()[0]
            .env_keys
            .iter()
            .any(|k| k == "RESTIC_PASSWORD_COMMAND"),
        "AC-M6-06-11 (c): restore command did not use RESTIC_PASSWORD_COMMAND"
    );

    // Show Command and shell_environment work in real sh even when RESTIC_PASSWORD_COMMAND is pre-set.
    let state = client.get_state().expect("state");
    let saved_dest = dest_summary(
        &state,
        &DestinationId::parse(&res.destination_id).expect("id"),
    )
    .destination
    .clone();
    let probe_saved = client
        .test_destination_connection(&saved_dest, "probe", "", &BackendSecrets::default())
        .expect("probe saved read_only + password_via_env");
    assert!(
        probe_saved.ok,
        "TestDestinationConnection(probe) succeeds on read_only + password_via_env destination"
    );
    let resolved = check_binary_version(&variant.bin).expect("resolved restic");
    let ctx = CommandContext {
        destination: &saved_dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: Path::new("kestic"),
        state_dir: work,
    };
    let shown = show_command(CommandKind::Snapshots, &ctx).expect("show command");
    let expected_assign = format!(
        "RESTIC_PASSWORD=\"$(kestic secret get {})\"",
        res.destination_id
    );
    assert!(shown.contains(&expected_assign), "Show Command: {shown}");

    fs::create_dir_all(work.join("bin")).expect("mkdir bin");
    let kestic_stub = work.join("bin/kestic");
    let pw_file = work.join("stub-secret");
    fs::write(&pw_file, &edge_pw).expect("write stub pw");
    write_executable(
        &kestic_stub,
        &format!(
            "#!/bin/sh\n[ \"$1\" = secret ] && [ \"$2\" = get ] && exec cat {}\nexit 1\n",
            quote_shell(&pw_file.to_string_lossy())
        ),
    );
    let sh_env = shell_environment(&saved_dest, "Paste into a new terminal.");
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
    assert!(
        sh_out.status.success(),
        "AC-M6-06-11 (c): shell_environment opens read-only edge-whitespace repo: {}",
        String::from_utf8_lossy(&sh_out.stderr)
    );
    assert_no_secret(
        &spy.cmdlines(),
        &edge_pw,
        "AC-M6-06-11 (e) /proc/<pid>/cmdline",
    );
    daemon.stop();
}

/// AC-M6-06-11 (a, b, e): edge-whitespace everyday password and edge-whitespace recovery
/// passphrase connect via single `RESTIC_PASSWORD` fallback on writable repos, replace with a new
/// rule-conforming everyday key, store only the new key, and never leak the password into
/// `/proc/<pid>/cmdline` (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_edge_whitespace_connect_writable_dual_restic() {
    common::run_isolated_test(
        "ac_m6_06_11_edge_whitespace_connect_writable_dual_restic",
        "KESTIC_M6_06_11_WRITABLE_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let w1 = root.join(format!("w-{}", variant.label));
                check_writable_edge_whitespace_connect(root, &variant, "S06B11W", &w1);
            }
        },
    );
}

/// AC-M6-06-11 (a, b): UTF-8 BOM (`\u{feff}`), `--password-file` BOM-stripped repos, and
/// pure-whitespace passwords (`" "`, `"   "`) connect and rotate cleanly without leaking secrets
/// (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_bom_and_pure_whitespace_connect() {
    common::run_isolated_test(
        "ac_m6_06_11_bom_and_pure_whitespace_connect",
        "KESTIC_M6_06_11_BOM_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let work = root.join(format!("bom-{}", variant.label));
                let spy = EnvSpyWrapper::create(&work.join("spy-bom"), &variant.bin);
                let daemon = start_spy_daemon(root, &variant, "S06B11B", &spy.path);
                check_writable_bom_connect(&daemon.client, &variant, &work);
                daemon.stop();
            }
        },
    );
}

/// AC-M6-06-11 (c, e): edge-whitespace password on a read-only repository keeps the entered
/// password (`password_via_env = true`), restores via `RESTIC_PASSWORD`, renders
/// `RESTIC_PASSWORD="$(kestic secret get <id>)"` in Show Command and `shell_environment`, and
/// never leaks into `/proc/<pid>/cmdline` (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_edge_whitespace_connect_read_only_dual_restic() {
    common::run_isolated_test(
        "ac_m6_06_11_edge_whitespace_connect_read_only_dual_restic",
        "KESTIC_M6_06_11_READONLY_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let w2 = root.join(format!("ro-{}", variant.label));
                check_readonly_edge_whitespace_connect(root, &variant, "S06B11R", &w2);
            }
        },
    );
}

/// AC-M6-06-11 (d): a repository created earlier by Kestic with an edge-whitespace password
/// (trimmed by restic at creation) connects on the first path without `RESTIC_PASSWORD` fallback
/// and without adding a new key (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_11_d_kestic_created_trimmed_password_connects_without_fallback() {
    common::run_isolated_test(
        "ac_m6_06_11_d_kestic_created_trimmed_password_connects_without_fallback",
        "KESTIC_M6_06_11D_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M6-06-11"))
            {
                let work = root.join(format!("work-d-{}", variant.label));
                let repo = work.join("repo");
                let core_pw = strong_password();
                let padded_pw = format!(" {core_pw} ");
                // Simulate an older Kestic `init` where `--password-file` trimmed the edge spaces.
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

                assert!(!res.new_daily_key_added, "AC-M6-06-11 (d): no key added");
                assert!(
                    !res.password_via_env,
                    "AC-M6-06-11 (d): password_via_env is false"
                );
                assert!(!res.read_only, "AC-M6-06-11 (d): read_only is false");
                assert!(
                    !spy.calls().iter().any(|c| c.starts_with("ENV_PASS=yes")),
                    "AC-M6-06-11 (d): RESTIC_PASSWORD fallback was never used: {:?}",
                    spy.calls()
                );
                let keys_after = repo_keys_env(&variant.bin, &repo_s, &core_pw, &work);
                assert_eq!(keys_after.entries().len(), keys_before.entries().len());
                daemon.stop();
            }
        },
    );
}
