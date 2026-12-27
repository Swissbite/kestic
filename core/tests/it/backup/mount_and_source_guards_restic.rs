// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Real-restic integration tests for mount preflight, repo-in-source, and one-file-system.

use crate::common;

use common::ResticRig;
use kestic_core::backup::{
    BackupExecutionContext, BackupRunError, SnapshotListAccess,
    build_backup_command_spec_with_home, exclude_file_path, execute_backup_dry_run_with,
    execute_backup_with_inspector, list_snapshots_for_backup,
};
use kestic_core::model::{
    Backup, Destination, ExcludeRules, RunStatus, Source, SourceIdentity, SourceKind,
};
use kestic_core::mount::{
    FakeMountInspector, FakeMountState, MountInspector, SourceMount, SourceMountState,
    SystemMountInspector, detect_source_with, mounts_below_source,
};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::command_kinds::{CommandContext, CommandKind, show_command};
use kestic_test_support::runtime_dir::private_runtime_dir;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use time::macros::datetime;

struct FixedMountinfo(String);

impl MountInspector for FixedMountinfo {
    fn read_mountinfo(&self) -> std::io::Result<String> {
        Ok(self.0.clone())
    }
    fn fs_uuid_for_device(&self, _: &str, _: &str) -> Option<(String, Option<String>)> {
        None
    }
}

fn write_spy_restic(dir: &Path, log_path: &Path, target_binary: Option<&Path>) -> PathBuf {
    let script = dir.join("spy-restic.sh");
    let delegate = match target_binary {
        Some(bin) => format!("exec \"{}\" \"$@\"\n", bin.display()),
        None => "exit 1\n".to_string(),
    };
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\n{}",
        log_path.display(),
        delegate
    );
    fs::write(&script, body).expect("write spy restic");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod spy");
    }
    script
}

type Fixture = (TempDir, ResticRig, Destination, Backup, Vec<String>);

fn backup_with(one_file_system: bool, source: &Path) -> Fixture {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
    let mut backup = Backup::new("OFS", Source::folder(source), dest.id.clone()).expect("backup");
    backup.excludes = ExcludeRules {
        one_file_system,
        ..ExcludeRules::default()
    };
    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &dir.path().join("state"),
        &rig.resolved,
        &rig.helper,
        None,
    )
    .expect("spec");
    let shown = spec.to_transparent_shell_command();
    let mut args = spec.subcommand_args;
    args.push(format!("shown:{shown}"));
    (dir, rig, dest, backup, args)
}

#[test]

fn ac_m2_09_5_empty_unmounted_drive_mountpoint_creates_zero_snapshots_and_runs_no_backup() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let cache_str = cache_dir.to_string_lossy().into_owned();
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let home_dir = dir.path().join("home");
        let empty_mnt = dir.path().join("mnt").join("external");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        fs::create_dir_all(&empty_mnt).expect("mkdir empty_mnt");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:30:00 UTC));
        let (dest, _repo_pw) = rig.local_repo("Local", &repo_dir);

        let spy_log = dir.path().join("spy-backup.log");
        let spy_bin = write_spy_restic(dir.path(), &spy_log, Some(&rig.resolved.binary));
        let spy_resolved = ResolvedRestic {
            binary: spy_bin,
            version: rig.resolved.version.clone(),
        };
        let spy_runtime = rig.runtime_with(&spy_resolved);

        let backup = Backup::new(
            "External Drive",
            Source::drive_with_identity(
                &empty_mnt,
                Some(SourceIdentity::FsUuid {
                    fs_uuid: "ext-uuid-5555".to_string(),
                }),
                None,
            ),
            dest.id.clone(),
        )
        .expect("backup");

        // Empty, unmounted mountpoint (mountinfo only lists `/` and `$HOME`).
        let inspector = FakeMountInspector::new(FakeMountState {
            mountinfo: format!(
                "25 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
                 26 25 259:3 / {} rw,relatime - ext4 /dev/nvme0n1p3 rw\n",
                home_dir.display()
            ),
            device_uuids: HashMap::new(),
            empty_dirs: HashMap::new(),
        });

        let err = execute_backup_with_inspector(
            &backup,
            &dest,
            &spy_runtime,
            &BackupExecutionContext {
                state_dir: &state_dir,
                home_dir: Some(&home_dir),
                inspector: &inspector,
                cancel: None,
                extra_env: &[],
            },
            |_| {},
        )
        .expect_err("empty unmounted drive must not execute backup");
        assert!(
            matches!(err, BackupRunError::SourceUnavailable(_)),
            "{label}: unexpected error: {err}"
        );
        assert!(
            !spy_log.exists(),
            "{label}: restic backup must not be invoked on unmounted empty mountpoint"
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
        .unwrap_or_else(|e| panic!("{label}: list snapshots failed: {e}"));
        assert!(
            snaps.is_empty(),
            "{label}: expected 0 snapshots, got {}",
            snaps.len()
        );
    }
}

#[test]
fn ac_m2_09_6_empty_folder_on_home_filesystem_runs_backup_normally() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let cache_dir = common::restic_cache_dir(dir.path());
        let cache_str = cache_dir.to_string_lossy().into_owned();
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        let home_dir = dir.path().join("home");
        let empty_folder = home_dir.join("EmptyFolder");
        fs::create_dir_all(&empty_folder).expect("mkdir empty_folder");

        let inspector = FakeMountInspector::new(FakeMountState {
            mountinfo: format!(
                "25 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
                 26 25 259:3 / {} rw,relatime - ext4 /dev/nvme0n1p3 rw\n",
                home_dir.display()
            ),
            device_uuids: HashMap::new(),
            empty_dirs: HashMap::new(),
        });

        let detected = detect_source_with(&empty_folder, Some(&home_dir), &inspector);
        assert_eq!(detected.kind, SourceKind::Folder, "{label}");
        assert_eq!(detected.identity, None, "{label}");

        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 13:00:00 UTC));
        let runtime = rig.runtime();

        let (dest, _repo_pw) = rig.local_repo("Local", &repo_dir);

        let backup = Backup::new("Empty Home Folder", detected, dest.id.clone()).expect("backup");
        let res = execute_backup_with_inspector(
            &backup,
            &dest,
            &runtime,
            &BackupExecutionContext {
                state_dir: &state_dir,
                home_dir: Some(&home_dir),
                inspector: &inspector,
                cancel: None,
                extra_env: &[],
            },
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: empty folder backup should succeed: {e}"));

        assert_eq!(res.exit_code, 0, "{label}");
        assert_eq!(res.presentation.status, RunStatus::Ok, "{label}");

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
        .unwrap_or_else(|e| panic!("{label}: list snapshots failed: {e}"));
        assert_eq!(
            snaps.len(),
            1,
            "{label}: expected 1 snapshot for empty SourceKind::Folder"
        );
    }
}

#[test]
fn ac_m6_46_1_own_repository_in_source_is_excluded_in_file_snapshot_and_command() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let repo_dir = home.join("Backups/repo");
    fs::create_dir_all(&home).expect("mkdir home");
    fs::write(home.join("notes.txt"), "important notes").expect("write notes");

    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, pw) = rig.local_repo("Local", &repo_dir);
    let backup = Backup::new("Home", Source::folder(&home), dest.id.clone()).expect("backup");

    let state_dir = dir.path().join("state");
    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &state_dir,
        &rig.resolved,
        &rig.helper,
        Some(&home),
    )
    .expect("command spec");

    let excl_path = exclude_file_path(&state_dir, &backup.id);
    let excl_contents = fs::read_to_string(&excl_path).expect("exclude file written");
    assert!(
        excl_contents.lines().any(|l| l == "$HOME/Backups/repo"),
        "(a) exclude file must contain own repo rule, got: {excl_contents:?}"
    );
    assert!(
        spec.subcommand_args.iter().any(|a| a == "--exclude-file"),
        "(a) backup command must pass --exclude-file: {:?}",
        spec.subcommand_args
    );

    let runtime = rig.runtime();
    let home_str = home.to_string_lossy().into_owned();
    let exec_res = execute_backup_with_inspector(
        &backup,
        &dest,
        &runtime,
        &BackupExecutionContext {
            state_dir: &state_dir,
            home_dir: Some(&home),
            inspector: &SystemMountInspector,
            cancel: None,
            extra_env: &[("HOME", &home_str)],
        },
        |_| {},
    )
    .expect("run backup");
    let snap_id = exec_res
        .stats
        .expect("stats")
        .snapshot_id
        .expect("snapshot id");

    let ls_out = Command::new(&rig.resolved.binary)
        .args(["-r", &repo_dir.to_string_lossy(), "ls", snap_id.as_str()])
        .env("RESTIC_PASSWORD", &pw)
        .env("RESTIC_CACHE_DIR", &rig.cache_dir)
        .output()
        .expect("restic ls");
    assert!(ls_out.status.success(), "restic ls failed");
    let ls_text = String::from_utf8_lossy(&ls_out.stdout);
    assert!(
        ls_text.contains("notes.txt"),
        "(b) snapshot should contain notes.txt: {ls_text}"
    );
    assert!(
        !ls_text.contains("Backups/repo"),
        "(b) snapshot must not contain any file from the repository: {ls_text}"
    );

    let shown = show_command(
        CommandKind::Backup,
        &CommandContext {
            destination: &dest,
            backup: Some(&backup),
            resolved: &rig.resolved,
            kestic_binary: &rig.helper,
            state_dir: &state_dir,
        },
    )
    .expect("show_command");
    assert!(
        shown.contains("--exclude-file") && shown.contains(excl_path.to_string_lossy().as_ref()),
        "(c) «Show Command» must reference the exclude file containing the rule: {shown}"
    );

    // AC-M6-46-1: user `!` negation rules (e.g. `!*`) must NOT re-include the own repository.
    let mut negated_backup =
        Backup::new("HomeNegated", Source::folder(&home), dest.id.clone()).expect("backup");
    negated_backup.excludes.lines = vec!["!*".to_string()];
    let neg_res = execute_backup_with_inspector(
        &negated_backup,
        &dest,
        &runtime,
        &BackupExecutionContext {
            state_dir: &state_dir,
            home_dir: Some(&home),
            inspector: &SystemMountInspector,
            cancel: None,
            extra_env: &[("HOME", &home_str)],
        },
        |_| {},
    )
    .expect("run negated backup");
    let neg_snap = neg_res.stats.expect("stats").snapshot_id.expect("snap id");
    let neg_ls = Command::new(&rig.resolved.binary)
        .args(["-r", &repo_dir.to_string_lossy(), "ls", neg_snap.as_str()])
        .env("RESTIC_PASSWORD", &pw)
        .env("RESTIC_CACHE_DIR", &rig.cache_dir)
        .output()
        .expect("restic ls");
    assert!(neg_ls.status.success(), "negated restic ls failed");
    let neg_ls_text = String::from_utf8_lossy(&neg_ls.stdout);
    assert!(
        !neg_ls_text.contains("Backups/repo"),
        "(b) snapshot with `!*` expert rule must still exclude own repository: {neg_ls_text}"
    );
}

/// AC-M6-47-1 (a), AC-M6-47-2 (a)(b) integration: restic takes `--one-file-system` on a temp
/// source, and the dry run carries the mount points below the source with the answer for the
/// option.
#[test]
fn ac_m6_47_2_dry_run_carries_mounts_for_the_option() {
    let src = TempDir::new().expect("source dir");
    fs::write(src.path().join("a.txt"), b"x").expect("write file");
    let real = fs::canonicalize(src.path()).expect("canonical source");
    let other = real.join("other");
    fs::create_dir(&other).expect("create other dir");
    let mountinfo = format!(
        "30 22 8:2 / {} rw - ext4 /dev/sda2 rw\n31 30 8:3 / {} rw - ext4 /dev/sdb1 rw\n",
        real.display(),
        other.display()
    );
    let inspector = FixedMountinfo(mountinfo);
    for flag in [false, true] {
        let (dir, rig, dest, backup, _) = backup_with(flag, src.path());
        let state = dir.path().join("state");
        let ctx = BackupExecutionContext {
            state_dir: &state,
            home_dir: None,
            inspector: &inspector,
            cancel: None,
            extra_env: &[],
        };
        let res = execute_backup_dry_run_with(&backup, &dest, &rig.runtime(), &ctx, |_| {})
            .expect("dry run");
        assert!(
            res.files.iter().any(|f| f.ends_with("a.txt")),
            "(a) restic accepts the call (option {flag}) and lists the file"
        );
        assert_eq!(
            res.mounts,
            vec![SourceMount {
                mount_point: other.to_string_lossy().into_owned(),
                will_be_backed_up: !flag,
                state: if flag {
                    SourceMountState::OnlyThisFileSystem
                } else {
                    SourceMountState::BackedUp
                },
            }],
            "(b) the mount below the source is listed, backed up only without the option"
        );
    }
}

/// AC-M6-47c-2 (a)(b)(c): real temp repo against restic 0.18.0 and current:
/// (a) a path below an excluded folder does not appear in `files` and its mount is `Excluded`;
/// (b) an empty, non-excluded mount folder is `BackedUp`;
/// (c) mounts with `CACHEDIR.TAG` (`--exclude-caches`) or `.nobackup` (`--exclude-if-present`)
/// are `Excluded`, and `--one-file-system` takes precedence over excluded.
#[test]
fn ac_m6_47c_2_dry_run_mount_states_with_real_restic() {
    for (label, restic_bin) in
        common::restic_binaries_all(common::VersionDependent::AcceptanceCriterion("AC-M6-47c-2"))
    {
        let src = TempDir::new().expect("source dir");
        let real = fs::canonicalize(src.path()).expect("canonical source");
        let excluded_parent = real.join("mounts");
        let excluded_mount = excluded_parent.join("nas");
        let empty_mount = real.join("empty_ok");
        let cache_mount = real.join("cache_mnt");
        let marker_mount = real.join("marker_mnt");
        fs::create_dir_all(&excluded_mount).expect("create excluded mount");
        fs::create_dir_all(&empty_mount).expect("create empty mount");
        fs::create_dir_all(&cache_mount).expect("create cache mount");
        fs::create_dir_all(&marker_mount).expect("create marker mount");

        fs::write(real.join("keep.txt"), b"keep").expect("write keep.txt");
        fs::write(excluded_mount.join("secret.txt"), b"skip").expect("write secret.txt");
        fs::write(
            cache_mount.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .expect("write CACHEDIR.TAG");
        fs::write(cache_mount.join("cached.bin"), b"cache").expect("write cached.bin");
        fs::write(marker_mount.join(".nobackup"), b"").expect("write .nobackup");
        fs::write(marker_mount.join("ignored.txt"), b"ignored").expect("write ignored.txt");

        let mountinfo = format!(
            "30 22 8:2 / {src} rw - ext4 /dev/sda2 rw\n\
             31 30 8:3 / {excl} rw - ext4 /dev/sdb1 rw\n\
             32 30 8:4 / {empty} rw - ext4 /dev/sdc1 rw\n\
             33 30 8:5 / {cache} rw - ext4 /dev/sdd1 rw\n\
             34 30 8:6 / {marker} rw - ext4 /dev/sde1 rw\n",
            src = real.display(),
            excl = excluded_mount.display(),
            empty = empty_mount.display(),
            cache = cache_mount.display(),
            marker = marker_mount.display(),
        );
        let inspector = FixedMountinfo(mountinfo);

        for one_fs in [false, true] {
            let dir = TempDir::new().expect("repo tempdir");
            let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
            let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
            let mut backup =
                Backup::new("Test", Source::folder(&real), dest.id.clone()).expect("backup");
            backup.excludes = ExcludeRules {
                folders: vec![excluded_parent.to_string_lossy().into_owned()],
                one_file_system: one_fs,
                exclude_caches: true,
                exclude_if_present: vec![".nobackup".to_string()],
                ..Default::default()
            };
            let state = dir.path().join("state");
            let ctx = BackupExecutionContext {
                state_dir: &state,
                home_dir: None,
                inspector: &inspector,
                cancel: None,
                extra_env: &[],
            };
            let res = execute_backup_dry_run_with(&backup, &dest, &rig.runtime(), &ctx, |_| {})
                .expect("dry run");

            assert!(
                !res.files.iter().any(|f| f.ends_with("secret.txt")),
                "{label} (one_fs={one_fs}): (a) path below excluded folder absent from files"
            );
            assert!(
                res.files.iter().any(|f| f.ends_with("keep.txt")),
                "{label} (one_fs={one_fs}): keep.txt included in files"
            );

            let state_of = |p: &Path| {
                let s = p.to_string_lossy();
                res.mounts
                    .iter()
                    .find(|m| m.mount_point == s.as_ref())
                    .map(|m| m.state)
            };

            if !one_fs {
                assert_eq!(
                    state_of(&excluded_mount),
                    Some(SourceMountState::Excluded),
                    "{label}: (a) mount under excluded folder is Excluded"
                );
                assert_eq!(
                    state_of(&empty_mount),
                    Some(SourceMountState::BackedUp),
                    "{label}: (b) empty non-excluded mount is BackedUp"
                );
                assert_eq!(
                    state_of(&cache_mount),
                    Some(SourceMountState::Excluded),
                    "{label}: (c) mount with CACHEDIR.TAG is Excluded"
                );
                assert_eq!(
                    state_of(&marker_mount),
                    Some(SourceMountState::Excluded),
                    "{label}: (c) mount with .nobackup is Excluded"
                );
            } else {
                for (name, p) in [
                    ("excluded_mount", &excluded_mount),
                    ("empty_mount", &empty_mount),
                    ("cache_mount", &cache_mount),
                    ("marker_mount", &marker_mount),
                ] {
                    assert_eq!(
                        state_of(p),
                        Some(SourceMountState::OnlyThisFileSystem),
                        "{label}: (c) --one-file-system takes precedence over excluded for {name}"
                    );
                }
            }
        }
    }
}

/// AC-M6-47c-2 (b)(c): symlinked ancestor of `backup.source.path`, symlinked `CACHEDIR.TAG`,
/// and nested same-device mount under another-device mount with `--one-file-system`.
#[test]
fn ac_m6_47c_2_symlinked_source_and_nested_mount_edge_cases() {
    for (label, restic_bin) in
        common::restic_binaries_all(common::VersionDependent::AcceptanceCriterion("AC-M6-47c-2"))
    {
        let sym_root = TempDir::new().expect("sym_root");
        let real_parent = sym_root.path().join("real_parent");
        let real_sub = real_parent.join("sub");
        let real_mnt = real_sub.join("mnt");
        fs::create_dir_all(&real_mnt).expect("real_mnt");
        fs::write(real_mnt.join("hello.txt"), b"hi").expect("hello.txt");
        let sym_parent = sym_root.path().join("sym_parent");
        symlink(&real_parent, &sym_parent).expect("symlink parent");
        let canonical_sub = fs::canonicalize(&real_sub).expect("canonical sub");
        let canonical_mnt = fs::canonicalize(&real_mnt).expect("canonical mnt");
        let sym_mountinfo = format!(
            "30 22 8:2 / {src} rw - ext4 /dev/sda2 rw\n\
             31 30 8:3 / {mnt} rw - ext4 /dev/sdb1 rw\n",
            src = canonical_sub.display(),
            mnt = canonical_mnt.display(),
        );
        let sym_inspector = FixedMountinfo(sym_mountinfo);
        let dir = TempDir::new().expect("sym repo tempdir");
        let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
        let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
        let backup = Backup::new(
            "SymTest",
            Source::folder(sym_parent.join("sub")),
            dest.id.clone(),
        )
        .expect("sym backup");
        let state = dir.path().join("state");
        let ctx = BackupExecutionContext {
            state_dir: &state,
            home_dir: None,
            inspector: &sym_inspector,
            cancel: None,
            extra_env: &[],
        };
        let sym_res = execute_backup_dry_run_with(&backup, &dest, &rig.runtime(), &ctx, |_| {})
            .expect("sym dry run");
        assert_eq!(
            sym_res.mounts.first().map(|m| m.state),
            Some(SourceMountState::BackedUp),
            "{label}: mount under symlinked source parent is BackedUp"
        );

        // Symlinked CACHEDIR.TAG inside a mount point with exclude_caches = true.
        let sym_cache_mnt = real_sub.join("sym_cache");
        let real_tag = sym_root.path().join("real_tag");
        fs::create_dir_all(&sym_cache_mnt).expect("sym_cache_mnt");
        fs::write(&real_tag, b"Signature: 8a477f597d28d172789f06886806bc55\n").expect("real_tag");
        symlink(&real_tag, sym_cache_mnt.join("CACHEDIR.TAG")).expect("symlink CACHEDIR.TAG");
        fs::write(sym_cache_mnt.join("ignored.bin"), b"skip").expect("ignored.bin");
        let canonical_sym_cache = fs::canonicalize(&sym_cache_mnt).expect("canonical sym_cache");
        let sym_cache_mi = format!(
            "30 22 8:2 / {src} rw - ext4 /dev/sda2 rw\n\
             31 30 8:3 / {mnt} rw - ext4 /dev/sdb1 rw\n",
            src = canonical_sub.display(),
            mnt = canonical_sym_cache.display(),
        );
        let sym_cache_inspector = FixedMountinfo(sym_cache_mi);
        let mut sym_cache_backup =
            Backup::new("SymCache", Source::folder(&real_sub), dest.id.clone()).expect("backup");
        sym_cache_backup.excludes.exclude_caches = true;
        let sym_cache_ctx = BackupExecutionContext {
            state_dir: &state,
            home_dir: None,
            inspector: &sym_cache_inspector,
            cancel: None,
            extra_env: &[],
        };
        let sym_cache_res = execute_backup_dry_run_with(
            &sym_cache_backup,
            &dest,
            &rig.runtime(),
            &sym_cache_ctx,
            |_| {},
        )
        .expect("sym cache dry run");
        assert_eq!(
            sym_cache_res.mounts.first().map(|m| m.state),
            Some(SourceMountState::Excluded),
            "{label}: mount with symlinked CACHEDIR.TAG is Excluded"
        );
    }

    // Nested same-device mount inside another-device mount under --one-file-system.
    let nested_mi = "\
30 22 8:2 / /src rw - ext4 /dev/sda2 rw
31 30 8:3 / /src/other rw - ext4 /dev/sdb1 rw
32 31 8:2 /bind /src/other/bind rw - ext4 /dev/sda2 rw
";
    let nested_mounts = mounts_below_source(Path::new("/src"), nested_mi, true);
    let nested_derived = kestic_core::backup::derive_mount_states(
        &nested_mounts,
        &[],
        &[],
        &ExcludeRules {
            one_file_system: true,
            ..Default::default()
        },
    );
    assert_eq!(
        nested_derived
            .iter()
            .find(|m| m.mount_point == "/src/other/bind")
            .map(|m| m.state),
        Some(SourceMountState::OnlyThisFileSystem),
        "nested same-device mount under blocked other-device mount is OnlyThisFileSystem"
    );
}
