// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Real-restic integration tests for backup runs, dry-run, progress, and config/destination ops.

#![forbid(unsafe_code)]

use crate::common;

use common::{VersionDependent, execute_backup, execute_backup_dry_run};
use kestic_core::backup::progress::{BackupProgress, BackupProgressTracker};
use kestic_core::backup::{
    BackupRunError, SnapshotListAccess, build_backup_command_spec, exclude_file_path,
    list_snapshots_for_backup,
};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, CURRENT_CONFIG_VERSION, ConfigError, save_config};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, DestinationSetupMode, remove_destination_secrets,
    setup_destination,
};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, ExcludeRules, KeepCount,
    ResticProvider, RetentionPolicy, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::{
    CancelHandle, ResticCommandSpec, ResticRuntime, ResticStatusMessage, ResticStreamEvent,
    parse_json_line, run_restic,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_core::snapshot::ResticSnapshot;
use kestic_i18n::codes::RunProgressPhase;
use kestic_test_support::config::load_config;
use kestic_test_support::password::assert_no_secret;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::tools::{find_lock_file, write_executable};
use kestic_test_support::wait::try_poll_every;
use semver::Version;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use time::macros::datetime;

const MIN_LINES_WITH_SECONDS_REMAINING: usize = 10;

fn status_lines(ndjson: &str) -> Vec<ResticStatusMessage> {
    ndjson
        .lines()
        .filter_map(|line| match parse_json_line(line) {
            Ok(ResticStreamEvent::Status(st)) => Some(st),
            _ => None,
        })
        .collect()
}

fn track(lines: &[ResticStatusMessage]) -> Vec<BackupProgress> {
    let mut tracker = BackupProgressTracker::new();
    lines.iter().map(|st| tracker.update(st)).collect()
}

fn largest_drop(percents: impl Iterator<Item = f64>) -> f64 {
    let mut last = f64::MIN;
    let mut drop = 0.0_f64;
    for p in percents {
        drop = drop.max(last - p);
        last = p;
    }
    drop
}

#[test]
fn ac_m1_02_1_and_02_2_config_toml_roundtrip_contains_no_secrets() {
    let dir = TempDir::new().expect("tempdir");
    let config_file = dir.path().join("kestic").join("config.toml");

    // The destination is set up through the production path with a real `rest-server`: both
    // generated secrets (repository password, REST password) pass through `setup_destination`
    // and land in the secret store, which is where they could leak into the saved config.
    let server =
        kestic_test_support::tools::RestServerGuard::start_with_auth(&dir.path().join("rest-data"));
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let rig = common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
    let repo = copy_template_repo(&rig.resolved.binary, &server.repo_dir());
    let (username, _) = server.auth().expect("rest auth");
    let dest = Destination::new(
        "Home Server",
        DestinationKind::Rest {
            url: server.url.clone(),
            username: Some(username.to_string()),
        },
    )
    .expect("rest destination");
    setup_destination(
        &dest,
        DestinationSetupMode::ConnectExisting,
        &SecretValue::from_str_secret(&repo.password),
        &BackendCredentials::rest(Some(SecretValue::from_str_secret(server.password()))),
        &rig.runtime(),
    )
    .expect("set up REST destination");
    assert_eq!(
        rig.store
            .get_secret(&dest.id, &SecretKind::Repo)
            .expect("get repo secret"),
        Some(SecretValue::from_str_secret(&repo.password)),
        "precondition: the repository password went through the secret store"
    );
    assert_eq!(
        rig.store
            .get_secret(&dest.id, &SecretKind::Rest)
            .expect("get rest secret"),
        Some(SecretValue::from_str_secret(server.password())),
        "precondition: the REST password went through the secret store"
    );

    let mut backup =
        Backup::new("Home", Source::folder("/home/alice"), dest.id.clone()).expect("backup");
    backup.excludes = ExcludeRules {
        lines: vec![".cache".to_string(), "!important.cache".to_string()],
        exclude_caches: true,
        ..ExcludeRules::default()
    };
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::new(21, 30).expect("valid time"),
    };
    backup.retention = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(7)),
        keep_weekly: Some(KeepCount::Count(4)),
        ..RetentionPolicy::default()
    };

    let cfg = AppConfig {
        config_version: CURRENT_CONFIG_VERSION,
        restic_provider: ResticProvider::Custom {
            path: "/opt/bin/restic".into(),
        },
        expert_mode: true,
        destinations: vec![dest.clone()],
        backups: vec![backup],
        ..Default::default()
    };

    save_config(&config_file, &cfg).expect("save config");
    let loaded = load_config(&config_file).expect("load config");
    assert_eq!(loaded, cfg);

    // AC-M1-02-2: Verify TOML contains only secret reference keys, never plaintext secret values.
    let raw = fs::read_to_string(&config_file).expect("read raw config");
    assert!(raw.contains(&format!("config_version = {CURRENT_CONFIG_VERSION}")));
    assert!(raw.contains(&dest.secrets.repo_password_ref));
    assert!(
        raw.contains(
            dest.secrets
                .rest_password_ref
                .as_deref()
                .expect("rest ref present")
        )
    );
    assert_no_secret(&raw, &repo.password, "config.toml (repository password)");
    assert_no_secret(&raw, server.password(), "config.toml (REST password)");
}

/// A local repository directory together with its password.
struct RepoAccess<'a> {
    dir: &'a Path,
    password: &'a str,
}

fn verify_snapshots_ls_and_transparent_shell(
    label: &str,
    backup_a: &Backup,
    backup_b: &Backup,
    dest: &Destination,
    repo: &RepoAccess<'_>,
    state_dir: &Path,
    runtime: &ResticRuntime<'_>,
) {
    let cache_dir = runtime.cache_dir.expect("cache dir");
    let cache_str = cache_dir.to_string_lossy().into_owned();
    let snaps_a = list_snapshots_for_backup(
        &backup_a.id,
        &SnapshotListAccess {
            destination: dest,
            resolved: runtime.resolved,
            kestic_binary: runtime.kestic_binary,
            secret_store: runtime.secret_store,
            clock: runtime.clock,
            extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        },
    )
    .expect("list snaps a");
    let snaps_b = list_snapshots_for_backup(
        &backup_b.id,
        &SnapshotListAccess {
            destination: dest,
            resolved: runtime.resolved,
            kestic_binary: runtime.kestic_binary,
            secret_store: runtime.secret_store,
            clock: runtime.clock,
            extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        },
    )
    .expect("list snaps b");

    assert_eq!(snaps_a.len(), 2, "{label}: backup A snapshots");
    assert!(
        snaps_a
            .iter()
            .all(|s| s.tags.iter().any(|t| t == &backup_a.tag()))
    );
    assert_eq!(snaps_b.len(), 1, "{label}: backup B snapshots");
    assert!(
        snaps_b
            .iter()
            .all(|s| s.tags.iter().any(|t| t == &backup_b.tag()))
    );

    // AC-M1-07-3: Verify `skip.tmp` is absent from snapshot A via `restic ls`.
    let snap_id = snaps_a[0]
        .short_id
        .as_deref()
        .unwrap_or(snaps_a[0].id.as_str());
    let ls_out = Command::new(&runtime.resolved.binary)
        .args([
            "-r",
            &repo.dir.to_string_lossy(),
            "ls",
            "--no-lock",
            snap_id,
        ])
        .env("RESTIC_PASSWORD", repo.password)
        .env("RESTIC_CACHE_DIR", cache_dir)
        .output()
        .expect("restic ls");
    assert!(ls_out.status.success());
    let listing = String::from_utf8_lossy(&ls_out.stdout);
    assert!(listing.contains("keep.txt"), "{label}: listing:\n{listing}");
    assert!(
        !listing.contains("skip.tmp"),
        "{label}: excluded file present in snapshot:\n{listing}"
    );

    // AC-M1-14-3: Transparent shell command runs directly in `sh` with same exit 0.
    let cmd_spec = build_backup_command_spec(
        backup_a,
        dest,
        state_dir,
        runtime.resolved,
        runtime.kestic_binary,
    )
    .expect("build spec");
    let mut sh_spec = cmd_spec;
    sh_spec.password_command_override = Some(format!(
        "{} secret get {}",
        runtime.kestic_binary.display(),
        dest.id
    ));
    let shell_line = sh_spec.to_transparent_shell_command();
    let sh_out = Command::new("sh")
        .args(["-c", &shell_line])
        .env("RESTIC_CACHE_DIR", cache_dir)
        .output()
        .expect("run transparent shell cmd");
    assert!(
        sh_out.status.success(),
        "{label}: transparent shell command failed: {shell_line}\nstderr: {}",
        String::from_utf8_lossy(&sh_out.stderr)
    );
}

#[test]
fn ac_m1_07_1_to_07_4_backup_tags_group_by_excludes_and_isolation() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_a = dir.path().join("src-a");
        let src_b = dir.path().join("src-b");
        fs::create_dir_all(&src_a).expect("mkdir src_a");
        fs::create_dir_all(&src_b).expect("mkdir src_b");

        fs::write(src_a.join("keep.txt"), b"hello kestic").expect("write keep");
        fs::write(src_a.join("skip.tmp"), b"ignored content").expect("write skip");
        fs::write(src_b.join("other.txt"), b"backup b file").expect("write other");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 11:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);

        let mut backup_a =
            Backup::new("Docs A", Source::folder(&src_a), dest.id.clone()).expect("backup a");
        backup_a.excludes = ExcludeRules::from_text("*.tmp");

        let backup_b =
            Backup::new("Docs B", Source::folder(&src_b), dest.id.clone()).expect("backup b");

        // Run backup A with host1 (`AC-M1-07-1`, `AC-M1-07-3`).
        let res_a1 = execute_backup(
            &backup_a,
            &dest,
            &state_dir,
            &runtime,
            None,
            &[("RESTIC_HOST", "host-one")],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup A1 failed: {e}"));
        assert_eq!(res_a1.exit_code, 0, "{label}");
        assert_eq!(res_a1.presentation.status, RunStatus::Ok);

        // AC-M1-07-3: Exclude file persisted at `$XDG_STATE_HOME/kestic/excludes/<id>.txt`.
        let excl_path = exclude_file_path(&state_dir, &backup_a.id);
        assert!(excl_path.is_file());
        assert_eq!(
            fs::read_to_string(&excl_path).expect("read excl"),
            "*.tmp\n"
        );

        // Second run of backup A under DIFFERENT `RESTIC_HOST` (`AC-M1-07-2`: `--group-by tags`).
        fs::write(src_a.join("keep2.txt"), b"second snapshot").expect("write keep2");
        let res_a2 = execute_backup(
            &backup_a,
            &dest,
            &state_dir,
            &runtime,
            None,
            &[("RESTIC_HOST", "host-two")],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup A2 failed: {e}"));
        assert_eq!(res_a2.exit_code, 0, "{label}");
        let joined_logs = res_a2.log_lines.join("\n");
        assert!(
            !joined_logs.contains("no parent snapshot found"),
            "{label}: `--group-by tags` must find parent across host change:\n{joined_logs}"
        );

        // Run backup B once.
        let res_b = execute_backup(
            &backup_b,
            &dest,
            &state_dir,
            &runtime,
            None,
            &[("RESTIC_HOST", "host-one")],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup B failed: {e}"));
        assert_eq!(res_b.exit_code, 0, "{label}");

        verify_snapshots_ls_and_transparent_shell(
            label,
            &backup_a,
            &backup_b,
            &dest,
            &RepoAccess {
                dir: &repo_dir,
                password: &repo_pw,
            },
            &state_dir,
            &runtime,
        );
    }
}

#[test]
fn ac_m1_10_1_and_10_3_cancel_sends_sigterm_and_releases_restic_lock() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");

    let dir = TempDir::new().expect("tempdir");
    let cache_dir = common::restic_cache_dir(dir.path());
    let repo_dir = dir.path().join("repo");
    let state_dir = dir.path().join("state");
    let src_dir = dir.path().join("large-src");
    fs::create_dir_all(&src_dir).expect("mkdir src");

    // 64 MiB of incompressible data, so the backup is still running when the cancel arrives.
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut chunk = vec![0u8; 1024 * 1024];
    for i in 0..64 {
        for word in chunk.as_chunks_mut::<8>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *word = state.to_le_bytes();
        }
        fs::write(src_dir.join(format!("blob_{i:02}.bin")), &chunk).expect("write blob");
    }

    let rig = common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 11:30:00 UTC));
    let runtime = rig.runtime();

    let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);

    let backup = Backup::new("Cancel Me", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    let cancel = Arc::new(CancelHandle::new());
    let cancel_trigger = Arc::clone(&cancel);

    // Cancel as soon as restic holds its lock, so AC-M1-10-3 checks a lock that really existed.
    let locks_dir = repo_dir.join("locks");
    let trigger_handle = thread::spawn(move || {
        let lock = try_poll_every(Duration::from_secs(30), Duration::from_millis(2), || {
            find_lock_file(&locks_dir)
        });
        if lock.is_some() {
            cancel_trigger.cancel();
        }
        lock.is_some()
    });

    let res = execute_backup(
        &backup,
        &dest,
        &state_dir,
        &runtime,
        Some(&cancel),
        &[],
        |_| {},
    )
    .expect("execute backup");
    let saw_lock = trigger_handle.join().expect("join cancel thread");

    assert!(
        saw_lock,
        "restic never created its lock before the backup ended"
    );
    assert!(res.cancelled, "expected cancelled=true");
    assert_eq!(res.presentation.status, RunStatus::Cancelled);

    // AC-M1-10-3: No stale restic locks left behind after SIGTERM.
    let locks_out = Command::new(&rig.resolved.binary)
        .args([
            "-r",
            &repo_dir.to_string_lossy(),
            "list",
            "locks",
            "--no-lock",
        ])
        .env("RESTIC_PASSWORD", &repo_pw)
        .env("RESTIC_CACHE_DIR", &cache_dir)
        .output()
        .expect("list locks");
    assert!(locks_out.status.success());
    let locks = String::from_utf8_lossy(&locks_out.stdout);
    assert!(
        locks.trim().is_empty(),
        "expected 0 locks after SIGTERM cancel, found:\n{locks}"
    );
}

fn list_meta_snapshots(
    backup: &Backup,
    dest: &Destination,
    resolved: &kestic_core::provider::ResolvedRestic,
    helper: &std::path::Path,
    store: &dyn SecretStore,
    clock: &FakeClock,
    cache_dir: &std::path::Path,
) -> Vec<ResticSnapshot> {
    let mut spec = ResticCommandSpec::for_destination(
        &resolved.binary,
        helper,
        dest,
        vec![
            "snapshots".to_string(),
            "--no-lock".to_string(),
            "--tag".to_string(),
            backup.meta_tag(),
        ],
    );
    spec.low_priority = false;
    spec.cache_dir = Some(cache_dir.to_path_buf());
    let res = run_restic(&spec, dest, Some(store), clock, None, &[], |_| {})
        .expect("run snapshots for meta tag");
    assert_eq!(
        res.exit_code, 0,
        "meta snapshot query failed: {:?}",
        res.log_lines
    );
    for line in &res.log_lines {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            return serde_json::from_str(trimmed).expect("parse meta snapshots");
        }
    }
    Vec::new()
}

#[test]
fn ac_m1_19_2_remove_backup_keeps_snapshots() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let cache_str = cache_dir.to_string_lossy().into_owned();
        let cfg_path = dir.path().join("config.toml");
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("doc.txt"), b"snapshot 1 content").expect("write doc");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 13:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, _repo_pw) = rig.local_repo("Local", &repo_dir);

        let backup =
            Backup::new("Documents", Source::folder(&src_dir), dest.id.clone()).expect("bk");
        let mut cfg = AppConfig {
            destinations: vec![dest.clone()],
            backups: vec![backup.clone()],
            ..AppConfig::default()
        };
        save_config(&cfg_path, &cfg).expect("save config");

        for n in 1..=2 {
            fs::write(src_dir.join(format!("doc_{n}.txt")), format!("run {n}")).expect("write");
            let res = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
                .unwrap_or_else(|e| panic!("{label}: backup {n} failed: {e}"));
            assert_eq!(res.exit_code, 0, "{label}");
        }

        let snaps_before = list_snapshots_for_backup(
            &backup.id,
            &SnapshotListAccess {
                destination: &dest,
                resolved: &rig.resolved,
                kestic_binary: &rig.helper,
                secret_store: &rig.store,
                clock: &rig.clock,
                extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
                runtime_dir: Some(private_runtime_dir()),
                ssh_config: None,
            },
        )
        .expect("list snapshots before remove");
        assert_eq!(snaps_before.len(), 2, "{label}");

        // Remove backup from config only; snapshots remain in destination.
        let removed = cfg.remove_backup(&backup.id).expect("remove backup");
        assert_eq!(removed.id, backup.id);
        save_config(&cfg_path, &cfg).expect("save config after removal");

        let reloaded = load_config(&cfg_path).expect("reload config");
        assert!(reloaded.backup(&backup.id).is_none());
        assert!(reloaded.destination(&dest.id).is_some());

        let snaps_after = list_snapshots_for_backup(
            &backup.id,
            &SnapshotListAccess {
                destination: &dest,
                resolved: &rig.resolved,
                kestic_binary: &rig.helper,
                secret_store: &rig.store,
                clock: &rig.clock,
                extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
                runtime_dir: Some(private_runtime_dir()),
                ssh_config: None,
            },
        )
        .expect("list snapshots after remove");
        assert_eq!(
            snaps_after.len(),
            2,
            "{label}: snapshots must remain in destination after removing backup from Kestic"
        );
    }
}

#[test]
fn ac_m1_19_3_remove_unused_destination_deletes_secrets_keeps_repo() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let cfg_path = dir.path().join("config.toml");
        let repo_dir = dir.path().join("repo");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 13:30:00 UTC));
        let _runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Unused Local", &repo_dir);
        let pw = SecretValue::from_str_secret(&repo_pw);

        let mut cfg = AppConfig {
            destinations: vec![dest.clone()],
            ..AppConfig::default()
        };
        save_config(&cfg_path, &cfg).expect("save config");
        assert_eq!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Repo)
                .expect("get"),
            Some(pw)
        );

        let removed = cfg
            .remove_destination(&dest.id)
            .expect("remove unused dest");
        assert_eq!(removed.id, dest.id);
        save_config(&cfg_path, &cfg).expect("save updated config");
        remove_destination_secrets(&removed, &rig.store).expect("delete secrets");

        let reloaded = load_config(&cfg_path).expect("reload");
        assert!(reloaded.destination(&dest.id).is_none());
        assert_eq!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Repo)
                .expect("get repo"),
            None
        );
        assert_eq!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Rest)
                .expect("get rest"),
            None
        );

        // Repository on disk must stay intact (`restic snapshots` exits 0).
        let snap_out = Command::new(&rig.resolved.binary)
            .args(["-r", &repo_dir.to_string_lossy(), "snapshots", "--no-lock"])
            .env("RESTIC_PASSWORD", &repo_pw)
            .env("RESTIC_CACHE_DIR", &cache_dir)
            .output()
            .expect("restic snapshots");
        assert!(
            snap_out.status.success(),
            "{label}: repository damaged after removing destination: {}",
            String::from_utf8_lossy(&snap_out.stderr)
        );
    }
}

#[test]
fn ac_m1_22_1_reassign_backup_starts_fresh_chain_on_b_keeps_snapshots_on_a() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let cache_str = cache_dir.to_string_lossy().into_owned();
        let cfg_path = dir.path().join("config.toml");
        let repo_a = dir.path().join("repo-a");
        let repo_b = dir.path().join("repo-b");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("file.txt"), b"initial").expect("write");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 14:00:00 UTC));
        let runtime = rig.runtime();

        let (dest_a, _pw_a) = rig.local_repo("Dest A", &repo_a);
        let (dest_b, pw_b) = rig.local_repo("Dest B", &repo_b);

        let backup =
            Backup::new("Work", Source::folder(&src_dir), dest_a.id.clone()).expect("backup");
        let original_backup_id = backup.id.clone();

        let mut cfg = AppConfig {
            destinations: vec![dest_a.clone(), dest_b.clone()],
            backups: vec![backup.clone()],
            ..AppConfig::default()
        };
        save_config(&cfg_path, &cfg).expect("save config");

        for n in 1..=2 {
            fs::write(src_dir.join(format!("item_{n}.txt")), format!("v{n}")).expect("write");
            let res = execute_backup(&backup, &dest_a, &state_dir, &runtime, None, &[], |_| {})
                .unwrap_or_else(|e| panic!("{label}: backup {n} on A failed: {e}"));
            assert_eq!(res.exit_code, 0, "{label}");
        }

        // Verify reassign validation failures before valid reassignment.
        let unknown_bk = BackupId::generate().expect("id");
        assert!(matches!(
            cfg.reassign_backup(&unknown_bk, &dest_b.id),
            Err(ConfigError::Validation(_))
        ));
        let unknown_dest = DestinationId::generate().expect("id");
        assert!(matches!(
            cfg.reassign_backup(&original_backup_id, &unknown_dest),
            Err(ConfigError::Validation(_))
        ));

        // Reassign backup to destination B while preserving BackupId.
        cfg.reassign_backup(&original_backup_id, &dest_b.id)
            .expect("reassign backup");
        save_config(&cfg_path, &cfg).expect("save reassigned config");

        let reloaded = load_config(&cfg_path).expect("reload");
        let reassigned_bk = reloaded
            .backup(&original_backup_id)
            .expect("backup id must stay unchanged")
            .clone();
        assert_eq!(reassigned_bk.id, original_backup_id);
        assert_eq!(reassigned_bk.destination_id, dest_b.id);

        // Next backup runs on B and starts a fresh snapshot chain (no parent on B).
        let res_b = execute_backup(
            &reassigned_bk,
            &dest_b,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup on B failed: {e}"));
        assert_eq!(res_b.exit_code, 0, "{label}");

        let snaps_b = list_snapshots_for_backup(
            &original_backup_id,
            &SnapshotListAccess {
                destination: &dest_b,
                resolved: &rig.resolved,
                kestic_binary: &rig.helper,
                secret_store: &rig.store,
                clock: &rig.clock,
                extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
                runtime_dir: Some(private_runtime_dir()),
                ssh_config: None,
            },
        )
        .expect("list B");
        assert_eq!(snaps_b.len(), 1, "{label}: B should have 1 snapshot");

        // Confirm the first snapshot on B has no parent snapshot (`cat snapshot`).
        let cat_out = Command::new(&rig.resolved.binary)
            .args([
                "-r",
                &repo_b.to_string_lossy(),
                "cat",
                "--no-lock",
                "snapshot",
                snaps_b[0].id.as_str(),
            ])
            .env("RESTIC_PASSWORD", &pw_b)
            .env("RESTIC_CACHE_DIR", &cache_dir)
            .output()
            .expect("cat snapshot on B");
        assert!(cat_out.status.success(), "{label}");
        let snap_json: serde_json::Value =
            serde_json::from_slice(&cat_out.stdout).expect("parse snapshot json");
        assert!(
            snap_json["parent"].is_null(),
            "{label}: fresh snapshot on B must have no parent, got {snap_json}"
        );

        // Destination A still retains its 2 snapshots untouched.
        let snaps_a = list_snapshots_for_backup(
            &original_backup_id,
            &SnapshotListAccess {
                destination: &dest_a,
                resolved: &rig.resolved,
                kestic_binary: &rig.helper,
                secret_store: &rig.store,
                clock: &rig.clock,
                extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
                runtime_dir: Some(private_runtime_dir()),
                ssh_config: None,
            },
        )
        .expect("list A");
        assert_eq!(
            snaps_a.len(),
            2,
            "{label}: A must still contain 2 snapshots"
        );
    }
}

#[test]
fn ac_m1_22_3_meta_snapshots_preserved_in_a_on_reassign() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_a = dir.path().join("repo-a");
        let repo_b = dir.path().join("repo-b");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        let meta_dir = dir.path().join("meta");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::create_dir_all(&meta_dir).expect("mkdir meta");
        fs::write(src_dir.join("data.txt"), b"payload").expect("write data");
        fs::write(meta_dir.join("backup.json"), b"{\"name\":\"Work\"}").expect("write meta");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 15:00:00 UTC));
        let runtime = rig.runtime();
        let (dest_a, _pw_a) = rig.local_repo("A", &repo_a);
        let (dest_b, _pw_b) = rig.local_repo("B", &repo_b);

        let backup =
            Backup::new("Work", Source::folder(&src_dir), dest_a.id.clone()).expect("backup");
        let mut cfg = AppConfig {
            destinations: vec![dest_a.clone(), dest_b.clone()],
            backups: vec![backup.clone()],
            ..AppConfig::default()
        };

        // Create a `kestic-meta:<backup_id>` snapshot in A before reassigning.
        let mut meta_spec = ResticCommandSpec::for_destination(
            &rig.resolved.binary,
            &rig.helper,
            &dest_a,
            vec![
                "backup".to_string(),
                "--tag".to_string(),
                backup.meta_tag(),
                meta_dir.to_string_lossy().into_owned(),
            ],
        );
        meta_spec.low_priority = false;
        meta_spec.cache_dir = Some(cache_dir.clone());
        let meta_res = run_restic(
            &meta_spec,
            &dest_a,
            Some(&rig.store),
            &rig.clock,
            None,
            &[],
            |_| {},
        )
        .expect("create meta snapshot");
        assert_eq!(meta_res.exit_code, 0, "{label}");

        let meta_before = list_meta_snapshots(
            &backup,
            &dest_a,
            &rig.resolved,
            &rig.helper,
            &rig.store,
            &rig.clock,
            &cache_dir,
        );
        assert_eq!(meta_before.len(), 1, "{label}");

        // Reassign backup to B and run backup on B.
        cfg.reassign_backup(&backup.id, &dest_b.id)
            .expect("reassign");
        let reassigned_bk = cfg.backup(&backup.id).expect("bk").clone();
        let bk_b_res = execute_backup(
            &reassigned_bk,
            &dest_b,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup on B failed: {e}"));
        assert_eq!(bk_b_res.exit_code, 0, "{label}");

        // Meta snapshots in A must remain unchanged.
        let meta_after = list_meta_snapshots(
            &backup,
            &dest_a,
            &rig.resolved,
            &rig.helper,
            &rig.store,
            &rig.clock,
            &cache_dir,
        );
        assert_eq!(meta_after.len(), 1, "{label}");
        assert_eq!(meta_after[0].id, meta_before[0].id, "{label}");

        let meta_in_b = list_meta_snapshots(
            &backup,
            &dest_b,
            &rig.resolved,
            &rig.helper,
            &rig.store,
            &rig.clock,
            &cache_dir,
        );
        assert!(meta_in_b.is_empty(), "{label}");
    }
}

fn count_all_repo_snapshots(
    restic_bin: &Path,
    repo_uri: &str,
    password: &str,
    cache_dir: &Path,
) -> usize {
    let out = Command::new(restic_bin)
        .args(["-r", repo_uri, "snapshots", "--no-lock", "--json"])
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", cache_dir)
        .output()
        .expect("run restic snapshots");
    assert!(
        out.status.success(),
        "restic snapshots failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str::<Vec<ResticSnapshot>>(stdout.trim())
        .expect("parse snapshots json")
        .len()
}

fn run_direct_restic_dry_run(
    label: &str,
    backup: &Backup,
    dest: &Destination,
    state_dir: &Path,
    rig: &common::ResticRig,
    repo_pw: &str,
) -> (Vec<String>, Option<u64>, Option<u64>) {
    let mut direct_spec =
        build_backup_command_spec(backup, dest, state_dir, &rig.resolved, &rig.helper)
            .expect("build spec");
    let sep_idx = direct_spec
        .subcommand_args
        .iter()
        .position(|a| a == "--")
        .unwrap_or(direct_spec.subcommand_args.len());
    direct_spec.subcommand_args.splice(
        sep_idx..sep_idx,
        ["--dry-run".to_string(), "-vv".to_string()],
    );
    let direct_out = Command::new(&rig.resolved.binary)
        .args(direct_spec.restic_argv())
        .env("RESTIC_PASSWORD", repo_pw)
        .env("RESTIC_CACHE_DIR", &rig.cache_dir)
        .output()
        .expect("run direct restic dry-run");
    assert!(
        direct_out.status.success(),
        "{label}: direct dry-run failed: {}",
        String::from_utf8_lossy(&direct_out.stderr)
    );

    let mut direct_files = Vec::new();
    let mut direct_total_bytes = None;
    let mut direct_total_files = None;
    for line in String::from_utf8_lossy(&direct_out.stdout).lines() {
        if let Ok(ev) = parse_json_line(line) {
            match ev {
                ResticStreamEvent::VerboseStatus(vs)
                    if vs.action != "scan_finished"
                        && !vs.item.is_empty()
                        && !vs.item.ends_with('/') =>
                {
                    direct_files.push(vs.item);
                }
                ResticStreamEvent::Summary(stats) => {
                    direct_total_bytes = Some(stats.total_bytes_processed);
                    direct_total_files = Some(stats.total_files_processed);
                }
                _ => {}
            }
        }
    }
    (direct_files, direct_total_bytes, direct_total_files)
}

#[test]
fn ac_m2_04_1_dry_run_matches_direct_restic_and_creates_zero_snapshots() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let cache_str = cache_dir.to_string_lossy().into_owned();
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        let sub_dir = src_dir.join("sub");
        let excluded_dir = src_dir.join("cache_dir");
        fs::create_dir_all(&sub_dir).expect("mkdir sub");
        fs::create_dir_all(&excluded_dir).expect("mkdir excluded");

        fs::write(src_dir.join("alpha.txt"), vec![b'a'; 120]).expect("write alpha");
        fs::write(sub_dir.join("beta.bin"), vec![b'b'; 380]).expect("write beta");
        fs::write(src_dir.join("ignored.tmp"), vec![b't'; 500]).expect("write tmp");
        fs::write(excluded_dir.join("garbage.dat"), vec![b'g'; 900]).expect("write garbage");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-11-17 08:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Local DryRun", &repo_dir);

        let mut excludes = ExcludeRules::from_text("*.tmp");
        excludes
            .folders
            .push(excluded_dir.to_string_lossy().into_owned());

        let mut backup =
            Backup::new("DryRun Test", Source::folder(&src_dir), dest.id.clone()).expect("backup");
        backup.excludes = excludes;

        let dry_res =
            execute_backup_dry_run(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
                .unwrap_or_else(|e| panic!("{label}: execute_backup_dry_run failed: {e}"));

        assert!(!dry_res.cancelled, "{label}: should not be cancelled");
        assert!(
            dry_res.transparent_command.contains("--dry-run"),
            "{label}: transparent command missing --dry-run: {}",
            dry_res.transparent_command
        );
        assert!(
            dry_res.transparent_command.contains("-vv"),
            "{label}: transparent command missing -vv: {}",
            dry_res.transparent_command
        );

        let (mut direct_files, direct_total_bytes, direct_total_files) =
            run_direct_restic_dry_run(label, &backup, &dest, &state_dir, &rig, &repo_pw);

        let mut kestic_files = dry_res.files.clone();
        kestic_files.sort();
        direct_files.sort();

        assert_eq!(
            kestic_files, direct_files,
            "{label}: dry-run file list must match direct `restic backup --dry-run -vv`"
        );
        assert_eq!(kestic_files.len(), 2, "{label}: expected 2 included files");
        assert!(
            kestic_files.iter().any(|p| p.ends_with("alpha.txt")),
            "{label}: missing alpha.txt in {kestic_files:?}"
        );
        assert!(
            kestic_files.iter().any(|p| p.ends_with("beta.bin")),
            "{label}: missing beta.bin in {kestic_files:?}"
        );
        assert!(
            !kestic_files.iter().any(|p| p.contains("ignored.tmp")),
            "{label}: ignored.tmp leaked into dry-run list: {kestic_files:?}"
        );
        assert!(
            !kestic_files.iter().any(|p| p.contains("garbage.dat")),
            "{label}: garbage.dat leaked into dry-run list: {kestic_files:?}"
        );

        assert_eq!(
            Some(dry_res.total_bytes),
            direct_total_bytes,
            "{label}: total_bytes mismatch"
        );
        assert_eq!(
            dry_res.total_bytes, 500,
            "{label}: expected 120 + 380 = 500 bytes"
        );
        assert_eq!(
            Some(dry_res.total_files),
            direct_total_files,
            "{label}: total_files mismatch"
        );
        assert_eq!(dry_res.total_files, 2, "{label}: expected 2 total files");

        assert!(
            dry_res
                .largest_excluded_folders
                .iter()
                .any(|e| e.path == excluded_dir.to_string_lossy() && e.bytes == 900),
            "{label}: expected excluded folder estimate for cache_dir (900 B), got {:?}",
            dry_res.largest_excluded_folders
        );

        assert_eq!(
            count_all_repo_snapshots(
                &rig.resolved.binary,
                &dest.kind.repository_uri(),
                &repo_pw,
                &cache_dir
            ),
            0,
            "{label}: dry-run must create zero snapshots"
        );
        let snaps = list_snapshots_for_backup(
            &backup.id,
            &SnapshotListAccess {
                destination: &dest,
                resolved: &rig.resolved,
                kestic_binary: &rig.helper,
                secret_store: &rig.store,
                clock: &rig.clock,
                extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_str())],
                runtime_dir: Some(private_runtime_dir()),
                ssh_config: None,
            },
        )
        .expect("list snapshots");
        assert!(snaps.is_empty(), "{label}: expected 0 snapshots for backup");
    }
}

#[test]
fn ac_m2_04_2_dry_run_with_zero_prior_snapshots_reports_first_backup_estimate() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");

        fs::write(src_dir.join("doc1.txt"), vec![1u8; 1024]).expect("write doc1");
        fs::write(src_dir.join("doc2.txt"), vec![2u8; 2048]).expect("write doc2");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-11-17 08:15:00 UTC));
        let runtime = rig.runtime();

        let (dest, repo_pw) = rig.local_repo("Empty Repo", &repo_dir);

        assert_eq!(
            count_all_repo_snapshots(
                &rig.resolved.binary,
                &dest.kind.repository_uri(),
                &repo_pw,
                &cache_dir
            ),
            0,
            "{label}: precondition failed, repo should have 0 snapshots"
        );

        let backup =
            Backup::new("First DryRun", Source::folder(&src_dir), dest.id.clone()).expect("backup");
        let dry_res =
            execute_backup_dry_run(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
                .unwrap_or_else(|e| panic!("{label}: dry-run on empty repo failed: {e}"));

        assert!(!dry_res.cancelled, "{label}");
        assert_eq!(dry_res.total_files, 2, "{label}: total_files");
        assert_eq!(dry_res.files_new, 2, "{label}: files_new");
        assert_eq!(dry_res.files_changed, 0, "{label}: files_changed");
        assert_eq!(dry_res.files_unmodified, 0, "{label}: files_unmodified");
        assert_eq!(dry_res.total_bytes, 3072, "{label}: total_bytes");
        assert_eq!(dry_res.files.len(), 2, "{label}: listed files");
        assert_eq!(
            count_all_repo_snapshots(
                &rig.resolved.binary,
                &dest.kind.repository_uri(),
                &repo_pw,
                &cache_dir
            ),
            0,
            "{label}: dry-run must leave 0 snapshots in repo"
        );
    }
}

#[test]
fn ac_m2_04_3_stopped_rest_server_preflight_fails_within_15s_without_spawning_restic() {
    assert_eq!(
        DEFAULT_CONNECT_TIMEOUT,
        Duration::from_secs(10),
        "the preflight connect timeout is 10 s"
    );

    let dir = TempDir::new().expect("tempdir");
    let _cache_dir = common::restic_cache_dir(dir.path());
    let server_dir = dir.path().join("rest-data");
    let state_dir = dir.path().join("state");
    let src_dir = dir.path().join("src");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("file.txt"), b"hello rest").expect("write file");

    let server = kestic_test_support::tools::RestServerGuard::start_with_auth(&server_dir);
    let server_url = server.url.clone();

    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let rig = common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-11-17 08:30:00 UTC));
    let real_runtime = rig.runtime();

    let dest = Destination::new(
        "REST DryRun",
        DestinationKind::Rest {
            url: server_url,
            username: Some("alice".to_string()),
        },
    )
    .expect("dest");
    // The repository is only setup for the preflight check: a prepared copy served by
    // `rest-server`, connected through the production setup path.
    let repo = copy_template_repo(&rig.resolved.binary, &server.repo_dir());
    let repo_pw = SecretValue::from_str_secret(&repo.password);
    let rest_pw = SecretValue::from_str_secret(server.password());
    setup_destination(
        &dest,
        DestinationSetupMode::ConnectExisting,
        &repo_pw,
        &BackendCredentials::rest(Some(rest_pw)),
        &real_runtime,
    )
    .expect("connect REST repo");

    // Stop `rest-server` so the destination becomes unreachable.
    drop(server);

    // Replace restic binary with a spy script to prove zero restic processes are spawned.
    let marker_file = dir.path().join("restic-was-spawned.marker");
    let spy_bin = dir.path().join("spy-restic");
    let spy_script = format!(
        "#!/bin/sh\ntouch '{}'\nexit 99\n",
        marker_file.to_string_lossy()
    );
    write_executable(&spy_bin, &spy_script);

    let spy_resolved = ResolvedRestic {
        binary: spy_bin,
        version: Version::new(0, 18, 0),
    };
    let spy_runtime = rig.runtime_with(&spy_resolved);

    let backup =
        Backup::new("REST DryRun", Source::folder(&src_dir), dest.id.clone()).expect("backup");

    let start = Instant::now();
    let err = execute_backup_dry_run(&backup, &dest, &state_dir, &spy_runtime, None, &[], |_| {})
        .expect_err("dry-run against stopped rest-server must fail preflight");
    let elapsed = start.elapsed();

    assert!(
        elapsed <= Duration::from_secs(15),
        "preflight failure exceeded 15s SLA: {elapsed:?}"
    );
    assert!(
        matches!(
            err,
            BackupRunError::Destination(DestinationError::Unreachable(_))
        ),
        "expected DestinationError::Unreachable, got: {err:?}"
    );
    assert!(
        err.to_string().contains("destination unreachable"),
        "error must report destination unreachable per FR-37, got: {err}"
    );
    assert!(
        !marker_file.exists(),
        "zero restic processes must be spawned when preflight fails"
    );
}

#[test]
fn real_restic_backup_progress_follows_seconds_remaining_and_never_falls() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::BackupProgress) {
        let tmp = TempDir::new().expect("tempdir");
        let repo = tmp.path().join("repo");
        let src = tmp.path().join("src");
        let cache = tmp.path().join("cache");
        fs::create_dir_all(&src).expect("src dir");
        // 48 MB of incompressible data.
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for i in 0..12 {
            let data: Vec<u8> = (0..500_000)
                .flat_map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seed.to_le_bytes()
                })
                .collect();
            fs::write(src.join(format!("file-{i}.bin")), data).expect("write source file");
        }
        // The repository is only the object of the backup: a prepared copy, not a fresh init.
        let test_repo = copy_template_repo(&restic_bin, &repo);
        // restic counts data as processed once it waits for the upload, and sends
        // `seconds_remaining` only while more than a second of work is left. The upload limit
        // makes the backup slower than any machine reads, and one Go thread, one file read at a
        // time, one upload at a time and the smallest packs keep little data waiting (about
        // 12 MB): so restic reads the rest at the upload rate and sends `seconds_remaining` for
        // several seconds, with a percentage below 100. The run takes about ten seconds.
        let out = Command::new(&restic_bin)
            .arg("-r")
            .arg(&repo)
            .args([
                "backup",
                "--json",
                "--pack-size",
                "4",
                "--read-concurrency",
                "1",
                "-o",
                "local.connections=1",
                "--limit-upload",
                "4096",
            ])
            .arg(&src)
            .env("RESTIC_PASSWORD", &test_repo.password)
            .env("RESTIC_CACHE_DIR", &cache)
            .env("GOMAXPROCS", "1")
            .output()
            .expect("run restic");
        assert!(
            out.status.success(),
            "{label}: backup failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let lines = status_lines(&String::from_utf8_lossy(&out.stdout));
        let shown = track(&lines);
        let first_remaining = lines
            .iter()
            .position(|st| st.seconds_remaining.is_some_and(|s| s > 0))
            .unwrap_or(lines.len());
        let with_remaining = lines
            .iter()
            .filter(|st| st.seconds_remaining.is_some_and(|s| s > 0))
            .count();

        // (a) restic sends status lines we can parse.
        assert!(!lines.is_empty(), "{label}: no status lines");
        // The run reaches the finished scan and stays in it for a while: the checks below
        // compare real values.
        assert!(
            with_remaining >= MIN_LINES_WITH_SECONDS_REMAINING,
            "{label}: {with_remaining} of {} lines carry seconds_remaining",
            lines.len()
        );
        assert!(
            lines[first_remaining..]
                .iter()
                .any(|st| st.percent_done > 0.0 && st.percent_done < 1.0),
            "{label}: restic sends no percentage between 0 and 100 after the scan"
        );
        // (b) Before seconds_remaining: scanning without percentage.
        for p in &shown[..first_remaining] {
            assert_eq!(p.phase, RunProgressPhase::Scanning, "{label}: phase");
            assert_eq!(p.percent_done, 0.0, "{label}: percent while scanning");
        }
        // (c) From seconds_remaining on: scan finished, with restic's percentage, time left and speed.
        for (p, st) in shown[first_remaining..]
            .iter()
            .zip(&lines[first_remaining..])
        {
            assert_eq!(p.phase, RunProgressPhase::ScanFinished, "{label}: phase");
            assert_eq!(
                p.seconds_remaining,
                st.seconds_remaining.filter(|s| *s > 0),
                "{label}: time left follows restic"
            );
            let expected_speed = match st.seconds_remaining.filter(|s| *s > 0) {
                Some(sr) => {
                    let remaining = st
                        .total_bytes
                        .unwrap_or(0)
                        .saturating_sub(st.bytes_done.unwrap_or(0));
                    if remaining > 0 {
                        (remaining / sr).max(1)
                    } else {
                        0
                    }
                }
                None => 0,
            };
            assert_eq!(p.speed_bps, expected_speed, "{label}: speed after scan");
        }
        // (d) The shown percentage never falls, and it grows after the scan.
        assert_eq!(
            largest_drop(shown.iter().map(|p| p.percent_done)),
            0.0,
            "{label}: shown percentage fell"
        );
        assert!(
            shown.last().map(|p| p.percent_done) > Some(shown[first_remaining].percent_done),
            "{label}: the percentage grows after the scan"
        );
        // (e) The amount looked through is visible.
        assert!(
            shown.iter().any(|p| p.bytes_done > 0),
            "{label}: no amount looked through"
        );
    }
}
