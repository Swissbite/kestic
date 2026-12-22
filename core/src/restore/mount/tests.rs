// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::model::{Destination, DestinationId, DestinationKind, DestinationSecretRefs};
use crate::provider::ResolvedRestic;
use crate::restic::command_kinds::{CommandContext, CommandKind, show_command};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use tempfile::TempDir;

#[test]
fn ac_m8_552_1_mountpoint_permissions_and_validation() {
    let tmp = TempDir::new().expect("tempdir");
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).expect("chmod");
    let dest_id = DestinationId::parse("22222222").expect("dest id");

    // (a) Private 0700 directory under $XDG_RUNTIME_DIR/kestic/mounts/<dest-id>.
    let mp = ensure_mount_point(Some(tmp.path()), &dest_id).expect("mount point");
    assert_eq!(mp, tmp.path().join("kestic/mounts/22222222"));
    assert_eq!(
        fs::metadata(&mp).expect("meta").permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(tmp.path().join("kestic/mounts"))
            .expect("mounts meta")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );

    // Missing runtime dir fails closed.
    let err = ensure_mount_point(None, &dest_id).expect_err("missing runtime dir must fail");
    assert!(matches!(err, MountError::RuntimeDirUnusable(_)));

    // Symlinked runtime dir fails closed (both with and without trailing slash).
    let link_path = tmp.path().join("sym-runtime");
    symlink(tmp.path(), &link_path).expect("symlink");
    let err = ensure_mount_point(Some(&link_path), &dest_id).expect_err("symlink must fail");
    assert!(matches!(err, MountError::RuntimeDirUnusable(_)));
    let link_slash = PathBuf::from(format!("{}/", link_path.display()));
    let err_slash =
        ensure_mount_point(Some(&link_slash), &dest_id).expect_err("symlink with / must fail");
    assert!(matches!(err_slash, MountError::RuntimeDirUnusable(_)));
}

#[test]
fn ac_m8_552_1_mount_args_shared_lock_and_show_command() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("kestic/mounts/33333333");

    // (b) Exact restic mount args without --no-lock (default shared lock).
    let args = mount_args(&mp);
    assert_eq!(
        args,
        vec!["mount".to_string(), mp.to_string_lossy().into_owned()]
    );
    assert!(!args.iter().any(|a| a == "--no-lock"));

    let resolved = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: semver::Version::new(0, 18, 0),
    };
    let mut dest = Destination {
        id: DestinationId::parse("33333333").expect("id"),
        name: "S3 Backup".into(),
        kind: DestinationKind::S3 {
            endpoint: "https://s3.example.com".into(),
            bucket: "my-bucket".into(),
            path: None,
            region: None,
        },
        secrets: DestinationSecretRefs {
            repo_password_ref: "ref:repo".into(),
            rest_password_ref: None,
            s3_access_key_ref: None,
            s3_secret_key_ref: None,
            env_refs: Default::default(),
        },
        recovery_kit: None,
        daily_key_pending_removal: None,
        read_only: false,
        password_via_env: false,
        maintenance: Default::default(),
        untagged_retention: Default::default(),
        is_removable: false,
        fs_uuid: None,
        drive_label: None,
        mount_relative_path: None,
    };
    let spec = build_mount_command_spec(&resolved, Path::new("/usr/bin/kestic"), &dest, &mp, None);
    assert_eq!(spec.subcommand_args, args);
    assert!(!spec.low_priority);
    assert!(!spec.json_output);
    assert!(
        spec.backend_secret_slots
            .iter()
            .all(|slot| !slot.env_name.is_empty())
    );

    // (c) Show Command formats exact restic mount call without secrets.
    let ctx = CommandContext {
        destination: &dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: Path::new("/usr/bin/kestic"),
        state_dir: tmp.path(),
    };
    let cmd_text = show_command(CommandKind::Mount, &ctx).expect("show_command Mount");
    assert!(cmd_text.contains("restic"));
    assert!(cmd_text.contains("mount"));
    assert!(!cmd_text.contains("--no-lock"));
    assert!(cmd_text.contains("kestic secret get"));

    // Read-only destinations pass --no-lock so restic mount does not fail trying to write a lock.
    dest.read_only = true;
    let ro_spec =
        build_mount_command_spec(&resolved, Path::new("/usr/bin/kestic"), &dest, &mp, None);
    assert_eq!(
        ro_spec.subcommand_args,
        vec![
            "mount".to_string(),
            "--no-lock".to_string(),
            mp.to_string_lossy().into_owned()
        ]
    );
    let ro_ctx = CommandContext {
        destination: &dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: Path::new("/usr/bin/kestic"),
        state_dir: tmp.path(),
    };
    let ro_cmd_text =
        show_command(CommandKind::Mount, &ro_ctx).expect("show_command Mount read_only");
    assert!(ro_cmd_text.contains("--no-lock"));
    assert!(!ro_cmd_text.contains("ref:repo"));
}

#[test]
fn ac_m8_552_4_startup_cleanup_orphaned_mountpoints() {
    let tmp = TempDir::new().expect("tempdir");
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).expect("chmod");
    let mounts_dir = tmp.path().join("kestic/mounts");
    fs::create_dir_all(&mounts_dir).expect("mkdir");

    let orphan_empty = mounts_dir.join("orphan-empty");
    let active_mount = mounts_dir.join("active-dest");
    let non_empty = mounts_dir.join("non-empty");
    fs::create_dir_all(&orphan_empty).expect("mkdir orphan");
    fs::create_dir_all(&active_mount).expect("mkdir active");
    fs::create_dir_all(&non_empty).expect("mkdir non_empty");
    fs::write(non_empty.join("keep.txt"), b"x").expect("write");

    let mountinfo = format!(
        "100 25 0:50 / {} rw,nosuid,nodev - fuse.restic restic rw\n",
        active_mount.display()
    );
    let removed = cleanup_orphaned_mountpoints(Some(tmp.path()), &mountinfo).expect("cleanup");
    assert_eq!(removed, 1);
    assert!(!orphan_empty.exists());
    assert!(active_mount.exists());
    assert!(non_empty.exists());
}

#[test]
fn ac_m8_552_2_unmount_retry_runs_fusermount_when_child_already_taken() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");
    let fake_fusermount = tmp.path().join("fusermount3");
    let calls_file = tmp.path().join("calls");
    let script = format!("#!/bin/sh\necho x >> '{}'\nexit 0\n", calls_file.display());
    fs::write(&fake_fusermount, script).expect("write script");
    fs::set_permissions(&fake_fusermount, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut handle = SystemMountedHandle {
        child: None,
        _lease: None,
        mount_point: mp.clone(),
        fusermount_bin: fake_fusermount,
        mountinfo_path: PathBuf::from("/proc/self/mountinfo"),
    };
    handle.unmount().expect("retry unmount");
    assert_eq!(
        fs::read_to_string(&calls_file)
            .expect("calls")
            .lines()
            .count(),
        1
    );
    assert!(!mp.exists());
}

#[test]
fn ac_m8_552_2_lossy_mountinfo_detects_mount_with_non_utf8_lines() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("kestic/mounts/22222222");
    let mountinfo = tmp.path().join("mountinfo");
    let mut bytes = b"99 25 0:49 / /mnt/bad\xffpath rw,nosuid - tmpfs tmpfs rw\n".to_vec();
    bytes.extend_from_slice(
        format!(
            "100 25 0:50 / {} rw,nosuid,nodev - fuse.restic restic rw\n",
            mp.display()
        )
        .as_bytes(),
    );
    fs::write(&mountinfo, bytes).expect("write mountinfo");
    assert!(is_mounted_in_proc_file(&mountinfo, &mp));
}

#[test]
fn ac_m8_552_4_ebusy_unmount_falls_back_to_lazy_uz_and_removes_mountpoint() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");
    let mountinfo = tmp.path().join("mountinfo");
    fs::write(
        &mountinfo,
        format!(
            "100 25 0:50 / {} rw,nosuid,nodev - fuse.restic restic rw\n",
            mp.display()
        ),
    )
    .expect("write mountinfo");

    let fake_fusermount = tmp.path().join("fusermount");
    let calls_file = tmp.path().join("calls");
    let script = format!(
        "#!/bin/sh\necho \"$1\" >> '{}'\nif [ \"$1\" = \"-u\" ]; then\n  exit 1\nfi\nexit 0\n",
        calls_file.display()
    );
    fs::write(&fake_fusermount, script).expect("write script");
    fs::set_permissions(&fake_fusermount, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg("sleep 30");
    let child = ChildGuard::spawn(&mut cmd).expect("spawn sleep");
    let mut child_slot = Some(child);

    // First unmount (non-lazy) fails on -u, leaving mountinfo entry present and child_slot cleared.
    let err =
        unmount_child_and_cleanup_in(&mut child_slot, &mp, &fake_fusermount, false, &mountinfo)
            .expect_err("non-lazy -u should fail on EBUSY");
    assert!(matches!(err, MountError::Io(_)));
    assert!(child_slot.is_none());

    // Shutdown/drop retry with lazy_on_ebusy = true falls back to -uz and removes mountpoint.
    unmount_child_and_cleanup_in(&mut child_slot, &mp, &fake_fusermount, true, &mountinfo)
        .expect("lazy -uz fallback should succeed");
    let calls = fs::read_to_string(&calls_file).expect("calls");
    assert_eq!(calls.lines().collect::<Vec<_>>(), vec!["-u", "-u", "-uz"]);
    assert!(!mp.exists());
}

#[test]
fn ac_m8_552_2_is_alive_marks_exited_child_waited_and_clears_slot() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");
    let fake_fusermount = tmp.path().join("fusermount");
    fs::write(&fake_fusermount, "#!/bin/sh\nexit 0\n").expect("write");
    fs::set_permissions(&fake_fusermount, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg("exit 0");
    let child = ChildGuard::spawn(&mut cmd).expect("spawn exit 0");

    let mut handle = SystemMountedHandle {
        child: Some(child),
        _lease: None,
        mount_point: mp.clone(),
        fusermount_bin: fake_fusermount,
        mountinfo_path: PathBuf::from("/proc/self/mountinfo"),
    };

    for _ in 0..200 {
        if !handle.is_alive() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!handle.is_alive());
    assert!(handle.child.is_none());
    handle.unmount().expect("unmount after exit");
    assert!(!mp.exists());
}

#[test]
fn ac_m8_552_4_unmount_kills_sigint_sigterm_ignoring_child_and_single_pass_shutdown() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");
    let mountinfo = tmp.path().join("mountinfo");
    fs::write(
        &mountinfo,
        format!(
            "100 25 0:50 / {} rw,nosuid,nodev - fuse.restic restic rw\n",
            mp.display()
        ),
    )
    .expect("write mountinfo");

    let fake_fusermount = tmp.path().join("fusermount");
    let calls_file = tmp.path().join("calls");
    let script = format!(
        "#!/bin/sh\necho \"$1\" >> '{}'\nif [ \"$1\" = \"-u\" ]; then\n  exit 1\nfi\nexit 0\n",
        calls_file.display()
    );
    fs::write(&fake_fusermount, script).expect("write script");
    fs::set_permissions(&fake_fusermount, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg("trap '' INT TERM; echo ready; while :; do sleep 1; done")
        .stdout(std::process::Stdio::piped());
    let child = ChildGuard::spawn(&mut cmd).expect("spawn trapped sh");
    {
        use std::io::{BufRead, BufReader};
        let stdout = child.lock().stdout.take().expect("piped stdout");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read ready line");
        assert_eq!(line.trim(), "ready");
    }
    let mut slot = Some(child);

    let start = Instant::now();
    unmount_child_and_cleanup_in(&mut slot, &mp, &fake_fusermount, true, &mountinfo)
        .expect("single-pass lazy unmount should kill stubborn child and remove mountpoint");
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_secs(7),
        "expected SIGINT (5s) + SIGTERM (2s) grace periods before SIGKILL, got {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(12));
    assert!(slot.is_none());
    assert!(!mp.exists());
    assert_eq!(
        fs::read_to_string(&calls_file)
            .expect("calls")
            .lines()
            .collect::<Vec<_>>(),
        vec!["-u", "-uz"]
    );
}

#[test]
fn ac_m8_552_4_failed_lazy_unmount_still_sigkills_stubborn_child_on_single_call() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");
    let mountinfo = tmp.path().join("mountinfo");
    fs::write(
        &mountinfo,
        format!(
            "100 25 0:50 / {} rw,nosuid,nodev - fuse.restic restic rw\n",
            mp.display()
        ),
    )
    .expect("write mountinfo");

    let fake_fusermount = tmp.path().join("fusermount");
    fs::write(&fake_fusermount, "#!/bin/sh\nexit 1\n").expect("write script");
    fs::set_permissions(&fake_fusermount, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg("trap '' INT TERM; echo ready; while :; do sleep 1; done")
        .stdout(std::process::Stdio::piped());
    let child = ChildGuard::spawn(&mut cmd).expect("spawn trapped sh");
    {
        use std::io::{BufRead, BufReader};
        let stdout = child.lock().stdout.take().expect("piped stdout");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read ready line");
        assert_eq!(line.trim(), "ready");
    }
    let mut slot = Some(child);

    let err = unmount_child_and_cleanup_in(&mut slot, &mp, &fake_fusermount, true, &mountinfo)
        .expect_err("both -u and -uz fail");
    assert!(matches!(err, MountError::Io(_)));
    assert!(
        slot.is_none(),
        "stubborn child must be SIGKILLed and reaped on the single call"
    );
}

#[test]
fn ac_m8_552_2_classify_mount_exit_error_detects_fuse_and_restic_failures() {
    let fuse_err = classify_mount_exit_error(
        crate::restic::Transport::Other,
        1,
        "exec: \"fusermount\": executable file not found in $PATH",
        &[],
    );
    assert!(matches!(fuse_err, MountError::FuseUnavailable(_)));

    let cert_err = classify_mount_exit_error(
        crate::restic::Transport::Other,
        1,
        "Fatal: tls: failed to verify certificate: x509: certificate signed by unknown authority",
        &[],
    );
    assert!(matches!(
        cert_err,
        MountError::ResticFailed {
            kind: crate::restic::ResticFailureKind::CertificateUntrusted,
            ..
        }
    ));
}

#[test]
fn ac_m8_625_1_non_forced_unmount_ebusy_preserves_child_and_force_cleans_up() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");
    let mountinfo = tmp.path().join("mountinfo");
    fs::write(
        &mountinfo,
        format!(
            "100 25 0:50 / {} rw,nosuid,nodev - fuse.restic restic rw\n",
            mp.display()
        ),
    )
    .expect("write mountinfo");

    let fake_fusermount = tmp.path().join("fusermount");
    let calls_file = tmp.path().join("calls");
    let script = format!(
        "#!/bin/sh\necho \"$1\" >> '{}'\nif [ \"$1\" = \"-u\" ]; then\n  echo \"/usr/bin/fusermount: failed to unmount {}: Device or resource busy\" >&2\n  exit 1\nfi\nexit 0\n",
        calls_file.display(),
        mp.display()
    );
    fs::write(&fake_fusermount, script).expect("write script");
    fs::set_permissions(&fake_fusermount, fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg("echo ready; sleep 30")
        .stdout(std::process::Stdio::piped());
    let child = ChildGuard::spawn(&mut cmd).expect("spawn sleep");
    {
        use std::io::{BufRead, BufReader};
        let stdout = child.lock().stdout.take().expect("piped stdout");
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .expect("read ready line");
        assert_eq!(line.trim(), "ready");
    }
    let mut handle = SystemMountedHandle {
        child: Some(child),
        _lease: None,
        mount_point: mp.clone(),
        fusermount_bin: fake_fusermount,
        mountinfo_path: mountinfo,
    };

    // (a) Non-forced unmount on EBUSY returns MountError::Busy immediately without killing child.
    let start = Instant::now();
    let err = handle
        .unmount()
        .expect_err("non-forced -u should return MountError::Busy");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "non-forced EBUSY unmount should return without waiting UNMOUNT_GRACE"
    );
    assert!(matches!(err, MountError::Busy(_)));
    let child = handle
        .child
        .as_mut()
        .expect("child_slot must remain intact when mount is busy");
    assert!(
        matches!(child.lock().try_wait(), Ok(None)),
        "child process must still be alive after EBUSY"
    );
    assert!(mp.exists(), "mountpoint must still exist after EBUSY");

    // (b) Forced unmount (unmount_force) uses -uz, terminates child, and removes mountpoint.
    handle
        .unmount_force()
        .expect("forced unmount should succeed");
    assert!(handle.child.is_none());
    assert!(!mp.exists());
    assert_eq!(
        fs::read_to_string(&calls_file)
            .expect("calls")
            .lines()
            .collect::<Vec<_>>(),
        vec!["-u", "-u", "-uz"]
    );
    assert!(is_ebusy_stderr("umount: /tmp/mp: target is busy."));
    assert!(is_ebusy_stderr("mount point is busy"));
    assert!(is_ebusy_stderr("Resource busy"));
}

#[test]
fn ac_m8_627_1_banner_open_path_prefers_snapshots_dir() {
    let tmp = TempDir::new().expect("tempdir");
    let mp = tmp.path().join("mp");
    fs::create_dir_all(&mp).expect("mkdir mp");

    // (b) Falls back to <mount_point> when snapshots/ does not exist.
    assert_eq!(resolve_open_path(&mp, None), mp);
    assert_eq!(resolve_open_path(&mp, Some("")), mp);

    // (a) Returns <mount_point>/snapshots when snapshots/ exists.
    let snapshots_dir = mp.join("snapshots");
    fs::create_dir_all(&snapshots_dir).expect("mkdir snapshots");
    assert_eq!(resolve_open_path(&mp, None), snapshots_dir);
    assert_eq!(resolve_open_path(&mp, Some("")), snapshots_dir);
}
