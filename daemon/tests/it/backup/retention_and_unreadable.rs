// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Retention, unreadable-file handling, lock-11 catch-up, retention command transparency, and
//! opt-in untagged destination retention over D-Bus against real restic.

use super::excludes_and_dry_run::{
    add_backup_explicit, backup_to_explicit_json, spawn_daemon_on_bus, update_backup_explicit,
    wait_for_run_finished_signal,
};
use crate::common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use crate::common::fakes::{FakeJobViewHandle, StdFakes, start_fake_notifications};
use crate::common::fixtures::{add_folder_backup, add_local_destination, connect_local_repo};
use crate::common::isolation::{
    VersionDependent, latest_variant, restic_binaries_all, restic_binaries_latest,
    restic_variants_all, restic_variants_latest, run_isolated_test,
};
use crate::common::restic_spy::ResticWrapper;
use crate::common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, assert_dbus_error_name, backup_revision,
    wait_for_run_finished, wait_for_state,
};
use kestic_core::backup::exclude_file_path;
use kestic_core::model::{
    Backup, BackupId, CommandRecord, Destination, DestinationKind, KeepCount, ResticProvider,
    RetentionPolicy, Run, RunId, RunKind, RunStatus, Schedule, Source, UntaggedRetentionConfig,
};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient};
use kestic_test_support::bus::test_bus_name;
use kestic_test_support::config::load_config;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::{assert_has_flag_pair, find_lock_file, install_args_spy};
use kestic_test_support::wait::{wait_for_value, wait_until_within};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;
use zbus::block_on;

/// A `restic backup --stdin` holding a non-exclusive lock; its stdin closes before the process
/// is killed (fields drop in declaration order).
struct NonExclusiveLockHolder {
    stdin: Option<ChildStdin>,
    child: KillOnDrop,
}

impl NonExclusiveLockHolder {
    fn start(restic_bin: &Path, repo_dir: &Path, password: &str) -> Self {
        let cache_dir = repo_dir.parent().unwrap_or(repo_dir).join("restic-cache");
        let child = Command::new(restic_bin)
            .args([
                "-r",
                &repo_dir.to_string_lossy(),
                "backup",
                "--stdin",
                "--stdin-filename",
                "lock-holder.txt",
            ])
            .env("RESTIC_PASSWORD", password)
            .env("RESTIC_CACHE_DIR", cache_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn restic backup --stdin");
        let mut child = KillOnDrop::new(child);

        let mut stdin = child.stdin.take().expect("piped stdin");
        stdin
            .write_all(b"holding non-exclusive lock\n")
            .expect("write initial stdin byte");
        stdin.flush().expect("flush stdin");

        let locks_dir = repo_dir.join("locks");
        wait_until_within(
            Duration::from_secs(10),
            &format!("non-exclusive lock in {}", locks_dir.display()),
            || {
                if let Some(status) = child.try_wait().expect("try_wait lock holder") {
                    panic!("restic backup --stdin exited prematurely with {status}");
                }
                find_lock_file(&locks_dir).is_some()
            },
        );
        // Gives restic a brief moment to finish flushing the lock file.
        thread::sleep(Duration::from_millis(30));

        Self {
            stdin: Some(stdin),
            child,
        }
    }

    fn release(mut self, repo_dir: &Path) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait restic backup --stdin");
        assert!(status.success(), "lock holder exited with {status}");

        let locks_dir = repo_dir.join("locks");
        wait_until_within(
            Duration::from_secs(5),
            "the lock file to go after the lock holder exited",
            || find_lock_file(&locks_dir).is_none(),
        );
    }
}

fn is_running_as_root() -> bool {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                let mut fields = rest.split_whitespace();
                let _real = fields.next();
                if let Some(euid) = fields.next() {
                    return euid == "0";
                }
            }
        }
    }
    Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
}

fn verify_retention_preview_under_lock(
    sub: &Path,
    restic_bin: &Path,
    repo_password: &str,
    client: &KesticClient,
    backup_id: &str,
    label: &str,
) {
    let repo_dir = sub.join("repo");
    // Install spy wrapper logging argv for non-`version` restic invocations to verify `--no-lock`.
    let (spy_script, spy_log) = install_args_spy(sub, "restic-args-spy", restic_bin);
    client
        .set_restic_provider(&ResticProvider::Custom { path: spy_script })
        .expect("install spy");

    // AC-M2-06-6: Hold a non-exclusive lock via `restic backup --stdin`.
    let lock_holder = NonExclusiveLockHolder::start(restic_bin, &repo_dir, repo_password);

    let candidate_policy = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    let preview_id = client
        .start_retention_preview(backup_id, &candidate_policy)
        .expect("StartRetentionPreview");
    let dto = wait_for_value(
        Duration::from_secs(15),
        &format!("[{label}] retention preview"),
        || {
            client
                .get_retention_preview_status(&preview_id)
                .expect("GetRetentionPreviewStatus")
        },
        |st| st.state != "running",
    );
    assert_eq!(dto.state, "done", "[{label}] {dto:?}");
    let preview = dto.result.expect("retention preview result");
    assert_eq!(preview.keep_count, 1, "[{label}] {preview:?}");
    assert_eq!(preview.remove_count, 1, "[{label}] {preview:?}");
    let kept = preview
        .snapshots
        .iter()
        .find(|s| s.action == "keep")
        .expect("kept snapshot");
    assert!(
        !kept.reasons.is_empty(),
        "[{label}] kept snapshot must carry reasons: {kept:?}"
    );
    assert!(
        preview.snapshots.iter().any(|s| s.action == "remove"),
        "[{label}] expected one remove entry: {preview:?}"
    );

    let logged = fs::read_to_string(&spy_log).expect("read spy log");
    assert!(
        logged.lines().any(|line| line.contains("forget")
            && line.contains("--dry-run")
            && line.contains("--no-lock")),
        "[{label}] the retention preview must pass --dry-run and --no-lock:\n{logged}"
    );

    // Dry-run preview must not delete snapshots.
    let snaps = client
        .list_backup_snapshots(backup_id)
        .expect("ListBackupSnapshots");
    assert_eq!(snaps.current_snapshots.len(), 2, "[{label}]");

    lock_holder.release(&repo_dir);
}

fn verify_retention_update_validation(
    cfg_path: &Path,
    client: &KesticClient,
    bus_name: &str,
    backup: &Backup,
) {
    // AC-M2-06-7: Invalid retention update rejected by core, config.toml untouched; valid updates config.toml.
    let cfg_before = fs::read(cfg_path).expect("read config bytes");

    let mut invalid_empty = backup.clone();
    invalid_empty.retention = RetentionPolicy::empty();
    let err_empty = update_backup_explicit(client, bus_name, &invalid_empty)
        .expect_err("empty retention must fail");
    assert_dbus_error_name(&err_empty, "net.daester.Kestic.Error.InvalidInput");
    assert_eq!(fs::read(cfg_path).expect("cfg unchanged"), cfg_before);

    let mut invalid_dur_val: serde_json::Value =
        serde_json::from_str(&backup_to_explicit_json(backup)).expect("backup json");
    invalid_dur_val["retention"] = serde_json::json!({ "keep_within": "30x" });
    let invalid_dur_json = invalid_dur_val.to_string();
    let revision = backup_revision(client, backup);
    let conn = client.connection().clone();
    let bus = bus_name.to_string();
    let err_dur: Result<(), zbus::Error> = block_on(async move {
        let proxy =
            zbus::Proxy::new(&conn, bus.as_str(), KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1).await?;
        let _new_revision: String = proxy
            .call("UpdateBackup", &(invalid_dur_json, revision))
            .await?;
        Ok(())
    });
    let err_dur = err_dur.expect_err("invalid duration 30x must fail");
    assert_dbus_error_name(&err_dur, "net.daester.Kestic.Error.InvalidInput");
    assert_eq!(fs::read(cfg_path).expect("cfg unchanged"), cfg_before);

    let mut valid_upd = backup.clone();
    valid_upd.retention = RetentionPolicy::long();
    update_backup_explicit(client, bus_name, &valid_upd).expect("UpdateBackup valid retention");
    let reloaded = load_config(cfg_path).expect("reload config.toml");
    assert_eq!(reloaded.backups[0].retention, RetentionPolicy::long());
    let state = client.get_state().expect("GetState");
    assert_eq!(state.backups[0].backup.retention, RetentionPolicy::long());
}

fn run_retention_preview_and_update_case(root: &Path, label: &str, restic_bin: &Path) {
    let sub = root.join(label);
    let repo_dir = sub.join("repo");
    let src_dir = sub.join("src");
    let cfg_path = sub.join("cfg").join("kestic").join("config.toml");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("file1.txt"), b"snapshot 1\n").expect("write file1");

    let bus_name = test_bus_name("M2Retention_", label);
    let daemon = spawn_daemon_on_bus(root, &sub, &bus_name, restic_bin, None, true);
    let client = &daemon.client;
    let signals = KesticSignalCollector::start(&bus_name, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);

    let dest = Destination::new(
        format!("Retention Repo ({label})"),
        DestinationKind::Local { path: repo_dir },
    )
    .expect("dest");
    let repo_password = connect_local_repo(client, restic_bin, &dest);

    let mut backup = Backup::new(
        format!("Retention Docs ({label})"),
        Source::folder(&src_dir),
        dest.id,
    )
    .expect("backup");
    backup.retention = RetentionPolicy::standard();
    let backup_id = client.add_backup(&backup).expect("AddBackup");

    // Produce 2 distinct snapshots so retention preview has keep + remove items.
    let run1 = client.start_backup(&backup_id).expect("StartBackup 1");
    assert_eq!(
        wait_for_run_finished_signal(&signals, &run1, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );

    fs::write(src_dir.join("file2.txt"), b"snapshot 2\n").expect("write file2");
    let run2 = client.start_backup(&backup_id).expect("StartBackup 2");
    assert_eq!(
        wait_for_run_finished_signal(&signals, &run2, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );

    verify_retention_preview_under_lock(
        &sub,
        restic_bin,
        &repo_password,
        client,
        &backup_id,
        label,
    );
    verify_retention_update_validation(&cfg_path, client, &bus_name, &backup);

    daemon.stop();
}

#[test]
fn ac_m2_06_6_and_06_7_preview_retention_with_non_exclusive_lock_and_update() {
    run_isolated_test(
        "ac_m2_06_6_and_06_7_preview_retention_with_non_exclusive_lock_and_update",
        "KESTIC_M2_S06_RETENTION",
        |root| {
            let _notif_guard = start_fake_notifications();
            for (label, restic_bin) in restic_binaries_latest() {
                run_retention_preview_and_update_case(root, label, &restic_bin);
            }
        },
    );
}

#[test]
fn ac_m2_07_1_backup_exit_0_runs_automatic_forget_and_prunes() {
    run_isolated_test(
        "ac_m2_07_1_backup_exit_0_runs_automatic_forget_and_prunes",
        "KESTIC_M2_S07_EXIT0",
        |root| {
            let _notif_guard = start_fake_notifications();
            for (label, restic_bin) in restic_binaries_latest() {
                let sub = root.join(label);
                let repo_dir = sub.join("repo");
                let src_dir = sub.join("src");
                fs::create_dir_all(&repo_dir).expect("mkdir repo");
                fs::create_dir_all(&src_dir).expect("mkdir src");

                let bus_name = test_bus_name("M2ForgetOk_", label);
                let daemon = spawn_daemon_on_bus(root, &sub, &bus_name, &restic_bin, None, true);
                let client = &daemon.client;
                let signals = KesticSignalCollector::start(
                    &bus_name,
                    KESTIC_OBJECT_PATH,
                    KESTIC_INTERFACE_V1,
                );

                let dest = Destination::new(
                    format!("Forget Ok Repo ({label})"),
                    DestinationKind::Local { path: repo_dir },
                )
                .expect("dest");
                connect_local_repo(client, &restic_bin, &dest);

                let mut backup = Backup::new(
                    format!("Pruned Docs ({label})"),
                    Source::folder(&src_dir),
                    dest.id,
                )
                .expect("backup");
                backup.retention = RetentionPolicy {
                    keep_last: Some(KeepCount::Count(2)),
                    ..RetentionPolicy::empty()
                };
                let backup_id = add_backup_explicit(client, &bus_name, &backup).expect("AddBackup");

                fs::write(src_dir.join("a.txt"), b"v1\n").expect("write a");
                let r1 = client.start_backup(&backup_id).expect("StartBackup 1");
                assert_eq!(
                    wait_for_run_finished_signal(&signals, &r1, Duration::from_secs(20)).status(),
                    RunStatus::Ok
                );

                fs::write(src_dir.join("b.txt"), b"v2\n").expect("write b");
                let r2 = client.start_backup(&backup_id).expect("StartBackup 2");
                assert_eq!(
                    wait_for_run_finished_signal(&signals, &r2, Duration::from_secs(20)).status(),
                    RunStatus::Ok
                );
                assert_eq!(
                    client
                        .list_backup_snapshots(&backup_id)
                        .expect("snaps 2")
                        .current_snapshots
                        .len(),
                    2
                );

                // Tightening retention to keep_last = 1 + running backup Exit 0 automatically prunes to 1.
                backup.retention = RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                };
                update_backup_explicit(client, &bus_name, &backup)
                    .expect("UpdateBackup keep_last=1");

                fs::write(src_dir.join("c.txt"), b"v3\n").expect("write c");
                let r3 = client.start_backup(&backup_id).expect("StartBackup 3");
                let finished = wait_for_run_finished_signal(&signals, &r3, Duration::from_secs(20));
                assert_eq!(finished.status(), RunStatus::Ok, "[{label}] {finished:?}");
                assert_eq!(finished.exit_code(), Some(0), "[{label}]");

                let detail = client.get_run_detail(&r3).expect("GetRunDetail");
                assert_eq!(
                    detail.run.commands().len(),
                    3,
                    "[{label}] expected backup, retention plan and forget commands: {:?}",
                    detail.run.commands()
                );
                let plan_cmd = &detail.run.commands()[1];
                assert!(
                    plan_cmd.args.contains(&"forget".to_string())
                        && plan_cmd.args.contains(&"--dry-run".to_string()),
                    "[{label}] {:?}",
                    plan_cmd.args
                );
                assert_has_flag_pair(&plan_cmd.args, "--tag", &format!("kestic:{backup_id}"));
                assert_has_flag_pair(&plan_cmd.args, "--group-by", "tags");
                assert_eq!(plan_cmd.exit_code, 0, "[{label}]");
                let forget_cmd = &detail.run.commands()[2];
                assert!(
                    forget_cmd.args.contains(&"forget".to_string()),
                    "[{label}] {:?}",
                    forget_cmd.args
                );
                assert_eq!(forget_cmd.exit_code, 0, "[{label}]");

                let snaps_after = client
                    .list_backup_snapshots(&backup_id)
                    .expect("ListBackupSnapshots after forget");
                assert_eq!(
                    snaps_after.current_snapshots.len(),
                    1,
                    "[{label}] expected snapshots pruned to 1: {:?}",
                    snaps_after.current_snapshots
                );

                let state = client.get_state().expect("GetState");
                assert!(!state.backups[0].pending_forget, "[{label}]");

                daemon.stop();
            }
        },
    );
}

/// A backup that just ended with Exit 3 because of an unreadable file.
struct Exit3Run<'a> {
    sub: &'a Path,
    client: &'a KesticClient,
    signals: &'a KesticSignalCollector,
    backup_id_str: &'a str,
    label: &'a str,
    unreadable: PathBuf,
    detail: kestic_daemon::dbus_api::RunDetailDto,
}

impl Drop for Exit3Run<'_> {
    fn drop(&mut self) {
        // Restore permissions so directory cleanup never hits permission snags.
        let _ = fs::set_permissions(&self.unreadable, fs::Permissions::from_mode(0o644));
    }
}

/// Makes a file unreadable (`chmod 000`) and runs the backup: restic exits 3.
fn run_backup_with_unreadable_file<'a>(
    sub: &'a Path,
    client: &'a KesticClient,
    signals: &'a KesticSignalCollector,
    backup_id_str: &'a str,
    label: &'a str,
) -> Exit3Run<'a> {
    let unreadable = sub.join("src").join("secret_unreadable.txt");
    fs::write(&unreadable, b"cannot read this\n").expect("write unreadable");
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).expect("chmod 000");

    let r2 = client.start_backup(backup_id_str).expect("StartBackup 2");
    let fin2 = wait_for_run_finished_signal(signals, &r2, Duration::from_secs(20));
    assert_eq!(fin2.status(), RunStatus::Warning, "[{label}] {fin2:?}");
    assert_eq!(fin2.exit_code(), Some(3), "[{label}]");
    let detail = client.get_run_detail(&r2).expect("GetRunDetail 2");
    Exit3Run {
        sub,
        client,
        signals,
        backup_id_str,
        label,
        unreadable,
        detail,
    }
}

/// AC-M2-07-2: after Exit 3 `forget` still runs and prunes down to `keep_last = 1`.
fn verify_forget_runs_after_exit_3(run: &Exit3Run<'_>) {
    let label = run.label;
    let detail2 = &run.detail;
    assert_eq!(detail2.run.status(), RunStatus::Warning, "[{label}]");
    assert_eq!(detail2.run.exit_code(), Some(3), "[{label}]");
    assert_eq!(
        detail2.run.commands().len(),
        3,
        "[{label}] retention plan and forget must still run after Exit 3: {:?}",
        detail2.run.commands()
    );
    for cmd in &detail2.run.commands()[1..] {
        assert!(cmd.args.contains(&"forget".to_string()), "[{label}]");
        assert_eq!(cmd.exit_code, 0, "[{label}]");
    }
    assert_eq!(
        run.client
            .list_backup_snapshots(run.backup_id_str)
            .expect("snaps after exit 3")
            .current_snapshots
            .len(),
        1,
        "[{label}]"
    );
}

/// AC-M2-08-1: the run detail and the state list exactly the unreadable path and offer
/// «add to exclude rules». AC-M2-08-2: adding the rule excludes the path, the next run is `ok`.
fn verify_unreadable_files_are_listed_and_excludable(run: &Exit3Run<'_>) {
    let label = run.label;
    let client = run.client;
    let detail2 = &run.detail;
    let state_dir = run.sub.join("state").join("kestic");
    let cfg_path = run.sub.join("cfg").join("kestic").join("config.toml");
    let backup_id = kestic_core::model::BackupId::parse(run.backup_id_str).expect("backup id");

    assert!(
        detail2
            .unreadable_files
            .iter()
            .any(|p| p.ends_with("secret_unreadable.txt")),
        "[{label}] expected unreadable path in {:?}",
        detail2.unreadable_files
    );
    assert_eq!(
        detail2
            .error_action
            .map(kestic_core::restic::RecoveryAction::as_str),
        Some("add_to_excludes"),
        "[{label}]"
    );
    let state2 = client.get_state().expect("GetState after exit 3");
    assert!(
        state2.backups[0]
            .unreadable_files
            .iter()
            .any(|p| p.ends_with("secret_unreadable.txt")),
        "[{label}] {:?}",
        state2.backups[0].unreadable_files
    );

    let unreadable_item = detail2.unreadable_files[0].clone();
    let preview = client
        .add_exclude_rule_for_item(run.backup_id_str, &unreadable_item)
        .expect("AddExcludeRuleForItem");
    assert!(!preview.is_dir, "[{label}]");
    assert_eq!(preview.rule, unreadable_item, "[{label}]");

    let reloaded = load_config(&cfg_path).expect("reload config");
    assert!(
        reloaded.backups[0]
            .excludes
            .lines
            .contains(&unreadable_item),
        "[{label}]"
    );
    let excl_content =
        fs::read_to_string(exclude_file_path(&state_dir, &backup_id)).expect("read exclude file");
    assert!(
        excl_content.contains(&unreadable_item),
        "[{label}] {excl_content}"
    );

    let r3 = client
        .start_backup(run.backup_id_str)
        .expect("StartBackup 3");
    let fin3 = wait_for_run_finished_signal(run.signals, &r3, Duration::from_secs(20));
    assert_eq!(fin3.status(), RunStatus::Ok, "[{label}] {fin3:?}");
    assert_eq!(fin3.exit_code(), Some(0), "[{label}]");
    let detail3 = client.get_run_detail(&r3).expect("GetRunDetail 3");
    assert!(
        detail3.unreadable_files.is_empty(),
        "[{label}] {:?}",
        detail3.unreadable_files
    );
}

fn run_exit_3_case(
    root: &Path,
    label: &str,
    restic_bin: &Path,
    verify: impl FnOnce(&Exit3Run<'_>),
) {
    let sub = root.join(label);
    let repo_dir = sub.join("repo");
    let src_dir = sub.join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("readable.txt"), b"readable content\n").expect("write readable");

    let bus_name = test_bus_name("M2Exit3_", label);
    let daemon = spawn_daemon_on_bus(root, &sub, &bus_name, restic_bin, None, true);
    let client = &daemon.client;
    let signals = KesticSignalCollector::start(&bus_name, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);

    let dest = Destination::new(
        format!("Exit3 Repo ({label})"),
        DestinationKind::Local { path: repo_dir },
    )
    .expect("dest");
    connect_local_repo(client, restic_bin, &dest);

    let mut backup = Backup::new(
        format!("Exit3 Docs ({label})"),
        Source::folder(&src_dir),
        dest.id,
    )
    .expect("backup");
    backup.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    let backup_id_str = add_backup_explicit(client, &bus_name, &backup).expect("AddBackup");

    // Run 1 produces 1 clean snapshot.
    let r1 = client.start_backup(&backup_id_str).expect("StartBackup 1");
    assert_eq!(
        wait_for_run_finished_signal(&signals, &r1, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );

    verify(&run_backup_with_unreadable_file(
        &sub,
        client,
        &signals,
        &backup_id_str,
        label,
    ));

    daemon.stop();
}

#[test]
fn ac_m2_07_2_exit_3_still_runs_forget_dual_restic() {
    if is_running_as_root() {
        eprintln!("skipping chmod 000 Exit 3 test because running as root (euid == 0)");
        return;
    }

    run_isolated_test(
        "ac_m2_07_2_exit_3_still_runs_forget_dual_restic",
        "KESTIC_M2_S07_EXIT3",
        |root| {
            let _notif_guard = start_fake_notifications();
            for (label, restic_bin) in restic_binaries_all(VersionDependent::ExitCodes) {
                run_exit_3_case(root, label, &restic_bin, verify_forget_runs_after_exit_3);
            }
        },
    );
}

#[test]
fn ac_m2_08_1_08_2_exit_3_lists_unreadable_files_and_add_to_excludes_dual_restic() {
    if is_running_as_root() {
        eprintln!("skipping chmod 000 Exit 3 test because running as root (euid == 0)");
        return;
    }

    run_isolated_test(
        "ac_m2_08_1_08_2_exit_3_lists_unreadable_files_and_add_to_excludes_dual_restic",
        "KESTIC_M2_S08_EXIT3",
        |root| {
            let _notif_guard = start_fake_notifications();
            for (label, restic_bin) in restic_binaries_all(VersionDependent::ExitCodes) {
                run_exit_3_case(
                    root,
                    label,
                    &restic_bin,
                    verify_unreadable_files_are_listed_and_excludable,
                );
            }
        },
    );
}

struct Lock11Ctx<'a> {
    sub: &'a Path,
    restic_bin: &'a Path,
    repo_password: &'a str,
    client: &'a KesticClient,
    signals: &'a KesticSignalCollector,
    dest_id: &'a str,
    backup_id_str: &'a str,
    label: &'a str,
}

fn verify_exit_11_under_non_exclusive_lock(ctx: &Lock11Ctx<'_>) {
    let repo_dir = ctx.sub.join("repo");
    let src_dir = ctx.sub.join("src");
    let state_dir = ctx.sub.join("state").join("kestic");
    let backup_id = kestic_core::model::BackupId::parse(ctx.backup_id_str).expect("backup id");
    let label = ctx.label;

    // AC-M2-07-3: Start non-exclusive `restic backup --stdin` lock holder, then run Kestic backup.
    fs::write(src_dir.join("two.txt"), b"second\n").expect("write two");
    let lock_holder = NonExclusiveLockHolder::start(ctx.restic_bin, &repo_dir, ctx.repo_password);

    let r2 = ctx
        .client
        .start_backup(ctx.backup_id_str)
        .expect("StartBackup 2");
    let fin2 = wait_for_run_finished_signal(ctx.signals, &r2, Duration::from_secs(20));
    assert_eq!(fin2.status(), RunStatus::Warning, "[{label}] {fin2:?}");
    assert_eq!(fin2.exit_code(), Some(0), "[{label}] backup exited 0");

    let detail2 = ctx.client.get_run_detail(&r2).expect("GetRunDetail 2");
    assert_eq!(detail2.run.commands().len(), 3, "[{label}]");
    assert_eq!(detail2.run.commands()[0].exit_code, 0, "[{label}]");
    assert_eq!(
        detail2.run.commands()[1].exit_code,
        0,
        "[{label}] the retention plan runs without lock: {:?}",
        detail2.run.commands()[1]
    );
    assert_eq!(
        detail2.run.commands()[2].exit_code,
        11,
        "[{label}] forget must hit Exit 11 under non-exclusive lock: {:?}",
        detail2.run.commands()[2]
    );
    let lock_summary = fin2.summary_message().unwrap_or("");
    assert!(
        lock_summary.contains("locked"),
        "[{label}] expected locked summary_message on Exit 11 forget, got: {:?}",
        fin2.summary_message()
    );

    let state2 = ctx.client.get_state().expect("GetState pending_forget");
    assert!(
        state2.backups[0].pending_forget,
        "[{label}] pending_forget must be true"
    );
    let hist = RunHistory::open(&state_dir).expect("open RunHistory");
    assert!(
        hist.is_pending_forget(&backup_id)
            .expect("check persisted pending_forget"),
        "[{label}] pending_forget must be persisted in history.db"
    );
    drop(hist);

    // 2 snapshots exist because forget failed with Exit 11.
    assert_eq!(
        ctx.client
            .list_backup_snapshots(ctx.backup_id_str)
            .expect("snaps before maint")
            .current_snapshots
            .len(),
        2,
        "[{label}]"
    );

    lock_holder.release(&repo_dir);
}

fn verify_exit_11_catchup_paths(ctx: &Lock11Ctx<'_>) {
    let repo_dir = ctx.sub.join("repo");
    let src_dir = ctx.sub.join("src");
    let label = ctx.label;

    // AC-M2-07-4, catch-up path 1: RunDestinationMaintenance executes catch-up forget & clears pending_forget.
    let maint_id = ctx
        .client
        .run_destination_maintenance(ctx.dest_id)
        .expect("RunDestinationMaintenance");
    let maint_fin = wait_for_run_finished_signal(ctx.signals, &maint_id, Duration::from_secs(20));
    assert_eq!(maint_fin.status(), RunStatus::Ok, "[{label}] {maint_fin:?}");
    assert!(
        matches!(maint_fin.kind(), RunKind::Maintenance),
        "[{label}] {:?}",
        maint_fin.kind()
    );

    let state_after_maint = ctx.client.get_state().expect("GetState after maint");
    assert!(
        !state_after_maint.backups[0].pending_forget,
        "[{label}] pending_forget must clear after maintenance"
    );
    assert_eq!(
        ctx.client
            .list_backup_snapshots(ctx.backup_id_str)
            .expect("snaps after maint")
            .current_snapshots
            .len(),
        1,
        "[{label}] maintenance forget must prune back to keep_last=1"
    );

    // AC-M2-07-4, catch-up path 2: trigger pending_forget again, release lock, then next backup clears it.
    fs::write(src_dir.join("three.txt"), b"third\n").expect("write three");
    let lock_holder2 = NonExclusiveLockHolder::start(ctx.restic_bin, &repo_dir, ctx.repo_password);
    let r3 = ctx
        .client
        .start_backup(ctx.backup_id_str)
        .expect("StartBackup 3");
    let fin3 = wait_for_run_finished_signal(ctx.signals, &r3, Duration::from_secs(20));
    assert_eq!(fin3.status(), RunStatus::Warning, "[{label}]");
    assert!(
        ctx.client.get_state().expect("GetState").backups[0].pending_forget,
        "[{label}]"
    );
    lock_holder2.release(&repo_dir);

    fs::write(src_dir.join("four.txt"), b"fourth\n").expect("write four");
    let r4 = ctx
        .client
        .start_backup(ctx.backup_id_str)
        .expect("StartBackup 4");
    let fin4 = wait_for_run_finished_signal(ctx.signals, &r4, Duration::from_secs(20));
    assert_eq!(fin4.status(), RunStatus::Ok, "[{label}] {fin4:?}");
    assert!(
        !ctx.client
            .get_state()
            .expect("GetState after next backup")
            .backups[0]
            .pending_forget,
        "[{label}] next backup must clear pending_forget"
    );
    assert_eq!(
        ctx.client
            .list_backup_snapshots(ctx.backup_id_str)
            .expect("snaps after r4")
            .current_snapshots
            .len(),
        1,
        "[{label}]"
    );
}

fn run_lock11_case(root: &Path, label: &str, restic_bin: &Path) {
    let sub = root.join(label);
    let repo_dir = sub.join("repo");
    let src_dir = sub.join("src");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("one.txt"), b"first\n").expect("write one");

    let bus_name = test_bus_name("M2Lock11_", label);
    let daemon = spawn_daemon_on_bus(root, &sub, &bus_name, restic_bin, None, true);
    let client = &daemon.client;
    let signals = KesticSignalCollector::start(&bus_name, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);

    let dest = Destination::new(
        format!("Lock11 Repo ({label})"),
        DestinationKind::Local { path: repo_dir },
    )
    .expect("dest");
    let repo_password = connect_local_repo(client, restic_bin, &dest);
    let dest_id = dest.id.as_str().to_string();

    let mut backup = Backup::new(
        format!("Lock11 Docs ({label})"),
        Source::folder(&src_dir),
        dest.id,
    )
    .expect("backup");
    backup.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    let backup_id_str = add_backup_explicit(client, &bus_name, &backup).expect("AddBackup");

    // Initial backup -> 1 snapshot, Ok.
    let r1 = client.start_backup(&backup_id_str).expect("StartBackup 1");
    assert_eq!(
        wait_for_run_finished_signal(&signals, &r1, Duration::from_secs(20)).status(),
        RunStatus::Ok
    );

    let ctx = Lock11Ctx {
        sub: &sub,
        restic_bin,
        repo_password: &repo_password,
        client,
        signals: &signals,
        dest_id: &dest_id,
        backup_id_str: &backup_id_str,
        label,
    };
    verify_exit_11_under_non_exclusive_lock(&ctx);
    verify_exit_11_catchup_paths(&ctx);

    daemon.stop();
}

#[test]
fn ac_m2_07_3_and_07_4_non_exclusive_lock_forget_exit_11_pending_forget_and_catchup_dual_restic() {
    run_isolated_test(
        "ac_m2_07_3_and_07_4_non_exclusive_lock_forget_exit_11_pending_forget_and_catchup_dual_restic",
        "KESTIC_M2_S07_LOCK11",
        |root| {
            let _notif_guard = start_fake_notifications();
            for (label, restic_bin) in restic_binaries_all(VersionDependent::ExitCodes) {
                run_lock11_case(root, label, &restic_bin);
            }
        },
    );
}

#[test]
fn ac_m2_07_5_backup_exit_1_does_not_run_forget_and_ends_error() {
    run_isolated_test(
        "ac_m2_07_5_backup_exit_1_does_not_run_forget_and_ends_error",
        "KESTIC_M2_S07_EXIT1",
        |root| {
            let _notif_guard = start_fake_notifications();
            for (label, restic_bin) in restic_binaries_latest() {
                let sub = root.join(label);
                let repo_dir = sub.join("repo");
                let src_dir = sub.join("src");
                fs::create_dir_all(&repo_dir).expect("mkdir repo");
                fs::create_dir_all(&src_dir).expect("mkdir src");
                fs::write(src_dir.join("data.txt"), b"hello\n").expect("write data");

                let bus_name = test_bus_name("M2Exit1_", label);
                let wrapper = ResticWrapper::create(&sub.join("wrapper"), &restic_bin);
                let daemon = spawn_daemon_on_bus(root, &sub, &bus_name, &wrapper.path, None, true);
                let client = &daemon.client;
                let signals = KesticSignalCollector::start(
                    &bus_name,
                    KESTIC_OBJECT_PATH,
                    KESTIC_INTERFACE_V1,
                );

                let dest = Destination::new(
                    format!("Exit1 Repo ({label})"),
                    DestinationKind::Local { path: repo_dir },
                )
                .expect("dest");
                connect_local_repo(client, &restic_bin, &dest);

                let mut backup = Backup::new(
                    format!("Exit1 Docs ({label})"),
                    Source::folder(&src_dir),
                    dest.id,
                )
                .expect("backup");
                backup.retention = RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                };
                let backup_id = client.add_backup(&backup).expect("AddBackup");
                let setup_entries = wrapper.entries().len();

                wrapper.fail(
                    "backup",
                    1,
                    r#"{"message_type":"exit_error","code":1,"message":"simulated fatal backup failure"}"#,
                );

                let r1 = client.start_backup(&backup_id).expect("StartBackup");
                let fin = wait_for_run_finished_signal(&signals, &r1, Duration::from_secs(20));
                assert_eq!(fin.status(), RunStatus::Error, "[{label}] {fin:?}");
                assert_eq!(fin.exit_code(), Some(1), "[{label}]");

                let detail = client.get_run_detail(&r1).expect("GetRunDetail");
                assert_eq!(detail.run.status(), RunStatus::Error, "[{label}]");
                assert_eq!(
                    detail.run.commands().len(),
                    1,
                    "[{label}] forget must NOT run on backup Exit 1: {:?}",
                    detail.run.commands()
                );
                assert!(
                    detail.run.commands()[0]
                        .args
                        .contains(&"backup".to_string()),
                    "[{label}]"
                );

                // Whatever restic calls the setup of the destination made, they are not the run's.
                let subcmds: Vec<String> = wrapper
                    .entries()
                    .into_iter()
                    .skip(setup_entries)
                    .filter(|e| e.kind == 'S' && e.sub != "version")
                    .map(|e| e.sub)
                    .collect();
                assert_eq!(
                    subcmds,
                    vec!["backup"],
                    "[{label}] only backup must be invoked, never forget: {subcmds:?}"
                );

                daemon.stop();
            }
        },
    );
}

/// Starts a backup run and waits until it has ended.
fn run_to_end(client: &KesticClient, backup_id: &BackupId) -> Run {
    let run_id = client
        .start_backup(backup_id.as_str())
        .expect("StartBackup");
    let state = wait_for_state(client, Duration::from_secs(30), "run ended", |s| {
        s.recent_runs.iter().any(|r| {
            r.id().as_str() == run_id
                && matches!(
                    r.status(),
                    RunStatus::Ok | RunStatus::Warning | RunStatus::Error
                )
        })
    });
    state
        .recent_runs
        .into_iter()
        .find(|r| r.id().as_str() == run_id)
        .expect("ended run")
}

/// The arguments after the subcommand `forget`.
fn after_forget(cmd: &CommandRecord) -> Vec<String> {
    let pos = cmd
        .args
        .iter()
        .position(|a| a == "forget")
        .unwrap_or_else(|| panic!("no forget in {:?}", cmd.args));
    cmd.args[pos + 1..].to_vec()
}

/// AC-M6-17-4: after a backup run whose retention removed a snapshot, the run detail and the
/// run history (a) show both calls, `forget --dry-run --json …` and `forget <id…>`, each with
/// its start time and exit code, and (b) no shown command contains the repository password.
#[test]
fn ac_m6_17_4_run_detail_shows_plan_and_forget() {
    run_isolated_test(
        "ac_m6_17_4_run_detail_shows_plan_and_forget",
        "KESTIC_M6_17_4_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let label = variant.label;
                let sub = variant.sub("M6R4");
                let bus = variant.bus_name("M6R4");
                let daemon =
                    spawn_test_daemon(root, TestDaemonOpts::on_request(&sub, &bus, &variant.bin));
                let client = &daemon.client;
                let (dest, password) = add_local_destination(
                    client,
                    &variant.bin,
                    &root.join(&sub).join("repo"),
                    "Repo",
                    |_| {},
                );
                let src_dir = root.join(&sub).join("src");
                let backup = add_folder_backup(client, &src_dir, &dest.id, "Docs", |b| {
                    b.schedule = Schedule::ManualOnly;
                    b.retention = RetentionPolicy {
                        keep_last: Some(KeepCount::Count(1)),
                        ..RetentionPolicy::empty()
                    };
                });

                let first = run_to_end(client, &backup.id);
                assert_eq!(
                    first.status(),
                    RunStatus::Ok,
                    "{label}: first run {first:?}"
                );
                let first_snapshot = first
                    .stats()
                    .as_ref()
                    .and_then(|s| s.snapshot_id.clone())
                    .expect("first snapshot ID");
                fs::write(src_dir.join("data.txt"), "second").expect("change source");
                let second = run_to_end(client, &backup.id);
                assert_eq!(
                    second.status(),
                    RunStatus::Ok,
                    "{label}: second run {second:?}"
                );

                let detail = client
                    .get_run_detail(second.id().as_str())
                    .expect("GetRunDetail");
                let commands = &detail.run.commands();
                assert_eq!(
                    commands.len(),
                    3,
                    "{label}: (a) backup, plan and forget: {commands:?}"
                );
                let (plan, forget) = (&commands[1], &commands[2]);
                let plan_args = after_forget(plan);
                assert!(
                    plan_args.iter().any(|a| a == "--dry-run")
                        && plan.args.iter().any(|a| a == "--json"),
                    "{label}: (a) the plan is `forget --dry-run --json`: {:?}",
                    plan.args
                );
                assert_has_flag_pair(&plan_args, "--tag", &backup.tag());
                assert_eq!(
                    after_forget(forget),
                    vec![first_snapshot.as_str().to_owned()],
                    "{label}: (a) `forget <id…>` names the removed snapshot"
                );
                let started = detail.run.started_at();
                let finished = detail.run.finished_at().expect("finished run");
                for cmd in [plan, forget] {
                    assert!(
                        cmd.started_at >= started && cmd.started_at <= finished,
                        "{label}: (a) start time within the run: {cmd:?}"
                    );
                    assert_eq!(cmd.exit_code, 0, "{label}: (a) exit code: {cmd:?}");
                }
                assert!(
                    plan.started_at <= forget.started_at,
                    "{label}: (a) the plan starts first"
                );
                let shown = &detail.transparent_commands;
                assert_eq!(
                    shown.len(),
                    3,
                    "{label}: (a) three shown commands: {shown:?}"
                );
                assert!(
                    shown[1].contains(" forget ") && shown[1].contains("--dry-run"),
                    "{label}: (a) the plan is shown: {}",
                    shown[1]
                );
                assert!(
                    shown[2].contains(" forget ") && shown[2].contains(first_snapshot.as_str()),
                    "{label}: (a) `forget <id…>` is shown: {}",
                    shown[2]
                );
                for text in shown
                    .iter()
                    .cloned()
                    .chain(commands.iter().flat_map(|c| c.args.clone()))
                {
                    assert!(
                        !text.contains(&password),
                        "{label}: (b) no repository password in a shown command"
                    );
                }

                let run_id: RunId = second.id().clone();
                daemon.stop();
                let (_, state_dir) = daemon_paths(root, &sub);
                let stored = RunHistory::open(&state_dir)
                    .expect("open run history")
                    .get_run(&run_id)
                    .expect("read run history")
                    .expect("run in history");
                assert_eq!(
                    &stored.commands(),
                    commands,
                    "{label}: (a) the history holds the same calls with time and exit code"
                );
            }
        },
    );
}

const START: OffsetDateTime = datetime!(2026-12-10 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

fn create_untagged_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    source: &Path,
    time_str: &str,
) {
    let out = Command::new(restic)
        .env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD", password)
        .args([
            "backup",
            source.to_str().expect("utf8 path"),
            "--host",
            "legacy-host",
            "--time",
            time_str,
        ])
        .output()
        .expect("run restic backup");
    assert!(
        out.status.success(),
        "raw restic backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn ac_m8_547_3_maintenance_untagged_retention_and_kestic_protection() {
    run_isolated_test(
        "ac_m8_547_3_maintenance_untagged_retention_and_kestic_protection",
        "KESTIC_M8_547_3_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |_| {});
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();
            let restic_bin = &rig.variant.bin;

            // Create 1 Kestic backup snapshot + explicit kestic-meta snapshot.
            let run_id = client.start_backup(fx.backup.id.as_str()).expect("backup");
            let b_run = wait_for_run_finished(client, &run_id, TIMEOUT);
            assert_eq!(b_run.status(), RunStatus::Ok);

            let meta_src = root.join("meta-src");
            fs::create_dir_all(&meta_src).expect("mkdir meta");
            fs::write(meta_src.join("meta.json"), b"{}").expect("write meta");
            let meta_tag = format!("kestic-meta:{}", fx.backup.id.as_str());
            let meta_out = Command::new(restic_bin)
                .env("RESTIC_REPOSITORY", &fx.repo_dir)
                .env("RESTIC_PASSWORD", &fx.password)
                .args([
                    "backup",
                    meta_src.to_str().expect("utf8 path"),
                    "--host",
                    "legacy-host",
                    "--tag",
                    &meta_tag,
                ])
                .output()
                .expect("create meta snap");
            assert!(meta_out.status.success());

            let legacy_src = root.join("legacy-src");
            fs::create_dir_all(&legacy_src).expect("mkdir");

            // Create 3 untagged snapshots in the same repo with the same host & path.
            fs::write(legacy_src.join("a.txt"), b"v1").expect("write");
            create_untagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                "2026-11-01 10:00:00",
            );
            fs::write(legacy_src.join("a.txt"), b"v2").expect("write");
            create_untagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                "2026-11-02 10:00:00",
            );
            fs::write(legacy_src.join("a.txt"), b"v3").expect("write");
            create_untagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                "2026-11-03 10:00:00",
            );

            // (a) Default disabled: maintenance leaves all 3 untagged snapshots untouched.
            let m1 = client
                .run_destination_maintenance(dest_id)
                .expect("maint disabled");
            let m1_run = wait_for_run_finished(client, &m1, TIMEOUT);
            assert_eq!(m1_run.status(), RunStatus::Ok);
            let listed_before = client
                .list_destination_snapshots(dest_id)
                .expect("list before");
            assert_eq!(listed_before.unassigned.len(), 3);

            // (b) Enable opt-in untagged retention with keep_last = 1.
            let cfg = UntaggedRetentionConfig {
                enabled: true,
                tag_filter: None,
                policy: RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                },
            };
            client
                .update_destination_untagged_retention(dest_id, &cfg)
                .expect("enable untagged retention");

            let m2 = client
                .run_destination_maintenance(dest_id)
                .expect("maint enabled");
            let m2_run = wait_for_run_finished(client, &m2, TIMEOUT);
            assert_eq!(m2_run.status(), RunStatus::Ok);

            // (c) Only 1 untagged snapshot remains; Kestic backup snapshot AND kestic-meta:*
            // snapshots remain untouched in the repository.
            let listed_after = client
                .list_destination_snapshots(dest_id)
                .expect("list after");
            assert_eq!(listed_after.unassigned.len(), 1);
            let backup_snaps = client
                .list_backup_snapshots(fx.backup.id.as_str())
                .expect("backup snaps");
            assert_eq!(backup_snaps.current_snapshots.len(), 1);

            let raw_out = Command::new(restic_bin)
                .env("RESTIC_REPOSITORY", &fx.repo_dir)
                .env("RESTIC_PASSWORD", &fx.password)
                .args(["snapshots", "--json"])
                .output()
                .expect("raw restic snapshots");
            assert!(raw_out.status.success());
            let raw_snaps: Vec<serde_json::Value> =
                serde_json::from_slice(&raw_out.stdout).expect("parse snapshots json");
            let meta_tag = format!("kestic-meta:{}", fx.backup.id.as_str());
            assert!(
                raw_snaps.iter().any(|s| {
                    s["tags"]
                        .as_array()
                        .is_some_and(|t| t.iter().any(|v| v.as_str() == Some(meta_tag.as_str())))
                }),
                "kestic-meta snapshot must remain untouched"
            );
            assert!(
                m2_run
                    .commands()
                    .iter()
                    .any(|c| c.args.windows(2).any(|w| w == ["--group-by", "host,paths"])),
                "maintenance run must record untagged --group-by host,paths forget command"
            );
            rig.daemon.stop();
        },
    );
}

struct ChmodRestoreGuard(Vec<PathBuf>);

impl Drop for ChmodRestoreGuard {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
        }
    }
}

/// AC-M9-155-2 (TG-02): Real `restic` (0.18.0 and latest) with unreadable (`chmod 0o000`) source
/// files emits live JSON `error` lines on stderr, increments `RunProgress.errors`, updates
/// `JobViewV3` with the error count, and finishes with `RunStatus::Warning` (exit 3) and
/// `unreadable_files` populated.
#[test]
fn ac_m9_155_2_real_restic_unreadable_file_live_errors_dual_restic() {
    if is_running_as_root() {
        eprintln!("skipping chmod 000 TG-02 test because running as root (euid == 0)");
        return;
    }

    run_isolated_test(
        "ac_m9_155_2_real_restic_unreadable_file_live_errors_dual_restic",
        "KESTIC_M9_155_2_REAL_RESTIC_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let job_view = FakeJobViewHandle::start("org.kde.JobViewServer");
            let t0 = time::macros::datetime!(2026-12-01 12:00:00 UTC);

            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M9-155-2"))
            {
                let sub = variant.sub("TG02");
                let bus = variant.bus_name("TG02");
                let rig = DaemonRig::start_on(root, &variant, &sub, &bus, t0, |o| {
                    o.enable_job_view = true;
                });
                let client = &rig.daemon.client;
                let signals =
                    KesticSignalCollector::start(&bus, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);

                let repo_dir = root.join(&sub).join("repo");
                let src_dir = root.join(&sub).join("src");
                fs::create_dir_all(&repo_dir).expect("mkdir repo");
                fs::create_dir_all(&src_dir).expect("mkdir src");
                fs::write(src_dir.join("readable.txt"), b"readable content\n")
                    .expect("write readable");
                let u1 = src_dir.join("unreadable_a.txt");
                let u2 = src_dir.join("unreadable_b.txt");
                fs::write(&u1, b"secret a\n").expect("write u1");
                fs::write(&u2, b"secret b\n").expect("write u2");
                fs::set_permissions(&u1, fs::Permissions::from_mode(0o000)).expect("chmod u1");
                fs::set_permissions(&u2, fs::Permissions::from_mode(0o000)).expect("chmod u2");
                let _chmod_guard = ChmodRestoreGuard(vec![u1, u2]);

                let dest = Destination::new(
                    format!("TG02 Repo ({})", variant.label),
                    DestinationKind::Local { path: repo_dir },
                )
                .expect("dest");
                connect_local_repo(client, &variant.bin, &dest);

                let backup = Backup::new(
                    format!("TG02 Docs ({})", variant.label),
                    Source::folder(&src_dir),
                    dest.id,
                )
                .expect("backup");
                let backup_id = client.add_backup(&backup).expect("AddBackup");

                job_view.recorder.updates.lock().expect("lock").clear();
                let run_id = client.start_backup(&backup_id).expect("StartBackup");
                let fin = wait_for_run_finished_signal(&signals, &run_id, Duration::from_secs(30));

                assert_eq!(fin.status(), RunStatus::Warning, "[{}]", variant.label);
                assert_eq!(fin.exit_code(), Some(3), "[{}]", variant.label);

                let progress_errors: Vec<u64> = signals
                    .snapshot()
                    .into_iter()
                    .filter_map(|s| match s {
                        CapturedKesticSignal::RunProgress(p) if p.run_id == run_id => {
                            Some(p.errors)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(
                    progress_errors.contains(&1) && progress_errors.contains(&2),
                    "[{}] expected live RunProgress errors 1 and 2, got {progress_errors:?}",
                    variant.label
                );

                wait_until_within(Duration::from_secs(5), "JobView shows 2 errors", || {
                    job_view
                        .recorder
                        .updates
                        .lock()
                        .expect("lock")
                        .iter()
                        .any(|(_, msg)| msg.contains("2 errors"))
                });

                let detail = client.get_run_detail(&run_id).expect("GetRunDetail");
                assert!(
                    detail
                        .unreadable_files
                        .iter()
                        .any(|p| p.ends_with("unreadable_a.txt"))
                        && detail
                            .unreadable_files
                            .iter()
                            .any(|p| p.ends_with("unreadable_b.txt")),
                    "[{}] expected both unreadable files in {:?}",
                    variant.label,
                    detail.unreadable_files
                );

                drop(_chmod_guard);
                rig.daemon.stop();
            }
        },
    );
}
