// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Real-restic integration tests for exit codes, stale locks, maintenance locking/cancellation,
//! provoked backend errors, and real `prune` table parsing.

use crate::common;
use common::{ResticRig, VersionDependent, execute_backup, latest_restic, restic_binaries_all};

use kestic_core::backup::{
    BackupRunError, build_backup_command_spec, build_forget_ids_command_spec,
    build_forget_plan_command_spec, execute_retention,
};
use kestic_core::clock::FakeClock;
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationError, probe_repository};
use kestic_core::maintenance::{
    PRUNE_JSON_MIN_VERSION, PruneTableRowKind, RepoLockInfo, build_check_command_spec,
    build_prune_command_spec, classify_locks, detect_stale_locks, detect_stale_locks_with,
    execute_check, execute_prune, execute_prune_dry_run, execute_unlock, execute_unlock_with,
    parse_prune_table,
};
use kestic_core::model::{
    Backup, Destination, DestinationKind, KeepCount, RetentionPolicy, RunStatus, Source,
};
use kestic_core::provider::check_binary_version;
use kestic_core::restic::{
    RecoveryAction, ResticCommandSpec, ResticFailureKind, ResticRuntime, ResticStreamEvent,
    Transport, classify_exit_for, run_restic,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::strong_password;
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::tools::{
    RestServerGuard, find_lock_file, free_loopback_port, rest_server_binary, wait_listening,
};
use kestic_test_support::wait::{poll_within, try_poll_every};
use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use tempfile::TempDir;
use time::macros::datetime;

// ---------------------------------------------------------------------------
// M1-S03 / M1-S15: Real-restic exit codes and stderr JSON
// ---------------------------------------------------------------------------

#[test]
fn deleted_64hex_snapshot_classifies_as_snapshot_missing_across_restic_versions() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("repo");
        let src_dir = dir.path().join("src");
        let restore_dir = dir.path().join("restore");
        fs::create_dir_all(&src_dir).expect("src");
        fs::create_dir_all(&restore_dir).expect("restore");
        fs::write(src_dir.join("file.txt"), b"hello").expect("write");

        let repo = kestic_test_support::repo_template::copy_template_repo(&restic_bin, &repo_dir);
        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
        let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
        let password_file = dir.path().join("repo-password");
        fs::write(&password_file, format!("{}\n", repo.password)).expect("write password");
        let pw_cmd = format!(
            "cat {}",
            shlex::try_quote(&password_file.to_string_lossy()).expect("quote path")
        );

        let make_spec = |args: Vec<String>| {
            let mut spec = ResticCommandSpec::for_destination(&restic_bin, "kestic", &dest, args)
                .with_cache_dir(Some(&cache_dir));
            spec.low_priority = false;
            spec.password_command_override = Some(pw_cmd.clone());
            spec
        };

        let mut snap_id = None;
        let backup_res = run_restic(
            &make_spec(vec![
                "backup".into(),
                "--json".into(),
                src_dir.display().to_string(),
            ]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |ev| {
                if let ResticStreamEvent::Summary(s) = ev {
                    snap_id = s.snapshot_id.clone();
                }
            },
        )
        .expect("backup");
        assert_eq!(backup_res.exit_code, 0, "[{label}] backup failed");
        let id = snap_id.expect("snapshot id");
        assert!(id.is_full(), "[{label}] expected 64-hex snapshot id");

        let forget_res = run_restic(
            &make_spec(vec!["forget".into(), "--prune".into(), id.to_string()]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("forget");
        assert_eq!(forget_res.exit_code, 0, "[{label}] forget failed");

        let ls_res = run_restic(
            &make_spec(vec![
                "ls".into(),
                "--no-lock".into(),
                "--json".into(),
                id.to_string(),
            ]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("ls");
        assert_eq!(ls_res.exit_code, 1, "[{label}] ls on deleted snapshot");
        assert_eq!(
            ls_res.presentation.kind,
            ResticFailureKind::SnapshotMissing,
            "[{label}] ls detail: {:?}",
            ls_res.presentation.raw_detail
        );
        assert_eq!(
            ls_res.presentation.kind.error_kind(),
            kestic_i18n::codes::ErrorKind::SnapshotMissing
        );

        let restore_res = run_restic(
            &make_spec(vec![
                "restore".into(),
                "--dry-run".into(),
                "--no-lock".into(),
                "--json".into(),
                "--target".into(),
                restore_dir.display().to_string(),
                id.to_string(),
            ]),
            &dest,
            None,
            &clock,
            None,
            &[],
            |_| {},
        )
        .expect("restore");
        assert_eq!(
            restore_res.exit_code, 1,
            "[{label}] restore --dry-run on deleted snapshot"
        );
        assert_eq!(
            restore_res.presentation.kind,
            ResticFailureKind::SnapshotMissing,
            "[{label}] restore detail: {:?}",
            restore_res.presentation.raw_detail
        );
    }
}

#[test]
fn ac_m1_15_3_exit_error_json_from_real_restic_stderr_is_captured() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let missing_repo = dir.path().join("nonexistent-repo");
        let dest = Destination::new("Missing", DestinationKind::Local { path: missing_repo })
            .expect("dest");

        let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
        let mut spec = ResticCommandSpec::for_destination(
            &restic_bin,
            "kestic",
            &dest,
            vec!["snapshots".to_string()],
        )
        .with_cache_dir(Some(&cache_dir));
        spec.low_priority = false;
        let password_file = dir.path().join("repo-password");
        fs::write(&password_file, format!("{}\n", strong_password())).expect("write password");
        spec.password_command_override = Some(format!(
            "cat {}",
            shlex::try_quote(&password_file.to_string_lossy()).expect("quote path")
        ));

        let res = run_restic(&spec, &dest, None, &clock, None, &[], |_| {})
            .unwrap_or_else(|e| panic!("{label}: runner failed: {e}"));

        assert_eq!(
            res.exit_code, 10,
            "{label} expected exit 10 on missing repo"
        );
        assert_eq!(res.presentation.kind, ResticFailureKind::RepositoryMissing);
        let detail = res
            .presentation
            .raw_detail
            .as_deref()
            .expect("exit_error message captured");
        assert!(
            detail.contains("does not exist"),
            "{label} unexpected exit_error detail: {detail}"
        );
    }
}

// ---------------------------------------------------------------------------
// M1-S10: Stale exclusive lock
// ---------------------------------------------------------------------------

#[test]
fn ac_m1_10_4_stale_exclusive_lock_blocks_backup_with_exit_11() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");

        // Create 24 MB of incompressible data so `restic check --read-data` holds its exclusive
        // lock long enough to be observed and SIGKILLed deterministically.
        let mut chunk = vec![0u8; 1024 * 1024];
        for (idx, b) in chunk.iter_mut().enumerate() {
            *b = (idx.wrapping_mul(31) ^ (idx >> 5)).to_le_bytes()[0];
        }
        for i in 0u8..24 {
            chunk[0] = i;
            fs::write(src_dir.join(format!("blob_{i:02}.bin")), &chunk).expect("write blob");
        }

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);

        let backup =
            Backup::new("Stale Lock Test", Source::folder(&src_dir), dest.id.clone()).expect("bk");

        // Initial backup populates packs so `check --read-data` does real work under exclusive lock.
        let init_bk = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .unwrap_or_else(|e| panic!("{label}: initial backup failed: {e}"));
        assert_eq!(init_bk.exit_code, 0, "{label}");

        // Spawn `restic check --read-data` (acquires an exclusive lock) and SIGKILL it once
        // the lock file is written, leaving a genuine encrypted stale exclusive lock.
        let mut check_child = KillOnDrop::spawn(
            Command::new(&rig.resolved.binary)
                .args(["-r", &repo_dir.to_string_lossy(), "check", "--read-data"])
                .env("RESTIC_PASSWORD", &repo_pw)
                .env("RESTIC_CACHE_DIR", &cache_dir)
                .env("RESTIC_HOST", "stale-other-host")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            "restic check --read-data",
        );

        let locks_dir = repo_dir.join("locks");
        let lock_file = try_poll_every(Duration::from_secs(10), Duration::from_millis(2), || {
            if let Some(found) = find_lock_file(&locks_dir) {
                return Some(found);
            }
            if let Some(status) = check_child.try_wait().expect("try_wait") {
                panic!(
                    "{label}: restic check exited prematurely with {status} before lock was observed"
                );
            }
            None
        })
        .unwrap_or_else(|| {
            panic!(
                "{label}: timed out waiting for exclusive lock file in {}",
                locks_dir.display()
            )
        });

        // Brief pause to ensure the lock file write is flushed, then SIGKILL.
        thread::sleep(Duration::from_millis(10));
        check_child.kill().expect("SIGKILL restic check");
        let _ = check_child.wait();
        assert!(
            lock_file.exists(),
            "{label}: stale exclusive lock file must remain after SIGKILL"
        );

        // AC-M1-10-4: Subsequent backup must fail with exit 11 + RepositoryLocked + UnlockRepository.
        let blocked_res = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .unwrap_or_else(|e| panic!("{label}: blocked backup execution failed: {e}"));

        assert_eq!(
            blocked_res.exit_code, 11,
            "{label}: expected exit code 11 on stale exclusive lock, got {} (logs: {:?})",
            blocked_res.exit_code, blocked_res.log_lines
        );
        assert_eq!(
            blocked_res.presentation.kind,
            ResticFailureKind::RepositoryLocked,
            "{label}"
        );
        assert_eq!(
            blocked_res.presentation.action,
            Some(RecoveryAction::UnlockRepository),
            "{label}"
        );

        // Unlock via `ResticCommandSpec::unlock`.
        let unlock_spec = ResticCommandSpec::unlock(&rig.resolved.binary, &rig.helper, &dest)
            .with_cache_dir(Some(&cache_dir));
        let unlock_res = run_restic(
            &unlock_spec,
            &dest,
            Some(&rig.store),
            &rig.clock,
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: unlock runner failed: {e}"));
        assert_eq!(
            unlock_res.exit_code, 0,
            "{label}: restic unlock failed: {:?}",
            unlock_res.log_lines
        );

        // Subsequent backup succeeds cleanly.
        let recovered_res = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .unwrap_or_else(|e| panic!("{label}: post-unlock backup failed: {e}"));
        assert_eq!(recovered_res.exit_code, 0, "{label}");
        assert_eq!(recovered_res.presentation.status, RunStatus::Ok, "{label}");
    }
}

// ---------------------------------------------------------------------------
// M3-S04 / S05 / S06: Maintenance, lock refusal, SIGTERM/SIGKILL
// ---------------------------------------------------------------------------

fn populate_incompressible_blobs(dir: &Path, count_mb: usize) {
    let mut chunk = vec![0u8; 1024 * 1024];
    for (idx, b) in chunk.iter_mut().enumerate() {
        *b = (idx.wrapping_mul(31) ^ (idx >> 5)).to_le_bytes()[0];
    }
    for i in 0..count_mb {
        chunk[0] = i.to_le_bytes()[0];
        fs::write(dir.join(format!("blob_{i:02}.bin")), &chunk).expect("write blob");
    }
}

#[test]
fn ac_m3_04_9_no_command_spec_contains_retry_lock() {
    let dir = TempDir::new().expect("tempdir");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let backup = Backup::new(
        "Docs",
        Source::folder(dir.path().join("src")),
        dest.id.clone(),
    )
    .expect("backup");
    let (_, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("bin");
    let resolved = check_binary_version(&restic_bin).expect("resolved");
    let helper = Path::new("/usr/bin/kestic");
    let state_dir = dir.path().join("state");

    let specs = vec![
        build_backup_command_spec(&backup, &dest, &state_dir, &resolved, helper).expect("bk spec"),
        build_forget_plan_command_spec(&backup, &dest, &resolved, helper).expect("forget plan"),
        build_forget_ids_command_spec(&dest, &["a".repeat(64)], &resolved, helper)
            .expect("forget ids"),
        build_prune_command_spec(&dest, false, false, &resolved, helper),
        build_prune_command_spec(&dest, true, true, &resolved, helper),
        build_check_command_spec(&dest, &resolved, helper),
        ResticCommandSpec::unlock(&resolved.binary, helper, &dest),
    ];

    for spec in specs {
        let argv = spec.restic_argv();
        assert!(
            !argv.iter().any(|a| a.contains("--retry-lock")),
            "unexpected --retry-lock in argv: {argv:?}"
        );
    }
}

#[test]
fn ac_m3_05_6_check_runs_without_read_data_and_succeeds() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("hello.txt"), b"hello check").expect("write");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-06 12:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, _repo_pw) = rig.local_repo("Local", &repo_dir);
        let backup = Backup::new("Check", Source::folder(&src_dir), dest.id.clone()).expect("bk");
        let bk_res = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .expect("backup");
        assert_eq!(bk_res.exit_code, 0, "{label}");

        let spec = build_check_command_spec(&dest, &rig.resolved, &rig.helper);
        assert!(
            !spec.restic_argv().iter().any(|a| a == "--read-data"),
            "{label}: check must not pass --read-data"
        );

        let check_res = execute_check(&dest, &runtime, None, &[]).expect("check");
        assert_eq!(check_res.exit_code, 0, "{label}: check failed");
        assert_eq!(check_res.presentation.status, RunStatus::Ok, "{label}");
    }
}

#[test]
fn ac_m3_05_7_and_05_8_prune_dry_run_uses_no_lock_during_active_backup() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::Prune) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("data.txt"), b"prune preview data").expect("write");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-06 12:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);
        let backup = Backup::new("Prune", Source::folder(&src_dir), dest.id.clone()).expect("bk");
        assert_eq!(
            execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
                .expect("bk")
                .exit_code,
            0
        );

        // Hold a non-exclusive lock via `restic backup --stdin`.
        let mut stdin_child = KillOnDrop::spawn(
            Command::new(&rig.resolved.binary)
                .args([
                    "-r",
                    &repo_dir.to_string_lossy(),
                    "backup",
                    "--stdin",
                    "--stdin-filename",
                    "lock-hold.txt",
                ])
                .env("RESTIC_PASSWORD", &repo_pw)
                .env("RESTIC_CACHE_DIR", &cache_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            "spawn stdin backup",
        );

        let locks_dir = repo_dir.join("locks");
        wait_for_lock_file(&locks_dir, label, "lock never appeared");

        // AC-M3-05-8: prune --dry-run --no-lock succeeds while non-exclusive lock is held.
        let preview = execute_prune_dry_run(&dest, &runtime, None, &[])
            .unwrap_or_else(|e| panic!("{label}: prune dry-run failed under lock: {e}"));
        assert!(
            preview.transparent_command.contains("--dry-run"),
            "{label}: missing --dry-run: {}",
            preview.transparent_command
        );
        assert!(
            preview.transparent_command.contains("--no-lock"),
            "{label}: missing --no-lock: {}",
            preview.transparent_command
        );

        // Finish stdin backup cleanly, then run real prune.
        if let Some(mut stdin) = stdin_child.stdin.take() {
            let _ = stdin.write_all(b"done");
        }
        let status = stdin_child.wait().expect("wait stdin backup");
        assert!(status.success(), "{label}");

        let prune_res = execute_prune(&dest, &runtime, None, &[]).expect("real prune");
        assert_eq!(prune_res.exit_code, 0, "{label}");
    }
}

fn wait_for_lock_file(locks_dir: &Path, label: &str, msg: &str) -> std::path::PathBuf {
    poll_within(Duration::from_secs(10), &format!("{label}: {msg}"), || {
        find_lock_file(locks_dir)
    })
}

fn verify_active_local_lock_refusal(
    label: &str,
    dest: &Destination,
    repo_dir: &Path,
    repo_pw: &str,
    cache_dir: &Path,
    runtime: &ResticRuntime<'_>,
) {
    let locks_dir = repo_dir.join("locks");
    let mut active_child = KillOnDrop::spawn(
        Command::new(&runtime.resolved.binary)
            .args([
                "-r",
                &repo_dir.to_string_lossy(),
                "backup",
                "--stdin",
                "--stdin-filename",
                "active.txt",
            ])
            .env("RESTIC_PASSWORD", repo_pw)
            .env("RESTIC_CACHE_DIR", cache_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        "spawn active backup",
    );
    wait_for_lock_file(&locks_dir, label, "active lock never appeared");

    let active_cls = detect_stale_locks(dest, runtime, &[]).expect("active detect");
    assert!(
        !active_cls.has_stale_local_lock,
        "{label}: live process lock must not be stale"
    );
    assert_eq!(active_cls.active_local_locks.len(), 1, "{label}");
    assert!(
        execute_unlock(dest, runtime, &[]).is_err(),
        "{label}: active local lock unlock must be refused"
    );

    if let Some(mut stdin) = active_child.stdin.take() {
        let _ = stdin.write_all(b"done");
    }
    let _ = active_child.wait();
}

/// AC-M3-06-1: SIGTERM on `restic check --read-data` cleans up its lock, while SIGKILL leaves a
/// stale local lock that blocks backup with Exit 11, is detected as stale, and clears via
/// `execute_unlock` so a subsequent backup succeeds.
#[test]
fn ac_m3_06_1_sigterm_leaves_no_stale_lock_and_sigkill_unlocks() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        populate_incompressible_blobs(&src_dir, 24);

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-06 12:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);
        let backup = Backup::new("Lock", Source::folder(&src_dir), dest.id.clone()).expect("bk");
        assert_eq!(
            execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
                .expect("init bk")
                .exit_code,
            0
        );

        let locks_dir = repo_dir.join("locks");

        // 1. SIGTERM on exclusive `restic check --read-data` cleans up its lock -> no unlock offer.
        let mut sigterm_child = KillOnDrop::spawn(
            Command::new(&rig.resolved.binary)
                .args(["-r", &repo_dir.to_string_lossy(), "check", "--read-data"])
                .env("RESTIC_PASSWORD", &repo_pw)
                .env("RESTIC_CACHE_DIR", &cache_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            "spawn check",
        );
        wait_for_lock_file(&locks_dir, label, "lock never appeared");
        let _ = Command::new("kill")
            .args(["-TERM", &sigterm_child.id().to_string()])
            .status();
        let _ = sigterm_child.wait();
        let after_term = detect_stale_locks(&dest, &runtime, &[]).expect("inspect after term");
        assert!(
            !after_term.has_stale_local_lock,
            "{label}: SIGTERM should leave no stale lock"
        );

        // 2. SIGKILL on exclusive `restic check --read-data` leaves stale local lock.
        let mut sigkill_child = KillOnDrop::spawn(
            Command::new(&rig.resolved.binary)
                .args(["-r", &repo_dir.to_string_lossy(), "check", "--read-data"])
                .env("RESTIC_PASSWORD", &repo_pw)
                .env("RESTIC_CACHE_DIR", &cache_dir)
                .env("RESTIC_HOST", "ignored-by-restic-lock")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            "spawn check for kill",
        );
        wait_for_lock_file(&locks_dir, label, "lock never appeared");
        let _ = sigkill_child.kill();
        let _ = sigkill_child.wait();

        // Backup hits Exit 11.
        let blocked_bk = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .expect("blocked bk");
        assert_eq!(blocked_bk.exit_code, 11, "{label}");

        // Same host + dead PID -> stale lock detected.
        let stale = detect_stale_locks(&dest, &runtime, &[]).expect("detect stale");
        assert!(stale.has_stale_local_lock, "{label}: expected stale lock");

        // Unlock clears the stale lock and backup succeeds.
        let unlock_res = execute_unlock(&dest, &runtime, &[]).expect("unlock");
        assert_eq!(unlock_res.exit_code, 0, "{label}");
        let ok_bk = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .expect("post unlock bk");
        assert_eq!(ok_bk.exit_code, 0, "{label}");
    }
}

/// AC-M3-06-2: active local `restic backup --stdin` lock is not stale and `execute_unlock` refuses.
#[test]
fn ac_m3_06_2_active_local_lock_refuses_unlock() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-06 12:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);
        verify_active_local_lock_refusal(
            label,
            &dest,
            &repo_dir,
            &repo_pw,
            &rig.cache_dir,
            &runtime,
        );
    }
}

/// AC-M3-06-3: foreign-host lock is not offered for unlock and `execute_unlock_with` refuses,
/// leaving the lock file intact.
#[test]
fn ac_m3_06_3_foreign_host_lock_refuses_unlock() {
    // Unit check for foreign hostname (`AC-M3-06-3`).
    let foreign = RepoLockInfo {
        lock_id: "a".repeat(64),
        time: None,
        exclusive: true,
        hostname: "other-laptop".to_string(),
        username: Some("alice".to_string()),
        pid: Some(999_999),
    };
    let cls_unit = classify_locks(&[foreign], "this-laptop", |_| false);
    assert!(!cls_unit.has_stale_local_lock);
    assert_eq!(cls_unit.foreign_host_locks.len(), 1);

    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::ExitCodes) {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-06 12:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);
        let locks_dir = repo_dir.join("locks");

        let mut sigkill_child = KillOnDrop::spawn(
            Command::new(&rig.resolved.binary)
                .args([
                    "-r",
                    &repo_dir.to_string_lossy(),
                    "backup",
                    "--stdin",
                    "--stdin-filename",
                    "foreign.txt",
                ])
                .env("RESTIC_PASSWORD", &repo_pw)
                .env("RESTIC_CACHE_DIR", &rig.cache_dir)
                .env("RESTIC_HOST", "ignored-by-restic-lock")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            "spawn stdin backup for kill",
        );
        wait_for_lock_file(&locks_dir, label, "lock never appeared");
        let _ = sigkill_child.kill();
        let _ = sigkill_child.wait();

        let foreign_check =
            detect_stale_locks_with(&dest, &runtime, "completely-different-host", |_| false, &[])
                .expect("foreign check");
        assert!(
            !foreign_check.has_stale_local_lock,
            "{label}: foreign lock must not offer unlock"
        );
        assert_eq!(foreign_check.foreign_host_locks.len(), 1, "{label}");
        let lock_file_before_refusal =
            find_lock_file(&locks_dir).expect("lock file present before foreign unlock refusal");
        assert!(
            execute_unlock_with(&dest, &runtime, "completely-different-host", |_| false, &[])
                .is_err(),
            "{label}: foreign lock unlock must be refused"
        );
        assert!(
            lock_file_before_refusal.exists(),
            "{label}: foreign lock file must remain untouched"
        );
    }
}

// ---------------------------------------------------------------------------
// M6-S11: Provoked restic and backend failures
// ---------------------------------------------------------------------------

fn german(msgid: &str) -> String {
    translations(&catalog(&workspace_root()))
        .get(msgid)
        .cloned()
        .unwrap_or_else(|| panic!("msgid missing in po/de/kestic.po: {msgid:?}"))
}

fn make_backup(name: &str, dest: &Destination, src: &Path) -> Backup {
    let mut b = Backup::new(name, Source::folder(src), dest.id.clone()).expect("valid backup");
    b.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    b
}

/// AC-M6-11-4 (a), (b): `rest-server --tls` with a self-signed certificate fails both the
/// connection test and a backup run with `CertificateUntrusted`, the trusted-certificate message
/// (no raw x509 string, DE and EN) and no «Open Guide» action in MVP.
#[test]
fn ac_m6_11_4_untrusted_tls_certificate_in_connection_test_and_run() {
    let tmp = TempDir::new().expect("tempdir");
    let cert = tmp.path().join("cert.pem");
    let key = tmp.path().join("key.pem");
    let out = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            &key.to_string_lossy(),
            "-out",
            &cert.to_string_lossy(),
            "-days",
            "1",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName = IP:127.0.0.1",
        ])
        .output()
        .expect("run openssl");
    assert!(out.status.success(), "openssl failed: {out:?}");

    let port = free_loopback_port();
    let data = tmp.path().join("rest-data");
    fs::create_dir_all(&data).expect("mkdir rest-data");
    let addr = format!("127.0.0.1:{port}");
    let mut cmd = Command::new(rest_server_binary());
    cmd.args([
        "--path",
        &data.to_string_lossy(),
        "--listen",
        &addr,
        "--no-auth",
        "--tls",
        "--tls-cert",
        &cert.to_string_lossy(),
        "--tls-key",
        &key.to_string_lossy(),
    ]);
    let mut server = KillOnDrop::spawn(
        cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        "rest-server",
    );
    let _stream = wait_listening(
        Some(&mut server),
        port,
        Duration::from_secs(5),
        "rest-server",
        String::new,
    );

    let rig = ResticRig::new(
        tmp.path(),
        &latest_restic(),
        datetime!(2026-12-01 10:00:00 UTC),
    );
    let dest = Destination::new(
        "TLS",
        DestinationKind::Rest {
            url: format!("https://{addr}"),
            username: None,
        },
    )
    .expect("valid TLS rest dest");
    let pw = strong_password();
    rig.store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&pw),
        )
        .expect("store pw");
    let runtime = rig.runtime();

    let probe_err = probe_repository(&dest, &BackendCredentials::default(), &runtime)
        .expect_err("connection test must fail on untrusted cert");
    assert!(
        matches!(probe_err, DestinationError::UntrustedTls(_)),
        "(a) connection test mapped to CertificateUntrusted, got: {probe_err:?}"
    );

    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "hello").unwrap();
    let state_dir = tmp.path().join("state");
    let backup = make_backup("TLS-Backup", &dest, &src);
    let run_err = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
        .expect_err("backup run must fail on untrusted cert");
    match run_err {
        BackupRunError::Destination(DestinationError::UntrustedTls(_)) => {}
        other => panic!("expected Destination(CertificateUntrusted), got {other:?}"),
    }

    let msg = ErrorKind::CertificateUntrusted.message(None, false);
    assert_eq!(
        msg.english(),
        "The server’s certificate is not trusted. Install the server’s certificate authority in the system.",
        "(a)/(b) EN message"
    );
    assert_eq!(
        german(msg.msgid),
        "Dem Zertifikat des Servers wird nicht vertraut. Installieren Sie die Zertifizierungsstelle des Servers im System.",
        "(a)/(b) DE message"
    );

    let x509_pres = classify_exit_for(
        Transport::Other,
        1,
        Some("Fatal: unable to open repository: x509: certificate signed by unknown authority"),
        Vec::new(),
        "",
    );
    assert_eq!(
        x509_pres.kind,
        ResticFailureKind::CertificateUntrusted,
        "(a) restic x509 stderr classified as CertificateUntrusted"
    );
    assert_eq!(
        x509_pres.action, None,
        "(b) no Open Guide action on CertificateUntrusted"
    );
}

/// `rest-server --append-only` refuses `forget`; Kestic maps that to `ResticFailureKind::AppendOnly`
/// / `ErrorKind::AppendOnly` with its own DE/EN message, while an unreadable file in a folder
/// named `append-only` stays `IncompleteSnapshot`.
#[test]
fn m6_s11_append_only_refuses_forget() {
    let tmp = TempDir::new().expect("tempdir");
    let port = free_loopback_port();
    let data = tmp.path().join("rest-data");
    let restic_bin = latest_restic();
    let repo = copy_template_repo(&restic_bin, &data);
    let addr = format!("127.0.0.1:{port}");
    let mut cmd = Command::new(rest_server_binary());
    cmd.args([
        "--path",
        &data.to_string_lossy(),
        "--listen",
        &addr,
        "--no-auth",
        "--append-only",
    ]);
    let mut server = KillOnDrop::spawn(
        cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        "rest-server",
    );
    let _stream = wait_listening(
        Some(&mut server),
        port,
        Duration::from_secs(5),
        "rest-server",
        String::new,
    );

    let rig = ResticRig::new(tmp.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
    let dest = Destination::new(
        "AppendOnly",
        DestinationKind::Rest {
            url: format!("http://{addr}"),
            username: None,
        },
    )
    .expect("valid rest dest");
    rig.store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&repo.password),
        )
        .expect("store pw");
    let runtime = rig.runtime();

    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("f.txt"), "one").unwrap();
    let state_dir = tmp.path().join("state");
    let backup = make_backup("AppendOnly", &dest, &src);
    let r1 =
        execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {}).expect("backup 1");
    assert_eq!(r1.exit_code, 0);

    fs::write(src.join("f.txt"), "two").unwrap();
    let r2 =
        execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {}).expect("backup 2");
    assert_eq!(r2.exit_code, 0);

    let retention =
        execute_retention(&backup, &dest, &runtime, None, &[]).expect("execute retention");
    let forget = retention.forget.expect("forget ran");
    assert_eq!(
        forget.presentation.kind,
        ResticFailureKind::AppendOnly,
        "append-only forget failure mapped to AppendOnly (exit={}, raw={:?}, logs={:?})",
        forget.exit_code,
        forget.presentation.raw_detail,
        forget.log_lines
    );
    assert_eq!(
        forget.presentation.kind.error_kind(),
        ErrorKind::AppendOnly,
        "ErrorKind::AppendOnly"
    );

    assert_eq!(
        forget.presentation.status,
        RunStatus::Warning,
        "append-only forget status is Warning"
    );
    assert_eq!(
        forget.presentation.action, None,
        "append-only has no recovery action"
    );

    let msg = ErrorKind::AppendOnly.message(None, false);
    assert_eq!(
        msg.english(),
        "The destination only allows appending. Retention cannot remove old snapshots here.",
        "AppendOnly EN text"
    );
    assert_eq!(
        german(msg.msgid),
        "Das Ziel erlaubt nur Anhängen. Die Aufbewahrung kann hier keine alten Snapshots entfernen.",
        "AppendOnly DE text"
    );

    let decoy = classify_exit_for(
        Transport::Other,
        3,
        None,
        vec!["/data/append-only/secret.txt".to_string()],
        "open /data/append-only/secret.txt: permission denied",
    );
    assert!(
        matches!(decoy.kind, ResticFailureKind::IncompleteSnapshot { .. }),
        "folder named append-only with unreadable file stays IncompleteSnapshot"
    );
    assert_eq!(
        decoy.action,
        Some(RecoveryAction::AddToExcludes),
        "IncompleteSnapshot keeps AddToExcludes"
    );
}

/// AC-M6-11-2: wrong repository password across restic 0.18.0 and latest exits 12 and offers
/// `UpdateStoredPassword` with the expected EN/DE messages.
#[test]
fn ac_m6_11_2_wrong_password_exit_12() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let state_dir = tmp.path().join("state");

        let repo_dir = tmp.path().join("local-repo");
        let (dest_local, _pw) = rig.local_repo("Local", &repo_dir);
        rig.store
            .set_secret(
                &dest_local.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(strong_password()),
            )
            .unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();
        let backup_local = make_backup("Local", &dest_local, &src);

        let res12 = execute_backup(
            &backup_local,
            &dest_local,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect(label);
        assert_eq!(res12.exit_code, 12, "[{label}] wrong pw -> exit 12");
        assert_eq!(
            res12.presentation.kind,
            ResticFailureKind::WrongPassword,
            "[{label}] exit 12 -> WrongPassword"
        );
        assert_eq!(
            res12.presentation.action,
            Some(RecoveryAction::UpdateStoredPassword),
            "[{label}] exit 12 -> UpdateStoredPassword"
        );
        let m12 = res12.presentation.kind.summary_message();
        assert_eq!(m12.english(), "Saved password does not match");
        assert_eq!(
            german(m12.msgid),
            "Gespeichertes Passwort stimmt nicht überein"
        );
        let a12 = RecoveryAction::UpdateStoredPassword.label_message();
        assert_eq!(a12.english(), "Update Saved Password…");
        assert_eq!(german(a12.msgid), "Gespeichertes Passwort aktualisieren…");
    }
}

/// AC-M6-11-2: unreadable source file across restic 0.18.0 and latest exits 3 (`IncompleteSnapshot`)
/// and offers `AddToExcludes` with the expected EN/DE messages.
#[test]
fn ac_m6_11_2_unreadable_file_exit_3() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let state_dir = tmp.path().join("state");

        let repo_dir = tmp.path().join("local-repo");
        let (dest_local, _pw) = rig.local_repo("Local", &repo_dir);
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();
        let unreadable = src.join("secret.txt");
        fs::write(&unreadable, "no read").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let backup_local = make_backup("Local", &dest_local, &src);

        let res3 = execute_backup(
            &backup_local,
            &dest_local,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect(label);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(res3.exit_code, 3, "[{label}] unreadable file -> exit 3");
        assert!(
            matches!(
                res3.presentation.kind,
                ResticFailureKind::IncompleteSnapshot { .. }
            ),
            "[{label}] exit 3 -> IncompleteSnapshot"
        );
        assert_eq!(
            res3.presentation.action,
            Some(RecoveryAction::AddToExcludes),
            "[{label}] exit 3 -> AddToExcludes"
        );
        let m3 = res3.presentation.kind.summary_message();
        assert_eq!(
            m3.english(),
            "Backed up – except some files that Kestic could not read."
        );
        assert_eq!(
            german(m3.msgid),
            "Gesichert – bis auf einige Dateien, die Kestic nicht lesen durfte."
        );
    }
}

/// AC-M6-11-2: empty directory without a restic config across restic 0.18.0 and latest exits 10
/// (`RepositoryMissing`) with no recovery action and the expected EN/DE messages.
#[test]
fn ac_m6_11_2_repository_missing_exit_10() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let state_dir = tmp.path().join("state");

        let missing_dir = tmp.path().join("empty-no-repo");
        fs::create_dir_all(&missing_dir).unwrap();
        let missing_dest =
            Destination::new("Missing", DestinationKind::Local { path: missing_dir }).unwrap();
        rig.store
            .set_secret(
                &missing_dest.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(strong_password()),
            )
            .unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();
        let missing_backup = make_backup("Missing", &missing_dest, &src);

        let res10 = execute_backup(
            &missing_backup,
            &missing_dest,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect(label);
        assert_eq!(res10.exit_code, 10, "[{label}] missing repo -> exit 10");
        assert_eq!(
            res10.presentation.kind,
            ResticFailureKind::RepositoryMissing,
            "[{label}] exit 10 -> RepositoryMissing"
        );
        assert_eq!(
            res10.presentation.action, None,
            "[{label}] exit 10 -> no action"
        );
        let m10 = res10.presentation.kind.summary_message();
        assert_eq!(m10.english(), "Repository is missing");
        assert_eq!(german(m10.msgid), "Repository fehlt");
    }
}

/// AC-M6-11-2: stopped `rest-server` across restic 0.18.0 and latest maps to
/// `DestinationError::Unreachable`.
#[test]
fn ac_m6_11_2_stopped_rest_server_unreachable() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let mut server = RestServerGuard::start_no_auth(&tmp.path().join("stopped-rest"));
        let rest_url = server.url.clone();
        server.stop();
        let dest_stopped = Destination::new(
            "StoppedRest",
            DestinationKind::Rest {
                url: rest_url,
                username: None,
            },
        )
        .unwrap();
        let stopped_err = probe_repository(&dest_stopped, &BackendCredentials::default(), &runtime)
            .expect_err("stopped rest-server must fail");
        assert!(
            matches!(stopped_err, DestinationError::Unreachable(_)),
            "[{label}] stopped rest-server -> Unreachable, got {stopped_err:?}"
        );
    }
}

/// AC-M6-11-2: silent TCP listener across restic 0.18.0 and latest maps to
/// `DestinationError::Unreachable`.
#[test]
fn ac_m6_11_2_silent_tcp_listener_unreachable() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let silent_port = listener.local_addr().unwrap().port();
        let dest_silent = Destination::new(
            "Silent",
            DestinationKind::Rest {
                url: format!("http://127.0.0.1:{silent_port}"),
                username: None,
            },
        )
        .unwrap();
        let silent_err = probe_repository(&dest_silent, &BackendCredentials::default(), &runtime)
            .expect_err("silent TCP listener must fail");
        assert!(
            matches!(silent_err, DestinationError::Unreachable(_)),
            "[{label}] silent TCP -> Unreachable, got {silent_err:?}"
        );
        drop(listener);
    }
}

/// AC-M6-11-2: DNS failure (`.invalid`) across restic 0.18.0 and latest maps to
/// `DestinationError::Unreachable`.
#[test]
fn ac_m6_11_2_dns_failure_unreachable() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let dest_dns = Destination::new(
            "Dns",
            DestinationKind::Rest {
                url: "http://nonexistent.kestic.invalid:8000".to_string(),
                username: None,
            },
        )
        .unwrap();
        let dns_err = probe_repository(&dest_dns, &BackendCredentials::default(), &runtime)
            .expect_err(".invalid host must fail");
        assert!(
            matches!(dns_err, DestinationError::Unreachable(_)),
            "[{label}] DNS failure -> Unreachable, got {dns_err:?}"
        );
    }
}

/// AC-M6-11-2: `rest-server` with auth and wrong credentials across restic 0.18.0 and latest maps
/// to `DestinationError::AuthFailed`.
#[test]
fn ac_m6_11_2_backend_auth_failed() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let auth_server = RestServerGuard::start_with_auth(&tmp.path().join("auth-rest"));
        let dest_auth = Destination::new(
            "Auth",
            DestinationKind::Rest {
                url: auth_server.url,
                username: Some("alice".to_string()),
            },
        )
        .unwrap();
        let bad_creds =
            BackendCredentials::rest(Some(SecretValue::from_str_secret("wrong-server-pw")));
        let auth_err = probe_repository(&dest_auth, &bad_creds, &runtime)
            .expect_err("bad rest-server password must fail");
        assert!(
            matches!(auth_err, DestinationError::AuthFailed(_)),
            "[{label}] bad rest-server password -> AuthFailed, got {auth_err:?}"
        );
    }
}

/// AC-M6-11-2: unknown exit code 42 via fake restic maps to `ResticFailureKind::Unknown` /
/// `ErrorKind::Unknown` with no recovery action and the expected EN/DE messages.
#[test]
fn ac_m6_11_2_unknown_exit_42_fake_restic() {
    let tmp = TempDir::new().expect("tempdir");
    let fake_restic = tmp.path().join("fake-restic");
    fs::write(
        &fake_restic,
        "#!/bin/sh\nif [ \"$1\" = \"version\" ]; then echo \"restic 0.20.0\"; exit 0; fi\necho '{\"message_type\":\"exit_error\",\"code\":42,\"message\":\"Fatal: exotic failure\"}' >&2\nexit 42\n",
    )
    .unwrap();
    fs::set_permissions(&fake_restic, fs::Permissions::from_mode(0o755)).unwrap();

    let rig = ResticRig::new(tmp.path(), &fake_restic, datetime!(2026-12-01 10:00:00 UTC));
    let fake_runtime = rig.runtime();
    let state_dir = tmp.path().join("state");

    let repo_dir = tmp.path().join("local-repo");
    fs::create_dir_all(&repo_dir).unwrap();
    let dest_local = Destination::new("Local", DestinationKind::Local { path: repo_dir }).unwrap();
    rig.store
        .set_secret(
            &dest_local.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(strong_password()),
        )
        .unwrap();
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "data").unwrap();
    let backup_local = make_backup("Local", &dest_local, &src);

    let res42 = execute_backup(
        &backup_local,
        &dest_local,
        &state_dir,
        &fake_runtime,
        None,
        &[],
        |_| {},
    )
    .expect("fake restic backup");
    assert_eq!(res42.exit_code, 42, "fake restic -> exit 42");
    assert_eq!(
        res42.presentation.kind,
        ResticFailureKind::Unknown { exit_code: 42 },
        "exit 42 -> Unknown(42)"
    );
    assert_eq!(
        res42.presentation.kind.error_kind(),
        ErrorKind::Unknown,
        "exit 42 -> ErrorKind::Unknown"
    );
    assert_eq!(res42.presentation.action, None, "exit 42 -> no action");
    let m42 = res42.presentation.kind.summary_message();
    assert_eq!(m42.english(), "Unknown error (code 42)");
    assert_eq!(german(m42.msgid), "Unbekannter Fehler (Code %1)");
}

// ---------------------------------------------------------------------------
// M6-S12: Real prune result table across restic versions
// ---------------------------------------------------------------------------

/// AC-M6-12-4 (a), (c) with real restic: `prune` of restic 0.20.0 and later yields the table,
/// restic 0.18.0 does not.
#[test]
fn ac_m6_12_4_prune_table_from_real_prune() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::Prune) {
        let dir = TempDir::new().expect("tempdir");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("data.txt"), b"prune table data").expect("write");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-11-30 12:00:00 UTC));
        let runtime = rig.runtime();
        let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
        let backup = Backup::new("Prune", Source::folder(&src_dir), dest.id.clone()).expect("bk");
        let state_dir = dir.path().join("state");
        let res = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .expect("backup");
        assert_eq!(res.exit_code, 0, "{label}: backup");
        let prune = execute_prune(&dest, &runtime, None, &[]).expect("prune");
        assert_eq!(prune.exit_code, 0, "{label}: prune");
        let table = parse_prune_table(&prune.log_lines);
        if rig.resolved.version >= PRUNE_JSON_MIN_VERSION {
            let table = table.unwrap_or_else(|| panic!("{label}: (a) table"));
            assert_eq!(table.rows.len(), 6, "{label}: (a) six rows");
            assert_eq!(
                table.rows[3].kind,
                PruneTableRowKind::TotalFreed,
                "{label}: (a) total freed row"
            );
        } else {
            assert_eq!(table, None, "{label}: (c) no table");
        }
    }
}
