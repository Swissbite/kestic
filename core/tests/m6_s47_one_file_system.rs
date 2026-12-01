// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S47: «Nur dieses Dateisystem» (`--one-file-system`, `AC-M6-47-1`) and the mount points
//! below the source in the preview (`AC-M6-47-2`).

mod common;

use common::{ResticRig, execute_backup_dry_run};
use kestic_core::backup::build_backup_command_spec_with_home;
use kestic_core::exclude_form::ExcludeForm;
use kestic_core::model::{Backup, Destination, ExcludeRules, Source};
use kestic_core::mount::{SourceMount, mounts_below_source};
use std::fs;
use std::path::Path;
use tempfile::TempDir;
use time::macros::datetime;

type Fixture = (TempDir, ResticRig, Destination, Backup, Vec<String>);

fn backup_with(one_file_system: bool, source: &Path) -> Fixture {
    let (_label, restic_bin) = common::restic_test_binaries()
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

/// AC-M6-47-1 (a) integration: restic with `--one-file-system` skips `/dev/shm` below `/dev`
/// and without it backs it up.
#[test]
fn ac_m6_47_1_restic_skips_other_filesystem() {
    let marker = format!("kestic-ofs-{}", std::process::id());
    let marker_path = Path::new("/dev/shm").join(&marker);
    fs::write(&marker_path, b"x").expect("write into /dev/shm");
    let mut files_by_flag = Vec::new();
    for flag in [false, true] {
        let (dir, rig, dest, backup, _) = backup_with(flag, Path::new("/dev"));
        let mut files = Vec::new();
        let res = execute_backup_dry_run(
            &backup,
            &dest,
            &dir.path().join("state"),
            &rig.runtime(),
            None,
            &[],
            |_| {},
        )
        .expect("dry run");
        files.extend(res.files.iter().cloned());
        files_by_flag.push((files, res.mounts));
    }
    fs::remove_file(&marker_path).expect("clean up");
    let (without, with) = (&files_by_flag[0], &files_by_flag[1]);
    assert!(
        without.0.iter().any(|f| f.ends_with(&marker)),
        "(a) without the option /dev/shm is backed up"
    );
    assert!(
        !with.0.iter().any(|f| f.ends_with(&marker)),
        "(a) with the option /dev/shm is skipped"
    );
    let shm = |m: &[SourceMount]| m.iter().find(|m| m.mount_point == "/dev/shm").cloned();
    assert_eq!(
        shm(&without.1).map(|m| m.will_be_backed_up),
        Some(true),
        "AC-M6-47-2 (a)(b) preview lists /dev/shm as backed up"
    );
    assert_eq!(
        shm(&with.1).map(|m| m.will_be_backed_up),
        Some(false),
        "AC-M6-47-2 (a)(b) preview lists /dev/shm as skipped"
    );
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
