// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S47: «Nur dieses Dateisystem» (`--one-file-system`, `AC-M6-47-1`) and the mount points
//! below the source in the preview (`AC-M6-47-2`).

use crate::common;

use common::ResticRig;
use kestic_core::backup::{
    BackupExecutionContext, build_backup_command_spec_with_home, execute_backup_dry_run_with,
};
use kestic_core::exclude_form::ExcludeForm;
use kestic_core::excludes::onboarding_default_excludes;
use kestic_core::model::{Backup, Destination, ExcludeRules, Source};
use kestic_core::mount::{MountInspector, SourceMount, mounts_below_source, read_mountinfo_lossy};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use tempfile::TempDir;
use time::macros::datetime;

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

/// AC-M6-47-1 (a): the call has `--one-file-system` when the option is set, and only then.
#[test]
fn ac_m6_47_1_call_has_the_option_only_when_set() {
    let src = TempDir::new().expect("src");
    let (_d1, _r1, _e1, _b1, on) = backup_with(true, src.path());
    let (_d2, _r2, _e2, _b2, off) = backup_with(false, src.path());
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

/// A mountinfo source for the dry run: one fixed text.
struct FixedMountinfo(String);

impl MountInspector for FixedMountinfo {
    fn read_mountinfo(&self) -> std::io::Result<String> {
        Ok(self.0.clone())
    }
    fn fs_uuid_for_device(&self, _: &str, _: &str) -> Option<(String, Option<String>)> {
        None
    }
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
            }],
            "(b) the mount below the source is listed, backed up only without the option"
        );
    }
}

const MOUNTINFO: &str = "\
22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
30 22 8:2 / /home/u rw,relatime shared:2 - ext4 /dev/sda2 rw
31 30 8:3 / /home/u/Data\\040Disk rw,relatime shared:3 - ext4 /dev/sdb1 rw
32 31 0:40 / /home/u/Data\\040Disk/inner rw,relatime shared:4 - tmpfs tmpfs rw
33 30 0:41 / /home/u/Data\\040Disk/inner rw,relatime shared:5 - tmpfs tmpfs rw
34 22 8:4 / /homestead rw,relatime shared:6 - ext4 /dev/sdc1 rw
";

/// AC-M6-47-2 (a): the mount points below the source are listed (the source's own mount, the
/// root, a name that only starts like the source and a mount stacked twice are not or once).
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

    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let rig = ResticRig::new(tmp.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, _pw) = rig.local_repo("Local", &tmp.path().join("repo"));
    let mut backup = Backup::new("Home", Source::folder(&home), dest.id.clone()).expect("backup");
    backup.excludes = rules;

    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &tmp.path().join("state"),
        &rig.resolved,
        &rig.helper,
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
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let rig = ResticRig::new(tmp.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, _pw) = rig.local_repo("Local", &tmp.path().join("repo"));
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
        &rig.resolved,
        &rig.helper,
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
