// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure unit/fake-mount tests for drive preflight, nested sources, repo-in-source, and one-file-system.

use crate::common;

use kestic_core::backup::{
    BackupExecutionContext, BackupRunError, build_backup_command_spec_with_home,
    check_source_available_with, exclude_file_path, execute_backup_with_inspector,
    write_exclude_file_for_destination,
};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::excludes::form::ExcludeForm;
use kestic_core::excludes::{
    find_other_repositories_in_source, onboarding_default_excludes, own_repository_exclude_rule,
};
use kestic_core::model::{
    Backup, Destination, DestinationKind, ExcludeRules, NestedRelationship, Source, SourceIdentity,
    SourceKind, check_nested_sources_for_candidate, find_nested_source_warnings,
};
use kestic_core::mount::{
    FakeMountInspector, FakeMountState, SourceCheckResult, check_source_status_with,
    detect_source_with, mounts_below_source, read_mountinfo_lossy,
};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::ResticRuntime;
use kestic_test_support::config::load_config;
use kestic_test_support::gui::run_with_temp_home;
use kestic_test_support::tools::write_executable;
use semver::Version;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use time::macros::datetime;

const MOUNTINFO: &str = "\
22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
30 22 8:2 / /home/u rw,relatime shared:2 - ext4 /dev/sda2 rw
31 30 8:3 / /home/u/Data\\040Disk rw,relatime shared:3 - ext4 /dev/sdb1 rw
32 31 0:40 / /home/u/Data\\040Disk/inner rw,relatime shared:4 - tmpfs tmpfs rw
33 30 0:41 / /home/u/Data\\040Disk/inner rw,relatime shared:5 - tmpfs tmpfs rw
34 22 8:4 / /homestead rw,relatime shared:6 - ext4 /dev/sdc1 rw
";

fn write_spy_restic(dir: &Path, log_path: &Path, target_binary: Option<&Path>) -> PathBuf {
    let script_path = dir.join("restic-spy");
    let body = match target_binary {
        Some(bin) => format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nexec \"{}\" \"$@\"\n",
            log_path.display(),
            bin.display(),
        ),
        None => format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            log_path.display(),
        ),
    };
    write_executable(&script_path, &body);
    script_path
}

fn pure_command_args_with(one_file_system: bool, source: &Path) -> (TempDir, Backup, Vec<String>) {
    let dir = TempDir::new().expect("tempdir");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("OFS", Source::folder(source), dest.id.clone()).expect("backup");
    backup.excludes = ExcludeRules {
        one_file_system,
        ..ExcludeRules::default()
    };
    let resolved = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: semver::Version::new(0, 18, 1),
    };
    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &dir.path().join("state"),
        &resolved,
        Path::new("/usr/bin/kestic"),
        None,
    )
    .expect("spec");
    let shown = spec.to_transparent_shell_command();
    let mut args = spec.subcommand_args;
    args.push(format!("shown:{shown}"));
    (dir, backup, args)
}

fn base_mountinfo(home_mount: &Path) -> String {
    format!(
        "25 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
         26 25 259:3 / {} rw,relatime shared:2 - ext4 /dev/nvme0n1p3 rw\n",
        home_mount.display()
    )
}

#[test]
fn ac_m2_09_3_detects_block_drive_and_subfolder_with_fs_uuid() {
    let home = PathBuf::from("/home/david");
    let mut mountinfo = base_mountinfo(&home);
    mountinfo.push_str(
        "101 25 8:17 / /media/david/BackupDrive rw,nosuid,nodev - ext4 /dev/sdb1 rw\n\
         102 26 8:33 / /home/david/Extern rw,nosuid,nodev - btrfs /dev/sdc1 rw\n",
    );

    let mut device_uuids = HashMap::new();
    device_uuids.insert(
        "/dev/sdb1".to_string(),
        (
            "1111-2222-3333-4444".to_string(),
            Some("MyPassport".to_string()),
        ),
    );
    device_uuids.insert(
        "/dev/sdc1".to_string(),
        ("aaaa-bbbb-cccc-dddd".to_string(), None),
    );

    let inspector = FakeMountInspector::new(FakeMountState {
        mountinfo,
        device_uuids,
        empty_dirs: HashMap::new(),
    });

    // Mountpoint itself -> Drive with FS-UUID + label.
    let drive_root = detect_source_with(
        Path::new("/media/david/BackupDrive"),
        Some(&home),
        &inspector,
    );
    assert_eq!(drive_root.kind, SourceKind::Drive);
    assert_eq!(
        drive_root.identity,
        Some(SourceIdentity::FsUuid {
            fs_uuid: "1111-2222-3333-4444".to_string(),
        })
    );
    assert_eq!(drive_root.drive_label.as_deref(), Some("MyPassport"));

    // Subfolder inside the mounted drive -> still detected as Drive with the device's FS-UUID.
    let drive_sub = detect_source_with(
        Path::new("/media/david/BackupDrive/Fotos/2026"),
        Some(&home),
        &inspector,
    );
    assert_eq!(drive_sub.kind, SourceKind::Drive);
    assert_eq!(
        drive_sub.identity,
        Some(SourceIdentity::FsUuid {
            fs_uuid: "1111-2222-3333-4444".to_string(),
        })
    );

    // Nested mountpoint inside $HOME -> Drive, not Folder.
    let nested_drive = detect_source_with(
        Path::new("/home/david/Extern/Archiv"),
        Some(&home),
        &inspector,
    );
    assert_eq!(nested_drive.kind, SourceKind::Drive);
    assert_eq!(
        nested_drive.identity,
        Some(SourceIdentity::FsUuid {
            fs_uuid: "aaaa-bbbb-cccc-dddd".to_string(),
        })
    );

    // Regular folder on $HOME or / -> Folder with no drive identity.
    let home_folder =
        detect_source_with(Path::new("/home/david/Dokumente"), Some(&home), &inspector);
    assert_eq!(home_folder.kind, SourceKind::Folder);
    assert_eq!(home_folder.identity, None);

    let root_folder = detect_source_with(Path::new("/etc/kestic"), Some(&home), &inspector);
    assert_eq!(root_folder.kind, SourceKind::Folder);
    assert_eq!(root_folder.identity, None);
}

#[test]
fn ac_m2_09_7_detects_uuidless_filesystems_using_mount_source_and_fs_type() {
    let home = PathBuf::from("/home/david");
    let mut mountinfo = base_mountinfo(&home);
    mountinfo.push_str(
        "110 25 0:45 / /mnt/nas-fotos rw,relatime - nfs4 nas:/fotos rw,vers=4.2\n\
         111 25 0:46 / /mnt/remote-ssh rw,nosuid,nodev - fuse.sshfs alice@server:/data rw\n\
         112 25 0:47 / /mnt/ramdisk rw,nosuid,nodev - tmpfs tmpfs rw,size=512M\n",
    );

    // No UUID entries for non-block filesystems.
    let inspector = FakeMountInspector::new(FakeMountState {
        mountinfo,
        device_uuids: HashMap::new(),
        empty_dirs: HashMap::new(),
    });

    let nfs = detect_source_with(Path::new("/mnt/nas-fotos"), Some(&home), &inspector);
    assert_eq!(nfs.kind, SourceKind::Drive);
    assert_eq!(
        nfs.identity,
        Some(SourceIdentity::MountSource {
            mount_source: "nas:/fotos".to_string(),
            fs_type: "nfs4".to_string(),
        })
    );
    assert_eq!(nfs.drive_label, None);

    let nfs_sub = detect_source_with(
        Path::new("/mnt/nas-fotos/2026/raw"),
        Some(&home),
        &inspector,
    );
    assert_eq!(nfs_sub.kind, SourceKind::Drive);
    assert_eq!(
        nfs_sub.identity,
        Some(SourceIdentity::MountSource {
            mount_source: "nas:/fotos".to_string(),
            fs_type: "nfs4".to_string(),
        })
    );

    let sshfs = detect_source_with(Path::new("/mnt/remote-ssh"), Some(&home), &inspector);
    assert_eq!(sshfs.kind, SourceKind::Drive);
    assert_eq!(
        sshfs.identity,
        Some(SourceIdentity::MountSource {
            mount_source: "alice@server:/data".to_string(),
            fs_type: "fuse.sshfs".to_string(),
        })
    );

    let ramdisk = detect_source_with(Path::new("/mnt/ramdisk"), Some(&home), &inspector);
    assert_eq!(ramdisk.kind, SourceKind::Drive);
    assert_eq!(
        ramdisk.identity,
        Some(SourceIdentity::MountSource {
            mount_source: "tmpfs".to_string(),
            fs_type: "tmpfs".to_string(),
        })
    );
}

struct PreflightTestHarness<'a> {
    dest: &'a Destination,
    runtime: &'a ResticRuntime<'a>,
    state_dir: &'a Path,
    home_dir: &'a Path,
    spy_log: &'a Path,
}

impl PreflightTestHarness<'_> {
    fn assert_blocked(
        &self,
        backup: &Backup,
        inspector: &FakeMountInspector,
        expected: &SourceCheckResult,
    ) {
        assert_eq!(
            check_source_status_with(backup, Some(self.home_dir), inspector),
            *expected
        );
        let err = execute_backup_with_inspector(
            backup,
            self.dest,
            self.runtime,
            &BackupExecutionContext {
                state_dir: self.state_dir,
                home_dir: Some(self.home_dir),
                inspector,
                cancel: None,
                extra_env: &[],
            },
            |_| {},
        )
        .expect_err("drive preflight must block backup execution");
        assert_eq!(
            err.to_string(),
            BackupRunError::SourceUnavailable(expected.clone()).to_string()
        );
        assert!(
            matches!(err, BackupRunError::SourceUnavailable(ref got) if got == expected),
            "unexpected error: {err:?}"
        );
        assert!(
            !self.spy_log.exists(),
            "restic must not be invoked when preflight returns {expected:?}"
        );
    }
}

fn verify_drive_mismatch_cases(
    harness: &PreflightTestHarness<'_>,
    backup_uuid: &Backup,
    backup_nfs: &Backup,
    mount_uuid: &Path,
    mount_nfs: &Path,
) {
    // Case (b1): Different FS-UUID mounted at the same mountpoint.
    let mut wrong_uuid_devices = HashMap::new();
    wrong_uuid_devices.insert(
        "/dev/sdb1".to_string(),
        (
            "different-uuid-9999".to_string(),
            Some("OtherUSB".to_string()),
        ),
    );
    let wrong_uuid_inspector = FakeMountInspector::new(FakeMountState {
        mountinfo: format!(
            "{}101 25 8:17 / {} rw,nosuid,nodev - ext4 /dev/sdb1 rw\n",
            base_mountinfo(harness.home_dir),
            mount_uuid.display()
        ),
        device_uuids: wrong_uuid_devices,
        empty_dirs: HashMap::new(),
    });
    harness.assert_blocked(
        backup_uuid,
        &wrong_uuid_inspector,
        &SourceCheckResult::DriveMismatch,
    );

    // Case (b2): Different mount_source or different fs_type on UUID-less mount.
    let wrong_source_inspector = FakeMountInspector::new(FakeMountState {
        mountinfo: format!(
            "{}110 25 0:45 / {} rw,relatime - nfs4 nas:/musik rw\n",
            base_mountinfo(harness.home_dir),
            mount_nfs.display()
        ),
        device_uuids: HashMap::new(),
        empty_dirs: HashMap::new(),
    });
    harness.assert_blocked(
        backup_nfs,
        &wrong_source_inspector,
        &SourceCheckResult::DriveMismatch,
    );

    let wrong_fstype_inspector = FakeMountInspector::new(FakeMountState {
        mountinfo: format!(
            "{}110 25 0:45 / {} rw,relatime - cifs nas:/fotos rw\n",
            base_mountinfo(harness.home_dir),
            mount_nfs.display()
        ),
        device_uuids: HashMap::new(),
        empty_dirs: HashMap::new(),
    });
    harness.assert_blocked(
        backup_nfs,
        &wrong_fstype_inspector,
        &SourceCheckResult::DriveMismatch,
    );
}

#[test]
fn ac_m2_09_4_drive_preflight_blocks_manual_run_with_zero_restic_invocations() {
    let dir = TempDir::new().expect("tempdir");
    let home_dir = dir.path().join("home");
    let mount_uuid = dir.path().join("mnt-uuid");
    let mount_nfs = dir.path().join("mnt-nfs");
    let repo_dir = dir.path().join("repo");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(&home_dir).expect("mkdir home");
    fs::create_dir_all(&mount_uuid).expect("mkdir mount_uuid");
    fs::create_dir_all(&mount_nfs).expect("mkdir mount_nfs");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    // Put a file inside both mountpoints initially so case (a) and (b) test mount/identity, not emptiness.
    fs::write(mount_uuid.join("data.txt"), b"payload").expect("write data");
    fs::write(mount_nfs.join("photo.jpg"), b"jpg").expect("write photo");

    let spy_log = dir.path().join("restic-invocations.log");
    let spy_bin = write_spy_restic(dir.path(), &spy_log, None);
    let resolved = ResolvedRestic {
        binary: spy_bin,
        version: Version::new(0, 18, 0),
    };
    let store = kestic_core::secrets::InMemorySecretStore::default();
    let env = common::TempResticEnv::new(dir.path(), datetime!(2026-12-01 12:00:00 UTC));
    let runtime = env.runtime(&resolved, &store);

    let dest = Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");

    let backup_uuid = Backup::new(
        "USB Drive",
        Source::drive_with_identity(
            &mount_uuid,
            Some(SourceIdentity::FsUuid {
                fs_uuid: "expected-uuid-1111".to_string(),
            }),
            Some("BackupUSB".to_string()),
        ),
        dest.id.clone(),
    )
    .expect("backup uuid");

    let backup_nfs = Backup::new(
        "NAS Photos",
        Source::drive_with_identity(
            &mount_nfs,
            Some(SourceIdentity::MountSource {
                mount_source: "nas:/fotos".to_string(),
                fs_type: "nfs4".to_string(),
            }),
            None,
        ),
        dest.id.clone(),
    )
    .expect("backup nfs");

    let harness = PreflightTestHarness {
        dest: &dest,
        runtime: &runtime,
        state_dir: &state_dir,
        home_dir: &home_dir,
        spy_log: &spy_log,
    };

    // Case (a): Drive not mounted (mountpoint falls back to `/` in mountinfo).
    let unmounted_inspector = FakeMountInspector::new(FakeMountState {
        mountinfo: format!(
            "25 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n\
             26 25 259:3 / {} rw,relatime - ext4 /dev/nvme0n1p3 rw\n",
            home_dir.display()
        ),
        device_uuids: HashMap::new(),
        empty_dirs: HashMap::new(),
    });
    let err_a = check_source_available_with(&backup_uuid, Some(&home_dir), &unmounted_inspector)
        .expect_err("unmounted drive must fail check");
    assert!(
        matches!(
            err_a,
            BackupRunError::SourceUnavailable(SourceCheckResult::DriveNotMounted)
        ),
        "unexpected error: {err_a:?}"
    );
    harness.assert_blocked(
        &backup_uuid,
        &unmounted_inspector,
        &SourceCheckResult::DriveNotMounted,
    );

    verify_drive_mismatch_cases(&harness, &backup_uuid, &backup_nfs, &mount_uuid, &mount_nfs);

    // Case (c): Drive mounted with matching FS-UUID, but mountpoint directory is empty.
    fs::remove_file(mount_uuid.join("data.txt")).expect("remove file to make mountpoint empty");
    let mut matching_uuid_devices = HashMap::new();
    matching_uuid_devices.insert(
        "/dev/sdb1".to_string(),
        (
            "expected-uuid-1111".to_string(),
            Some("BackupUSB".to_string()),
        ),
    );
    let empty_drive_inspector = FakeMountInspector::new(FakeMountState {
        mountinfo: format!(
            "{}101 25 8:17 / {} rw,nosuid,nodev - ext4 /dev/sdb1 rw\n",
            base_mountinfo(&home_dir),
            mount_uuid.display()
        ),
        device_uuids: matching_uuid_devices,
        empty_dirs: HashMap::new(),
    });
    harness.assert_blocked(
        &backup_uuid,
        &empty_drive_inspector,
        &SourceCheckResult::DriveEmpty,
    );
}

#[test]
fn ac_m2_10_1_nested_sources_on_same_destination_warn_and_allow_saving() {
    let dir = TempDir::new().expect("tempdir");
    let config_path = dir.path().join("config.toml");

    let dest_z = Destination::new(
        "Ziel Z",
        DestinationKind::Local {
            path: dir.path().join("repo-z"),
        },
    )
    .expect("dest z");

    let backup_home =
        Backup::new("Home", Source::folder("/home/david"), dest_z.id.clone()).expect("home");

    // Pre-save candidate check when creating `/home/david/Bilder` on Ziel Z.
    let candidate_conflicts = check_nested_sources_for_candidate(
        None,
        Path::new("/home/david/Bilder"),
        &dest_z.id,
        std::slice::from_ref(&backup_home),
    );
    assert_eq!(candidate_conflicts.len(), 1);
    assert_eq!(candidate_conflicts[0].other_backup_id, backup_home.id);
    assert_eq!(candidate_conflicts[0].other_backup_name, "Home");
    assert_eq!(
        candidate_conflicts[0].other_source_path,
        PathBuf::from("/home/david")
    );
    assert_eq!(
        candidate_conflicts[0].relationship,
        NestedRelationship::ContainedIn
    );

    let backup_pictures = Backup::new(
        "Bilder",
        Source::folder("/home/david/Bilder"),
        dest_z.id.clone(),
    )
    .expect("pictures");

    // Config validation and saving must remain allowed (`AC-M2-10-1`).
    let config = AppConfig {
        destinations: vec![dest_z],
        backups: vec![backup_home.clone(), backup_pictures.clone()],
        ..AppConfig::default()
    };
    config
        .validate()
        .expect("nested sources config must validate");
    save_config(&config_path, &config).expect("nested sources config must save");
    let loaded = load_config(&config_path).expect("load saved config");
    assert_eq!(loaded.backups.len(), 2);

    // Bidirectional warnings mention both backups and paths.
    let warnings = find_nested_source_warnings(&loaded.backups);
    assert_eq!(warnings.len(), 2);

    let pic_warns = warnings
        .get(&backup_pictures.id)
        .expect("Bilder backup should have nested warning");
    assert_eq!(pic_warns.len(), 1);
    assert_eq!(pic_warns[0].other_backup_id, backup_home.id);
    assert_eq!(pic_warns[0].other_source_path, PathBuf::from("/home/david"));
    assert_eq!(pic_warns[0].relationship, NestedRelationship::ContainedIn);

    let home_warns = warnings
        .get(&backup_home.id)
        .expect("Home backup should have nested warning");
    assert_eq!(home_warns.len(), 1);
    assert_eq!(home_warns[0].other_backup_id, backup_pictures.id);
    assert_eq!(
        home_warns[0].other_source_path,
        PathBuf::from("/home/david/Bilder")
    );
    assert_eq!(home_warns[0].relationship, NestedRelationship::Contains);
}

#[test]
fn ac_m2_10_2_nested_sources_on_different_destinations_produce_no_warning() {
    let dest_a = Destination::new(
        "Ziel A",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo-a"),
        },
    )
    .expect("dest a");
    let dest_b = Destination::new(
        "Ziel B",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo-b"),
        },
    )
    .expect("dest b");

    let backup_home = Backup::new("Home", Source::folder("/home/david"), dest_a.id).expect("home");
    let backup_pictures = Backup::new(
        "Bilder",
        Source::folder("/home/david/Bilder"),
        dest_b.id.clone(),
    )
    .expect("pictures");

    let candidate_conflicts = check_nested_sources_for_candidate(
        None,
        Path::new("/home/david/Bilder"),
        &dest_b.id,
        std::slice::from_ref(&backup_home),
    );
    assert!(candidate_conflicts.is_empty());

    let warnings = find_nested_source_warnings(&[backup_home, backup_pictures]);
    assert!(warnings.is_empty());
}

#[test]
fn ac_m2_10_3_component_wise_comparison_does_not_warn_on_prefix_siblings() {
    let dest_z = Destination::new(
        "Ziel Z",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo-z"),
        },
    )
    .expect("dest z");

    let backup_foto =
        Backup::new("Foto", Source::folder("/data/foto"), dest_z.id.clone()).expect("foto");
    let backup_fotos =
        Backup::new("Fotos", Source::folder("/data/fotos"), dest_z.id.clone()).expect("fotos");

    let candidate_conflicts = check_nested_sources_for_candidate(
        None,
        Path::new("/data/fotos"),
        &dest_z.id,
        std::slice::from_ref(&backup_foto),
    );
    assert!(
        candidate_conflicts.is_empty(),
        "/data/foto and /data/fotos must not conflict"
    );

    let warnings = find_nested_source_warnings(&[backup_foto, backup_fotos]);
    assert!(
        warnings.is_empty(),
        "component-wise matching must not emit warning for /data/foto vs /data/fotos"
    );
}

/// AC-M6-46-2 (c): The automatic own-repository exclude rule is written into the generated
/// exclude file (even with empty user rules and after user `!` negations), and is not persisted
/// in `Backup.excludes` or returned by `ExcludeForm::to_rules`.
#[test]
fn ac_m6_46_2_auto_exclude_not_in_saved_rules() {
    run_with_temp_home(
        "ac_m6_46_2_auto_exclude_not_in_saved_rules",
        "KESTIC_M6_46_2_INNER",
        auto_exclude_not_in_saved_rules,
    );
}

fn auto_exclude_not_in_saved_rules(root: &Path) {
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME set by run_with_temp_home"));
    let repo_dir = home.join("Backups/repo");
    let state_dir = root.join("state");
    let direct_state_dir = root.join("state-direct");
    let config_path = root.join("config.toml");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: repo_dir.clone(),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("Home", Source::folder(&home), dest.id.clone()).expect("backup");
    let resolved = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: Version::new(0, 18, 1),
    };

    let auto_rule =
        own_repository_exclude_rule(&backup.source.path, &dest, Some(&home)).expect("auto rule");
    assert_eq!(auto_rule, "$HOME/Backups/repo");

    // Empty user rules: --exclude-file is still passed and contains the auto rule.
    let spec_empty = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &state_dir,
        &resolved,
        Path::new("/usr/bin/kestic"),
        Some(&home),
    )
    .expect("build spec with empty rules");
    let exclude_path = exclude_file_path(&state_dir, &backup.id);
    let exclude_path_str = exclude_path.to_string_lossy().into_owned();
    assert!(
        spec_empty
            .subcommand_args
            .windows(2)
            .any(|w| w[0] == "--exclude-file" && w[1] == exclude_path_str),
        "(c) command spec must pass consecutive --exclude-file {exclude_path_str}: {:?}",
        spec_empty.subcommand_args
    );
    let empty_contents = fs::read_to_string(&exclude_path).expect("read generated exclude file");
    assert_eq!(
        empty_contents,
        format!("{auto_rule}\n"),
        "(c) empty user rules must still write auto rule to exclude file"
    );

    // Non-empty user rules including `!*`: auto rule is emitted last so negation cannot override it.
    let user_folder = "$HOME/Downloads".to_string();
    let user_negation = "!*".to_string();
    backup.excludes.folders.push(user_folder.clone());
    backup.excludes.lines.push(user_negation.clone());

    build_backup_command_spec_with_home(
        &backup,
        &dest,
        &state_dir,
        &resolved,
        Path::new("/usr/bin/kestic"),
        Some(&home),
    )
    .expect("build spec with user rules");
    let user_contents = fs::read_to_string(&exclude_path).expect("read updated exclude file");
    let user_lines: Vec<&str> = user_contents
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(
        user_lines,
        vec![
            user_folder.as_str(),
            user_negation.as_str(),
            auto_rule.as_str()
        ],
        "(c) auto rule must be emitted last after user rules and negations"
    );

    // Direct write_exclude_file_for_destination uses the isolated child HOME.
    let direct_path = write_exclude_file_for_destination(&direct_state_dir, &backup, Some(&dest))
        .expect("write exclude file for destination");
    let direct_contents = fs::read_to_string(&direct_path).expect("read direct exclude file");
    let direct_lines: Vec<&str> = direct_contents
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(
        direct_lines,
        vec![
            user_folder.as_str(),
            user_negation.as_str(),
            auto_rule.as_str()
        ],
        "(c) write_exclude_file_for_destination must write $HOME/Backups/repo last"
    );

    // Persist and reload config: auto rule is absent from raw TOML, reloaded Backup.excludes,
    // and ExcludeForm round-trip (while user rules are preserved).
    let config = AppConfig {
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&config_path, &config).expect("save config");
    let raw_toml = fs::read_to_string(&config_path).expect("read raw config TOML");
    assert!(
        !raw_toml.contains(&auto_rule),
        "(c) raw config TOML must not persist auto rule `{auto_rule}`:\n{raw_toml}"
    );

    let reloaded = load_config(&config_path).expect("reload config");
    assert_eq!(reloaded.backups.len(), 1);
    let reloaded_excludes = &reloaded.backups[0].excludes;
    let expanded_repo = repo_dir.to_string_lossy().into_owned();
    assert_eq!(
        reloaded_excludes.folders,
        vec![user_folder],
        "(c) reloaded folders must retain only user rules"
    );
    assert_eq!(
        reloaded_excludes.lines,
        vec![user_negation],
        "(c) reloaded lines must retain only user rules"
    );
    assert!(!reloaded_excludes.folders.contains(&auto_rule));
    assert!(!reloaded_excludes.folders.contains(&expanded_repo));
    assert!(!reloaded_excludes.lines.contains(&auto_rule));
    assert!(!reloaded_excludes.lines.contains(&expanded_repo));

    let form_rules = ExcludeForm::from_rules(reloaded_excludes).to_rules();
    assert_eq!(form_rules, *reloaded_excludes);
    assert!(!form_rules.folders.contains(&auto_rule));
    assert!(!form_rules.folders.contains(&expanded_repo));
    assert!(!form_rules.lines.contains(&auto_rule));
    assert!(!form_rules.lines.contains(&expanded_repo));
}

/// AC-M6-46-3: Given the source contains the repository of another local Kestic destination,
/// (a) a warning with that destination is returned, and (b) adding its normalized rule to
/// `ExcludeRules::folders` clears the warning.
#[test]
fn ac_m6_46_3_other_local_destination_warning_and_one_click_exclude() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let own_repo = dir.path().join("external/own-repo");
    let other_repo = home.join("OtherBackups/repo");
    fs::create_dir_all(&own_repo).expect("mkdir own");
    fs::create_dir_all(&other_repo).expect("mkdir other");

    let own_dest = Destination::new("External", DestinationKind::Local { path: own_repo }).unwrap();
    let other_dest =
        Destination::new("Other Local", DestinationKind::Local { path: other_repo }).unwrap();
    let destinations = vec![own_dest.clone(), other_dest.clone()];

    let mut rules = ExcludeRules::default();
    let matches = find_other_repositories_in_source(
        &home,
        Some(&own_dest.id),
        &destinations,
        Some(&rules),
        Some(&home),
    );
    assert_eq!(matches.len(), 1, "(a) expected one other-repo warning");
    assert_eq!(matches[0].destination_id, other_dest.id);
    assert_eq!(matches[0].destination_name, "Other Local");
    assert_eq!(matches[0].normalized_rule, "$HOME/OtherBackups/repo");

    // (b) One-click exclude adds normalized_rule to user folders and clears the warning.
    rules.folders.push(matches[0].normalized_rule.clone());
    let after = find_other_repositories_in_source(
        &home,
        Some(&own_dest.id),
        &destinations,
        Some(&rules),
        Some(&home),
    );
    assert!(
        after.is_empty(),
        "(b) warning must clear after adding rule: {after:?}"
    );
}

/// AC-M6-46-4: (a) Paths with symlinks and `..` are resolved with the same boundaries as restore
/// target checking; (b) network destinations are not checked.
#[test]
fn ac_m6_46_4_symlinks_dotdot_boundaries_and_network_destinations() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let real_src = root.join("real_src");
    let real_sub = real_src.join("sub");
    let real_repo = real_sub.join("repo");
    let outside = root.join("outside_repo");
    fs::create_dir_all(&real_repo).expect("mkdir real_repo");
    fs::create_dir_all(&outside).expect("mkdir outside");

    // Symlink inside real_src pointing outside: resolved repo is outside real_src -> NOT inside.
    let link_outside = real_src.join("link_out");
    symlink(&outside, &link_outside).expect("symlink out");
    // Symlink to real_src itself.
    let link_src = root.join("link_src");
    symlink(&real_src, &link_src).expect("symlink src");
    // Symlink inside real_src pointing to sub.
    let link_sub = real_src.join("link_sub");
    symlink(&real_sub, &link_sub).expect("symlink sub");

    let dest_real = Destination::new("Real", DestinationKind::Local { path: real_repo }).unwrap();
    let dest_dotdot = Destination::new(
        "DotDot",
        DestinationKind::Local {
            path: real_sub.join("../sub/repo"),
        },
    )
    .unwrap();
    let dest_via_link = Destination::new(
        "ViaLink",
        DestinationKind::Local {
            path: link_sub.join("repo"),
        },
    )
    .unwrap();
    let dest_out_link = Destination::new(
        "OutLink",
        DestinationKind::Local {
            path: link_outside.clone(),
        },
    )
    .unwrap();
    let dest_net = Destination::new(
        "REST",
        DestinationKind::Rest {
            url: "https://backup.example.org/repo".to_string(),
            username: None,
        },
    )
    .unwrap();

    // (a) Table of symlink and `..` boundary checks.
    assert!(
        own_repository_exclude_rule(&real_src, &dest_dotdot, None).is_some(),
        "(a) `..` path inside source must match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_via_link, None).is_some(),
        "(a) symlink inside source pointing inside source must match"
    );
    assert!(
        own_repository_exclude_rule(&link_src, &dest_real, None).is_some(),
        "(a) symlinked source containing real repo must match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_out_link, None).is_none(),
        "(a) symlink inside source pointing outside must NOT match"
    );

    // (a) Non-existent segments before `..` must still resolve symlinks and `..` boundaries.
    let dest_link_src_missing_dotdot = Destination::new(
        "LinkSrcMissingDotDot",
        DestinationKind::Local {
            path: link_src.join("missing/../sub/repo"),
        },
    )
    .unwrap();
    let dest_out_link_missing_dotdot = Destination::new(
        "OutLinkMissingDotDot",
        DestinationKind::Local {
            path: link_outside.join("missing/../repo"),
        },
    )
    .unwrap();
    let dest_missing_escape_outside = Destination::new(
        "MissingEscapeOutside",
        DestinationKind::Local {
            path: real_src.join("missing/../../outside_repo"),
        },
    )
    .unwrap();
    assert!(
        own_repository_exclude_rule(&real_src, &dest_link_src_missing_dotdot, None).is_some(),
        "(a) symlinked source with missing/../sub/repo must match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_out_link_missing_dotdot, None).is_none(),
        "(a) outside symlink with missing/../repo must NOT match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_missing_escape_outside, None).is_none(),
        "(a) missing/../../outside_repo escaping source must NOT match"
    );

    let dest_missing_dotdot_out_link = Destination::new(
        "MissingDotDotOutLink",
        DestinationKind::Local {
            path: real_src.join("missing/../link_out/repo"),
        },
    )
    .unwrap();
    assert!(
        own_repository_exclude_rule(&real_src, &dest_missing_dotdot_out_link, None).is_none(),
        "(a) missing/../link_out/repo resolving through outside symlink must NOT match"
    );

    // (b) Network destinations are not checked.
    assert!(
        own_repository_exclude_rule(&real_src, &dest_net, None).is_none(),
        "(b) network destination must not match own_repository_exclude_rule"
    );
    let others =
        find_other_repositories_in_source(&real_src, None, &[dest_net, dest_out_link], None, None);
    assert!(
        others.is_empty(),
        "(b) network and outside-symlink destinations must not appear in other-repo matches: {others:?}"
    );
}

/// AC-M6-46-4 (a): relative inputs (`.`, `missing/..`) and `missing/../symlink/../repo` resolve
/// symlinks and `..` boundaries accurately.
#[test]
fn ac_m6_46_4_relative_and_nested_dotdot_boundaries() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let real_src = root.join("real_src");
    let real_sub = real_src.join("sub");
    let outside = root.join("outside_repo");
    let outside_deep_nested = outside.join("deep/nested");
    let outside_deep_repo = outside.join("deep/repo");
    fs::create_dir_all(&real_sub).expect("mkdir real_sub");
    fs::create_dir_all(real_src.join("repo")).expect("mkdir real_src/repo");
    fs::create_dir_all(&outside_deep_nested).expect("mkdir deep nested");
    fs::create_dir_all(&outside_deep_repo).expect("mkdir deep repo");

    let link_deep_out = real_src.join("link_deep_out");
    symlink(&outside_deep_nested, &link_deep_out).expect("symlink deep out");
    let link_into_src = outside.join("link_into_src");
    symlink(&real_sub, &link_into_src).expect("symlink into src");

    let dest_into_src = Destination::new(
        "IntoSrc",
        DestinationKind::Local {
            path: outside.join("missing/../link_into_src/../repo"),
        },
    )
    .unwrap();
    let dest_deep_out = Destination::new(
        "DeepOut",
        DestinationKind::Local {
            path: real_src.join("missing/../link_deep_out/../repo"),
        },
    )
    .unwrap();
    assert!(
        own_repository_exclude_rule(&real_src, &dest_into_src, None).is_some(),
        "(a) missing/../link_into_src/../repo must resolve link_into_src and match inside real_src"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_deep_out, None).is_none(),
        "(a) missing/../link_deep_out/../repo must resolve link_deep_out outside real_src"
    );

    let dest_outside =
        Destination::new("Outside", DestinationKind::Local { path: outside }).unwrap();
    assert!(
        own_repository_exclude_rule(std::path::Path::new("."), &dest_outside, None).is_none(),
        "(a) relative `.` must not match an unrelated outside repository"
    );
    assert!(
        own_repository_exclude_rule(std::path::Path::new("missing/.."), &dest_outside, None)
            .is_none(),
        "(a) relative `missing/..` must not match an unrelated outside repository"
    );

    // Positive relative-path matches must produce anchored rules (`$HOME/...` or `/...`).
    let cwd = std::env::current_dir()
        .expect("cwd")
        .canonicalize()
        .expect("canon cwd");
    let cwd_repo = cwd.join("__nonexistent_repo__");
    let dest_cwd_repo =
        Destination::new("CwdRepo", DestinationKind::Local { path: cwd_repo }).unwrap();
    assert_eq!(
        own_repository_exclude_rule(std::path::Path::new("."), &dest_cwd_repo, Some(&cwd))
            .as_deref(),
        Some("$HOME/__nonexistent_repo__"),
        "(a) relative `.` must produce anchored $HOME/... rule"
    );
    assert_eq!(
        own_repository_exclude_rule(
            std::path::Path::new("missing/.."),
            &dest_cwd_repo,
            Some(&cwd)
        )
        .as_deref(),
        Some("$HOME/__nonexistent_repo__"),
        "(a) relative `missing/..` must produce anchored $HOME/... rule"
    );
    let mut rules_with_home_rule = ExcludeRules::default();
    rules_with_home_rule
        .folders
        .push("$HOME/__nonexistent_repo__".to_string());
    assert!(
        find_other_repositories_in_source(
            std::path::Path::new("."),
            None,
            std::slice::from_ref(&dest_cwd_repo),
            Some(&rules_with_home_rule),
            Some(&cwd),
        )
        .is_empty(),
        "(a) relative `.` must match existing $HOME/... exclude rule"
    );

    let cwd_parent = cwd.parent().expect("cwd parent");
    let sibling_src = cwd_parent.join("__nonexistent_src__");
    let sibling_repo = sibling_src.join("repo");
    let dest_sibling_repo = Destination::new(
        "SiblingRepo",
        DestinationKind::Local {
            path: sibling_repo.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        own_repository_exclude_rule(std::path::Path::new(".."), &dest_cwd_repo, None).as_deref(),
        Some(cwd.join("__nonexistent_repo__").to_string_lossy().as_ref()),
        "(a) relative `..` must produce anchored /... rule"
    );
    assert_eq!(
        own_repository_exclude_rule(
            std::path::Path::new("../__nonexistent_src__"),
            &dest_sibling_repo,
            None,
        )
        .as_deref(),
        Some(sibling_repo.to_string_lossy().as_ref()),
        "(a) relative `../__nonexistent_src__` must produce anchored /... rule"
    );
}

#[test]
fn ac_m6_47_1_call_has_the_option_only_when_set() {
    let src = TempDir::new().expect("src");
    let (_d1, _b1, on) = pure_command_args_with(true, src.path());
    let (_d2, _b2, off) = pure_command_args_with(false, src.path());
    assert!(
        on.iter().any(|a| a == "--one-file-system"),
        "(a) set: {on:?}"
    );
    assert!(
        !off.iter().any(|a| a == "--one-file-system"),
        "(a) unset: {off:?}"
    );
    let shown = |args: &[String]| {
        args.iter()
            .find_map(|a| a.strip_prefix("shown:"))
            .expect("shown command")
            .to_string()
    };
    assert!(
        shown(&on).contains("--one-file-system"),
        "(b) «Befehl anzeigen» shows the option"
    );
    assert!(
        !shown(&off).contains("--one-file-system"),
        "(b) and only when set"
    );
}

/// AC-M6-47-1 (d): rules saved before the option existed load with it off, and the editor's
/// field round-trips it.
#[test]

fn ac_m6_47_1_existing_rules_have_the_option_off() {
    let old: ExcludeRules =
        serde_json::from_str(r#"{"lines":["*.tmp"],"exclude_caches":true}"#).expect("old rules");
    assert!(!old.one_file_system, "(d) default off");
    let form = ExcludeForm::from_rules(&ExcludeRules {
        one_file_system: true,
        ..ExcludeRules::default()
    });
    assert!(form.one_file_system, "(b) the editor shows it");
    assert!(
        form.to_rules().one_file_system,
        "(b) the editor writes it back"
    );
}

#[test]
fn ac_m6_47_2_lists_mounts_below_the_source() {
    let mounts = mounts_below_source(Path::new("/home/u"), MOUNTINFO, false);
    let points: Vec<&str> = mounts.iter().map(|m| m.mount_point.as_str()).collect();
    assert_eq!(
        points,
        vec!["/home/u/Data Disk", "/home/u/Data Disk/inner"],
        "(a) below /home/u, unescaped, sorted, once each"
    );
    assert!(
        mounts_below_source(Path::new("/home/u/Data Disk/inner"), MOUNTINFO, false).is_empty(),
        "(a) nothing below the innermost mount"
    );
}

/// AC-M6-47-2 (b): each mount point says whether it is backed up, by the option.
#[test]
fn ac_m6_47_2_each_mount_says_whether_it_is_backed_up() {
    let off = mounts_below_source(Path::new("/home/u"), MOUNTINFO, false);
    let on = mounts_below_source(Path::new("/home/u"), MOUNTINFO, true);
    assert!(
        off.iter().all(|m| m.will_be_backed_up),
        "(b) option off: all backed up"
    );
    assert!(
        on.iter().all(|m| !m.will_be_backed_up),
        "(b) option on: none backed up"
    );
}

/// AC-M6-47-2 (b): restic decides by device, so a mount point on the same device as the source
/// (a bind mount) is backed up although the option is set.
#[test]
fn ac_m6_47_2_same_device_mount_is_backed_up_with_the_option() {
    let tmp = TempDir::new().expect("tempdir");
    let source = tmp.path().join("src");
    let bind = source.join("bind");
    fs::create_dir_all(&bind).expect("create bind dir");
    let mountinfo = format!(
        "30 22 8:2 / {src} rw - ext4 /dev/sda2 rw\n40 30 8:2 /other {bind} rw - ext4 /dev/sda2 rw\n",
        src = source.display(),
        bind = bind.display()
    );
    let mounts = mounts_below_source(&source, &mountinfo, true);
    assert_eq!(mounts.len(), 1, "(b) the bind mount is listed");
    assert!(
        mounts[0].will_be_backed_up,
        "(b) a mount on the device of the source is backed up with the option"
    );
}

/// AC-M6-47-2 (a): a source behind a symlink lists the mount points the kernel names by real path.
#[test]
fn ac_m6_47_2_source_behind_a_symlink_lists_mounts() {
    let tmp = TempDir::new().expect("tempdir");
    let real = tmp.path().join("real");
    fs::create_dir_all(real.join("data")).expect("create dirs");
    let link = tmp.path().join("link");
    symlink(&real, &link).expect("symlink");
    let canonical = fs::canonicalize(&real).expect("canonical");
    let mountinfo = format!(
        "40 30 8:3 / {} rw - ext4 /dev/sdb1 rw\n",
        canonical.join("data").display()
    );
    let mounts = mounts_below_source(&link, &mountinfo, false);
    assert_eq!(
        mounts.len(),
        1,
        "(a) the mount below the real path is listed"
    );
}

/// AC-M6-47-2 (a): a mount point that is not UTF-8 elsewhere does not empty the list.
#[test]
fn ac_m6_47_2_non_utf8_mount_entry_keeps_the_list() {
    let tmp = TempDir::new().expect("tempdir");
    let file = tmp.path().join("mountinfo");
    let mut bytes = b"50 22 8:9 / /mnt/\xff rw - ext4 /dev/sdz rw\n".to_vec();
    bytes.extend_from_slice(b"30 22 8:2 / /home/u/Data rw - ext4 /dev/sda2 rw\n");
    fs::write(&file, bytes).expect("write mountinfo");
    let text = read_mountinfo_lossy(&file).expect("read lossy");
    let mounts = mounts_below_source(Path::new("/home/u"), &text, false);
    assert_eq!(
        mounts.len(),
        1,
        "(a) the mount below the source is still listed"
    );
}

/// AC-M6-47-1 (c): onboarding defaults set `one_file_system = true` and emit `--one-file-system`.
#[test]
fn ac_m6_47_1_c_onboarding_sets_one_file_system() {
    let tmp = TempDir::new().expect("tempdir");
    let home = tmp.path().join("home");
    let xdg_cfg = tmp.path().join("config");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");

    let rules = onboarding_default_excludes(Some(&home), Some(&xdg_cfg));
    assert!(
        rules.one_file_system,
        "(c) onboarding excludes enable one_file_system"
    );

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: tmp.path().join("repo"),
        },
    )
    .expect("dest");
    let resolved = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: Version::new(0, 18, 1),
    };
    let helper = Path::new("/usr/bin/kestic");
    let mut backup = Backup::new("Home", Source::folder(&home), dest.id.clone()).expect("backup");
    backup.excludes = rules;

    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &tmp.path().join("state"),
        &resolved,
        helper,
        Some(&home),
    )
    .expect("spec");
    assert!(
        spec.subcommand_args
            .iter()
            .any(|a| a == "--one-file-system"),
        "(c) onboarding backup command includes --one-file-system"
    );
}

/// AC-M6-47b-2 (a): a config saved before this change without `one_file_system` loads with it off.
#[test]
fn ac_m6_47b_2_old_config_without_field_keeps_one_file_system_off() {
    let mut cfg = kestic_core::config::AppConfig::default();
    let dest = Destination::new(
        "Vault",
        kestic_core::model::DestinationKind::Local {
            path: "/srv/vault".into(),
        },
    )
    .expect("dest");
    let dest_id = dest.id.clone();
    cfg.destinations.push(dest);
    let backup = Backup::new("Docs", Source::folder("/home/u/docs"), dest_id).expect("backup");
    let backup_id = backup.id.clone();
    cfg.backups.push(backup);

    let toml_text = toml::to_string(&cfg).expect("serialize");
    let without_field: String = toml_text
        .lines()
        .filter(|line| !line.trim_start().starts_with("one_file_system"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !without_field.contains("one_file_system"),
        "fixture must omit one_file_system"
    );

    let loaded: kestic_core::config::AppConfig =
        toml::from_str(&without_field).expect("deserialize old config");
    let loaded_backup = loaded.backup(&backup_id).expect("loaded backup");
    assert!(
        !loaded_backup.excludes.one_file_system,
        "(a) old config without one_file_system loads with the option off"
    );
}

/// AC-M6-47b-4 (a): a backup with `one_file_system` on, switched off on «Vorlagen» (`ExcludeForm`)
/// and saved, has no `--one-file-system` on the next call.
#[test]
fn ac_m6_47b_4_switching_off_on_vorlagen_removes_flag() {
    let tmp = TempDir::new().expect("tempdir");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).expect("src");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: tmp.path().join("repo"),
        },
    )
    .expect("dest");
    let resolved = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: Version::new(0, 18, 1),
    };
    let helper = Path::new("/usr/bin/kestic");
    let mut backup = Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");
    backup.excludes.one_file_system = true;

    let mut form = ExcludeForm::from_rules(&backup.excludes);
    assert!(form.one_file_system, "starts enabled");
    form.one_file_system = false;
    backup.excludes = form.to_rules();

    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &tmp.path().join("state"),
        &resolved,
        helper,
        None,
    )
    .expect("spec");
    assert!(
        !spec
            .subcommand_args
            .iter()
            .any(|a| a == "--one-file-system"),
        "(a) next call has no --one-file-system: {:?}",
        spec.subcommand_args
    );
}
