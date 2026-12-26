// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup excludes, dry-run, drive source checks, and editor schedule saves over D-Bus:
//! `UpdateBackup` validation/exclude generation (`AC-M2-02-5`, `AC-M2-02-6`, `AC-M3-14-8`),
//! dry-run and stopped-server preflight (`AC-M2-04-1`, `AC-M2-04-3`), drive source availability
//! (`AC-M2-09-1`, `AC-M2-09-2`), and schedule re-planning (`AC-M3-14-7`).

use crate::common;
use common::daemon_rig::{TestDaemon, TestDaemonOpts, TickClock, spawn_test_daemon};
use common::fakes::{
    StdFakes, fetch_dbusmenu_items, start_fake_notifications, start_fake_sni_watcher,
    wait_for_sni_service,
};
use common::fixtures::{add_local_backup, connect_local_repo, connect_rest_repo};
use common::isolation::{latest_variant, restic_binaries_latest, run_isolated_test};
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, UpdateNow, assert_dbus_error_name,
    backup_revision, backup_summary,
};
use kestic_core::backup::exclude_file_path;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, ExcludeRules, ResticProvider, RetentionPolicy,
    Run, RunStatus, Schedule, Source, SourceIdentity, SourceKind, TimeOfDay, Weekday,
};
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use kestic_daemon::dbus_api::{
    KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient,
};
use kestic_i18n::codes::BlockedReason;
use kestic_test_support::bus::test_bus_name;
use kestic_test_support::config::load_config;
use kestic_test_support::tools::{RestServerGuard, install_marker_spy};
use kestic_test_support::wait::wait_for_value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use time::macros::datetime;
use zbus::{Connection, block_on};

pub(super) fn retention_to_explicit_json(ret: &RetentionPolicy) -> serde_json::Value {
    serde_json::json!({
        "keep_last": ret.keep_last,
        "keep_hourly": ret.keep_hourly,
        "keep_daily": ret.keep_daily,
        "keep_weekly": ret.keep_weekly,
        "keep_monthly": ret.keep_monthly,
        "keep_yearly": ret.keep_yearly,
        "keep_within": ret.keep_within,
        "keep_within_hourly": ret.keep_within_hourly,
        "keep_within_daily": ret.keep_within_daily,
        "keep_within_weekly": ret.keep_within_weekly,
        "keep_within_monthly": ret.keep_within_monthly,
        "keep_within_yearly": ret.keep_within_yearly,
    })
}

pub(super) fn backup_to_explicit_json(backup: &Backup) -> String {
    let mut val = serde_json::to_value(backup).expect("serialize backup");
    val["retention"] = retention_to_explicit_json(&backup.retention);
    serde_json::to_string(&val).expect("serialize backup json")
}

pub(super) fn add_backup_explicit(
    client: &KesticClient,
    bus_name: &str,
    backup: &Backup,
) -> Result<String, zbus::Error> {
    let json = backup_to_explicit_json(backup);
    let conn = client.connection().clone();
    let bus = bus_name.to_string();
    block_on(async move {
        let proxy =
            zbus::Proxy::new(&conn, bus.as_str(), KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1).await?;
        proxy.call("AddBackup", &(json,)).await
    })
}

pub(super) fn update_backup_explicit(
    client: &KesticClient,
    bus_name: &str,
    backup: &Backup,
) -> Result<(), zbus::Error> {
    let json = backup_to_explicit_json(backup);
    let revision = backup_revision(client, backup);
    let conn = client.connection().clone();
    let bus = bus_name.to_string();
    block_on(async move {
        let proxy =
            zbus::Proxy::new(&conn, bus.as_str(), KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1).await?;
        let _new_revision: String = proxy.call("UpdateBackup", &(json, revision)).await?;
        Ok(())
    })
}

pub(super) fn spawn_daemon_on_bus(
    root: &Path,
    sub_dir: &Path,
    bus_name: &str,
    restic_path: &Path,
    mount_inspector: Option<Arc<dyn kestic_core::mount::MountInspector>>,
    assume_sni_available: bool,
) -> TestDaemon {
    // `sub_dir` is absolute, so it replaces `root` in the sandbox path.
    let sub = sub_dir.to_string_lossy();
    spawn_test_daemon(
        root,
        TestDaemonOpts {
            mount_inspector,
            assume_sni_available,
            ..TestDaemonOpts::on_request(&sub, bus_name, restic_path)
        },
    )
}

pub(super) fn wait_for_run_finished_signal(
    signals: &KesticSignalCollector,
    run_id: &str,
    timeout: Duration,
) -> Run {
    let captured = signals.wait_until(timeout, |sigs| {
        sigs.iter().any(|s| {
            if let CapturedKesticSignal::RunUpdated(json) = s
                && let Ok(run) = serde_json::from_str::<Run>(json)
            {
                return run.id().as_str() == run_id && run.status() != RunStatus::Running;
            }
            false
        })
    });
    captured
        .iter()
        .rev()
        .find_map(|s| {
            if let CapturedKesticSignal::RunUpdated(json) = s
                && let Ok(run) = serde_json::from_str::<Run>(json)
                && run.id().as_str() == run_id
                && run.status() != RunStatus::Running
            {
                return Some(run);
            }
            None
        })
        .expect("finished RunUpdated signal")
}

/// AC-M2-02-5, AC-M2-02-6 & AC-M3-14-8: `UpdateBackup` validates in `core` before writing
/// `config.toml` (leaving it unchanged on invalid input) and regenerates exclude files on save.
#[test]
fn ac_m2_02_5_and_02_6_update_backup_validates_writes_config_and_regenerates_excludes() {
    run_isolated_test(
        "ac_m2_02_5_and_02_6_update_backup_validates_writes_config_and_regenerates_excludes",
        "KESTIC_M2_S02_EXCLUDES",
        |root| {
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");
            let daemon = spawn_daemon_on_bus(root, root, KESTIC_BUS_NAME, &restic_bin, None, true);
            let client = &daemon.client;

            let cfg_path = root.join("cfg").join("kestic").join("config.toml");
            let state_dir = root.join("state").join("kestic");
            let repo_dir = root.join("repo-excl");
            let src_dir = root.join("home").join("docs");
            let home_sub_excl = root.join("home").join("Downloads");
            let outside_excl = root.join("external-cache");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::create_dir_all(&home_sub_excl).expect("mkdir home downloads");
            fs::create_dir_all(&outside_excl).expect("mkdir outside");

            let dest = Destination::new(
                "Local Excludes Repo",
                DestinationKind::Local { path: repo_dir },
            )
            .expect("dest");
            connect_local_repo(client, &restic_bin, &dest);

            let mut backup =
                Backup::new("Docs", Source::folder(&src_dir), dest.id).expect("valid backup");
            backup.excludes = ExcludeRules::from_text("*.log");
            let backup_id_str = client.add_backup(&backup).expect("AddBackup");
            let backup_id = kestic_core::model::BackupId::parse(&backup_id_str).expect("backup id");
            let excl_file = exclude_file_path(&state_dir, &backup_id);

            assert_eq!(
                fs::read_to_string(&excl_file).expect("initial exclude file"),
                "*.log\n"
            );

            // AC-M2-02-5: Valid UpdateBackup writes config.toml and regenerates `<state>/excludes/<backup-id>.txt`.
            let mut updated = backup;
            updated.excludes = ExcludeRules {
                folders: vec![
                    home_sub_excl.to_string_lossy().into_owned(),
                    outside_excl.to_string_lossy().into_owned(),
                ],
                lines: vec!["*.tmp".to_string(), "**/build/**".to_string()],
                exclude_caches: true,
                exclude_trash: true,
                exclude_larger_than: Some("250M".to_string()),
                ignore_case: false,
                exclude_if_present: vec![".nobackup".to_string()],
                ..ExcludeRules::default()
            };
            client
                .update_backup_now(&updated)
                .expect("UpdateBackup valid excludes");

            let persisted = load_config(&cfg_path).expect("reload config.toml");
            assert_eq!(persisted.backups.len(), 1);
            assert_eq!(
                persisted.backups[0].excludes.folders,
                vec![
                    "$HOME/Downloads".to_string(),
                    outside_excl.to_string_lossy().into_owned(),
                ]
            );
            assert_eq!(
                persisted.backups[0].excludes.lines,
                vec!["*.tmp".to_string(), "**/build/**".to_string()]
            );
            assert!(persisted.backups[0].excludes.exclude_caches);
            assert_eq!(
                persisted.backups[0].excludes.exclude_larger_than.as_deref(),
                Some("250M")
            );
            assert_eq!(
                persisted.backups[0].excludes.exclude_if_present,
                vec![".nobackup".to_string()]
            );

            let regenerated = fs::read_to_string(&excl_file).expect("regenerated exclude file");
            assert!(regenerated.contains("$HOME/Downloads\n"), "{regenerated}");
            assert!(
                regenerated.contains(&format!("{}\n", outside_excl.display())),
                "{regenerated}"
            );
            assert!(
                regenerated.contains("$HOME/.local/share/Trash\n"),
                "{regenerated}"
            );
            assert!(regenerated.contains("**/.Trash-*\n"), "{regenerated}");
            assert!(regenerated.contains("*.tmp\n"), "{regenerated}");
            assert!(regenerated.contains("**/build/**\n"), "{regenerated}");
            assert!(!regenerated.contains("*.log\n"), "{regenerated}");

            // Verify TestExcludePath & LintExcludes D-Bus helpers.
            let test_res = client
                .test_exclude_path(&backup_id_str, &updated.excludes, "proj/build/out.o")
                .expect("TestExcludePath");
            assert!(!test_res.included, "build artifact must be excluded");

            let shadowed = ExcludeRules::from_text("dir\n!dir/inner");
            let lints = client.lint_excludes(&shadowed).expect("LintExcludes");
            assert_eq!(lints.len(), 1);
            assert_eq!(lints[0].suggested_fix, "dir/*");

            // AC-M2-02-6: Invalid UpdateBackup rejected by core, config.toml & exclude file untouched.
            let cfg_before = fs::read(&cfg_path).expect("read config bytes");
            let excl_before = fs::read(&excl_file).expect("read exclude bytes");

            let mut invalid_size = updated.clone();
            invalid_size.excludes.exclude_larger_than = Some("0M".to_string());
            let err1 = client
                .update_backup_now(&invalid_size)
                .expect_err("zero exclude_larger_than must fail");
            assert_dbus_error_name(&err1, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(fs::read(&cfg_path).expect("cfg unchanged"), cfg_before);
            assert_eq!(fs::read(&excl_file).expect("excl unchanged"), excl_before);

            let mut invalid_marker = updated.clone();
            invalid_marker.excludes.exclude_if_present = vec!["   ".to_string()];
            let err2 = client
                .update_backup_now(&invalid_marker)
                .expect_err("blank exclude_if_present must fail");
            assert_dbus_error_name(&err2, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(fs::read(&cfg_path).expect("cfg unchanged"), cfg_before);
            assert_eq!(fs::read(&excl_file).expect("excl unchanged"), excl_before);

            let mut invalid_newline_folder = updated;
            invalid_newline_folder.excludes.folders = vec!["bad\nfolder".to_string()];
            let err3 = client
                .update_backup_now(&invalid_newline_folder)
                .expect_err("newline in folder rule must fail");
            assert_dbus_error_name(&err3, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(fs::read(&cfg_path).expect("cfg unchanged"), cfg_before);
            assert_eq!(fs::read(&excl_file).expect("excl unchanged"), excl_before);

            daemon.stop();
        },
    );
}

fn verify_dry_run_with_excludes(client: &KesticClient, backup_id: &str, label: &str) {
    // AC-M2-04-1: StartBackupDryRun against real repo with excludes -> matches dry-run, 0 snapshots.
    let preview_id = client
        .start_backup_dry_run(backup_id, None)
        .expect("StartBackupDryRun");
    let status = wait_for_value(
        Duration::from_secs(20),
        &format!("[{label}] dry-run"),
        || {
            client
                .get_backup_dry_run_status(&preview_id)
                .expect("GetBackupDryRunStatus")
        },
        |st| st.state != "running",
    );
    assert_eq!(status.state, "done", "[{label}] dry-run failed: {status:?}");
    let res = status.result.expect("dry-run result");
    assert!(!res.cancelled, "[{label}]");
    assert_eq!(res.total_files, 2, "[{label}] res={res:?}");
    assert!(res.total_bytes >= 22, "[{label}] res={res:?}");
    assert!(
        res.files.iter().any(|f| f.ends_with("keep.txt")),
        "[{label}] files={:?}",
        res.files
    );
    assert!(
        res.files.iter().any(|f| f.ends_with("doc.txt")),
        "[{label}] files={:?}",
        res.files
    );
    assert!(
        !res.files.iter().any(|f| f.ends_with("skip.tmp")),
        "[{label}] excluded file leaked into dry-run: {:?}",
        res.files
    );

    // Verify draft exclude override works without mutating config.toml.
    let draft_excludes = ExcludeRules::from_text("*.tmp\nsub");
    let draft_preview_id = client
        .start_backup_dry_run(backup_id, Some(&draft_excludes))
        .expect("StartBackupDryRun with draft excludes");
    let draft_status = wait_for_value(
        Duration::from_secs(20),
        &format!("[{label}] draft dry-run"),
        || {
            client
                .get_backup_dry_run_status(&draft_preview_id)
                .expect("GetBackupDryRunStatus draft")
        },
        |st| st.state != "running",
    );
    assert_eq!(draft_status.state, "done", "[{label}] {draft_status:?}");
    let draft_res = draft_status.result.expect("draft dry-run result");
    assert_eq!(draft_res.total_files, 1, "[{label}] {draft_res:?}");

    // No snapshot was created by dry-runs.
    let snaps = client
        .list_backup_snapshots(backup_id)
        .expect("ListBackupSnapshots");
    assert!(
        snaps.current_snapshots.is_empty(),
        "[{label}] dry-run must create 0 snapshots: {:?}",
        snaps.current_snapshots
    );
}

fn verify_stopped_rest_server_preflight(
    sub: &Path,
    restic_bin: &Path,
    client: &KesticClient,
    server: &mut RestServerGuard,
    backup_id: &str,
    label: &str,
) {
    // AC-M2-04-3: Stop rest-server, install restic spy -> preflight fails <= 15s, unreachable, 0 restic.
    let (spy_script, spy_marker) = install_marker_spy(sub, "restic-dryrun-spy", restic_bin);
    let prov = client
        .set_restic_provider(&ResticProvider::Custom { path: spy_script })
        .expect("install restic spy");
    assert!(prov.valid);

    server.stop();
    let start = Instant::now();
    let fail_preview_id = client
        .start_backup_dry_run(backup_id, None)
        .expect("StartBackupDryRun against stopped server");
    let fail_status = wait_for_value(
        Duration::from_secs(15),
        &format!("[{label}] stopped rest-server preflight within 15s"),
        || {
            client
                .get_backup_dry_run_status(&fail_preview_id)
                .expect("GetBackupDryRunStatus stopped")
        },
        |st| st.state != "running",
    );
    let elapsed = start.elapsed();
    assert!(
        elapsed <= Duration::from_secs(15),
        "[{label}] preflight took {elapsed:?} (> 15s)"
    );
    assert_eq!(
        fail_status.state, "error",
        "[{label}] expected error on stopped server: {fail_status:?}"
    );
    assert_eq!(
        fail_status
            .error_kind
            .map(kestic_i18n::codes::ErrorKind::as_str),
        Some("destination_unreachable"),
        "[{label}] unexpected error: {fail_status:?}"
    );
    assert!(
        !spy_marker.exists(),
        "[{label}] zero restic process must be spawned on unreachable preflight"
    );
}

fn run_dry_run_and_stopped_server_case(root: &Path, label: &str, restic_bin: &Path) {
    let sub = root.join(label);
    let rest_data = sub.join("rest-data");
    let src_dir = sub.join("src-dry");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::create_dir_all(src_dir.join("sub")).expect("mkdir sub");
    fs::write(src_dir.join("keep.txt"), b"alpha 12345\n").expect("write keep");
    fs::write(src_dir.join("sub").join("doc.txt"), b"beta 67890\n").expect("write doc");
    fs::write(src_dir.join("skip.tmp"), b"should be excluded\n").expect("write tmp");

    let mut server = RestServerGuard::start_with_auth(&rest_data);
    let bus_name = test_bus_name("M2DryRun_", label);
    let daemon = spawn_daemon_on_bus(root, &sub, &bus_name, restic_bin, None, true);
    let client = &daemon.client;

    let dest = Destination::new(
        format!("REST DryRun ({label})"),
        DestinationKind::Rest {
            url: server.url.clone(),
            username: Some("alice".to_string()),
        },
    )
    .expect("dest");
    connect_rest_repo(client, restic_bin, &server, &dest);

    let mut backup = Backup::new(
        format!("DryRun Docs ({label})"),
        Source::folder(&src_dir),
        dest.id,
    )
    .expect("backup");
    backup.excludes = ExcludeRules::from_text("*.tmp");
    let backup_id = client.add_backup(&backup).expect("AddBackup");

    verify_dry_run_with_excludes(client, &backup_id, label);
    verify_stopped_rest_server_preflight(&sub, restic_bin, client, &mut server, &backup_id, label);

    daemon.stop();
}

#[test]
fn ac_m2_04_1_and_04_3_dry_run_over_dbus_and_stopped_rest_server_preflight() {
    run_isolated_test(
        "ac_m2_04_1_and_04_3_dry_run_over_dbus_and_stopped_rest_server_preflight",
        "KESTIC_M2_S04_DRYRUN",
        |root| {
            for (label, restic_bin) in restic_binaries_latest() {
                run_dry_run_and_stopped_server_case(root, label, &restic_bin);
            }
        },
    );
}

struct DriveTestCtx<'a> {
    client: &'a KesticClient,
    client_conn: &'a Connection,
    sni_svc: &'a str,
    signals: &'a KesticSignalCollector,
    notif_capture: &'a common::NotificationCapture,
    fake_inspector: &'a FakeMountInspector,
    drive_mount: &'a Path,
    root_only_mountinfo: &'a str,
    mounted_mountinfo: &'a str,
    backup_id: &'a str,
    spy_marker: &'a Path,
}

fn install_drive_restic_spy(root: &Path, real_restic: &Path, client: &KesticClient) -> PathBuf {
    let (spy_script, spy_marker) = install_marker_spy(root, "drive-restic-spy", real_restic);
    client
        .set_restic_provider(&ResticProvider::Custom { path: spy_script })
        .expect("install spy");
    spy_marker
}

fn verify_drive_available_and_unmounted_block(ctx: &DriveTestCtx<'_>) {
    // Initially mounted & non-empty -> available and tray item enabled.
    let avail_ok = ctx
        .client
        .check_availability(true)
        .expect("CheckAvailability");
    assert!(avail_ok.backups[0].source_available);
    assert!(avail_ok.backups[0].available);
    assert_eq!(avail_ok.backups[0].blocked_reason, None);
    let menu_ok = fetch_dbusmenu_items(ctx.client_conn, ctx.sni_svc);
    let item_ok = menu_ok
        .iter()
        .find(|m| m.label.starts_with("USB Photos"))
        .expect("tray item USB Photos");
    assert!(item_ok.enabled);

    // AC-M2-09-1: Unmount drive -> CheckAvailability marks unavailable, tray item disabled.
    ctx.fake_inspector.update(|st| {
        st.mountinfo = ctx.root_only_mountinfo.to_string();
    });
    let avail_unmounted = ctx
        .client
        .check_availability(true)
        .expect("CheckAvailability unmounted");
    assert!(!avail_unmounted.backups[0].source_available);
    assert!(!avail_unmounted.backups[0].available);
    assert_eq!(
        avail_unmounted.backups[0]
            .blocked_reason
            .map(kestic_i18n::codes::BlockedReason::as_str),
        Some(BlockedReason::SourceUnavailable.as_str())
    );
    assert_eq!(
        avail_unmounted.backups[0]
            .source_status
            .map(kestic_i18n::codes::SourceStatus::as_str),
        Some("drive_not_mounted"),
        "{:?}",
        avail_unmounted.backups[0]
    );
    let menu_unmounted = fetch_dbusmenu_items(ctx.client_conn, ctx.sni_svc);
    let item_unmounted = menu_unmounted
        .iter()
        .find(|m| m.label.starts_with("USB Photos"))
        .expect("tray item USB Photos");
    assert!(
        !item_unmounted.enabled,
        "tray menu item must be disabled when drive is unmounted"
    );

    // AC-M2-09-1 / 09-2: StartBackup returns ManualRunBlocked(source_unavailable) & 0 restic process.
    ctx.signals.clear();
    ctx.notif_capture.clear();
    let err_unmounted = ctx
        .client
        .start_backup(ctx.backup_id)
        .expect_err("StartBackup while unmounted must fail");
    assert_dbus_error_name(&err_unmounted, "net.daester.Kestic.Error.ManualRunBlocked");
    assert!(
        !ctx.spy_marker.exists(),
        "zero restic process when unmounted"
    );
    ctx.signals.wait_until(Duration::from_secs(3), |sigs| {
        sigs.iter().any(|s| {
            matches!(
                s,
                CapturedKesticSignal::ManualRunBlocked { backup_id: b, reason }
                if b == ctx.backup_id && reason == BlockedReason::SourceUnavailable.as_str()
            )
        })
    });
}

fn verify_drive_mismatch_empty_and_race_recovery(ctx: &DriveTestCtx<'_>) {
    // Also verify DriveMismatch (different UUID mounted) & DriveEmpty block StartBackup with 0 restic.
    ctx.fake_inspector.update(|st| {
        st.mountinfo = ctx.mounted_mountinfo.to_string();
        st.device_uuids.insert(
            "/dev/sdb1".to_string(),
            ("UUID-OTHER-999".to_string(), Some("OtherUSB".to_string())),
        );
    });
    let avail_mismatch = ctx
        .client
        .check_availability(true)
        .expect("CheckAvailability mismatch");
    assert!(!avail_mismatch.backups[0].available);
    assert_eq!(
        avail_mismatch.backups[0]
            .blocked_reason
            .map(kestic_i18n::codes::BlockedReason::as_str),
        Some(BlockedReason::SourceUnavailable.as_str())
    );
    let err_mismatch = ctx
        .client
        .start_backup(ctx.backup_id)
        .expect_err("StartBackup on wrong drive must fail");
    assert_dbus_error_name(&err_mismatch, "net.daester.Kestic.Error.ManualRunBlocked");
    assert!(
        !ctx.spy_marker.exists(),
        "zero restic process on wrong drive"
    );

    ctx.fake_inspector.update(|st| {
        st.device_uuids.insert(
            "/dev/sdb1".to_string(),
            ("UUID-DRIVE-001".to_string(), Some("MyUSB".to_string())),
        );
        st.empty_dirs.insert(ctx.drive_mount.to_path_buf(), true);
    });
    let avail_empty = ctx
        .client
        .check_availability(true)
        .expect("CheckAvailability empty");
    assert!(!avail_empty.backups[0].available);
    assert_eq!(
        avail_empty.backups[0]
            .blocked_reason
            .map(kestic_i18n::codes::BlockedReason::as_str),
        Some(BlockedReason::SourceUnavailable.as_str())
    );
    let err_empty = ctx
        .client
        .start_backup(ctx.backup_id)
        .expect_err("StartBackup on empty drive mount must fail");
    assert_dbus_error_name(&err_empty, "net.daester.Kestic.Error.ManualRunBlocked");
    assert!(
        !ctx.spy_marker.exists(),
        "zero restic process on empty drive"
    );

    // AC-M2-09-2: Mounted at display time (cached available), then unmounted right before click ->
    // StartBackup still performs live check, returns ManualRunBlocked(source_unavailable), 0 restic.
    ctx.fake_inspector.update(|st| {
        st.mountinfo = ctx.mounted_mountinfo.to_string();
        st.empty_dirs.clear();
    });
    let avail_remounted = ctx
        .client
        .check_availability(true)
        .expect("CheckAvailability remounted");
    assert!(avail_remounted.backups[0].available);

    // Unmount silently without calling CheckAvailability.
    ctx.fake_inspector.update(|st| {
        st.mountinfo = ctx.root_only_mountinfo.to_string();
    });
    ctx.signals.clear();
    let err_race = ctx
        .client
        .start_backup(ctx.backup_id)
        .expect_err("StartBackup after unmount before click must fail");
    assert_dbus_error_name(&err_race, "net.daester.Kestic.Error.ManualRunBlocked");
    assert!(
        !ctx.spy_marker.exists(),
        "zero restic process on pre-click unmount"
    );
    ctx.signals.wait_until(Duration::from_secs(3), |sigs| {
        sigs.iter().any(|s| {
            matches!(
                s,
                CapturedKesticSignal::ManualRunBlocked { backup_id: b, reason }
                if b == ctx.backup_id && reason == BlockedReason::SourceUnavailable.as_str()
            )
        })
    });

    // Once remounted, StartBackup runs normally and completes Ok.
    ctx.fake_inspector.update(|st| {
        st.mountinfo = ctx.mounted_mountinfo.to_string();
    });
    let run_id = ctx
        .client
        .start_backup(ctx.backup_id)
        .expect("StartBackup once remounted");
    let fin = wait_for_run_finished_signal(ctx.signals, &run_id, Duration::from_secs(20));
    assert_eq!(fin.status(), RunStatus::Ok);
    assert!(
        ctx.spy_marker.exists(),
        "restic must run when drive is mounted"
    );
}

#[test]
fn ac_m2_09_1_and_09_2_drive_source_availability_and_manual_run_blocked() {
    run_isolated_test(
        "ac_m2_09_1_and_09_2_drive_source_availability_and_manual_run_blocked",
        "KESTIC_M2_S09_DRIVE",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let (_notif_conn, notif_capture) = start_fake_notifications();
            let client_conn = block_on(Connection::session()).expect("session conn");

            let (_, real_restic) = restic_binaries_latest().pop().expect("restic binary");

            let repo_dir = root.join("repo-drive");
            let drive_mount = root.join("mnt").join("usb_drive");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&drive_mount).expect("mkdir drive mount");
            fs::write(drive_mount.join("photo.jpg"), b"jpeg-data\n").expect("write drive file");

            let root_only_mountinfo = "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n";
            let mounted_mountinfo = format!(
                "{root_only_mountinfo}35 20 8:17 / {} rw,relatime shared:2 - ext4 /dev/sdb1 rw\n",
                drive_mount.display()
            );

            let mut uuids = HashMap::new();
            uuids.insert(
                "/dev/sdb1".to_string(),
                ("UUID-DRIVE-001".to_string(), Some("MyUSB".to_string())),
            );
            let fake_inspector = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: mounted_mountinfo.clone(),
                device_uuids: uuids,
                empty_dirs: HashMap::new(),
            }));

            let daemon = spawn_daemon_on_bus(
                root,
                root,
                KESTIC_BUS_NAME,
                &real_restic,
                Some(fake_inspector.clone()),
                false,
            );
            let client = &daemon.client;
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );

            let dest = Destination::new(
                "Local Drive Repo",
                DestinationKind::Local { path: repo_dir },
            )
            .expect("dest");
            connect_local_repo(client, &real_restic, &dest);

            // DetectSource recognizes mounted external filesystem as Drive with FS-UUID.
            let detected = client
                .detect_source(&drive_mount.to_string_lossy())
                .expect("DetectSource");
            assert_eq!(detected.kind, SourceKind::Drive);
            assert_eq!(
                detected.identity,
                Some(SourceIdentity::FsUuid {
                    fs_uuid: "UUID-DRIVE-001".to_string()
                })
            );
            assert_eq!(detected.drive_label.as_deref(), Some("MyUSB"));

            let backup = Backup::new("USB Photos", detected, dest.id).expect("drive backup");
            let backup_id = client.add_backup(&backup).expect("AddBackup");

            // Install restic spy AFTER the destination setup so any blocked StartBackup guarantees 0 restic invocations.
            let spy_marker = install_drive_restic_spy(root, &real_restic, client);
            let ctx = DriveTestCtx {
                client,
                client_conn: &client_conn,
                sni_svc: &sni_svc,
                signals: &signals,
                notif_capture: &notif_capture,
                fake_inspector: &fake_inspector,
                drive_mount: &drive_mount,
                root_only_mountinfo,
                mounted_mountinfo: &mounted_mountinfo,
                backup_id: &backup_id,
                spy_marker: &spy_marker,
            };

            verify_drive_available_and_unmounted_block(&ctx);
            verify_drive_mismatch_empty_and_race_recovery(&ctx);

            daemon.stop();
        },
    );
}

type Rig = (TestDaemon, Backup, StdFakes);

fn rig(root: &Path, clock: &Arc<TickClock>) -> Rig {
    let fakes = StdFakes::start();
    let variant = latest_variant();
    let sub = variant.sub("M3E");
    let bus = variant.bus_name("M3E");
    let daemon = spawn_test_daemon(root, {
        let mut opts = TestDaemonOpts::new(&sub, &bus, &variant.bin, Arc::clone(clock) as _);
        opts.scheduler_tick_counter = Some(clock.tick_counter());
        opts
    });
    let fx = add_local_backup(&daemon.client, &variant.bin, root, &sub, "Docs", |_| {});
    (daemon, fx.backup, fakes)
}

fn next_slot_unix(daemon: &TestDaemon, bid: &BackupId) -> Option<i64> {
    let state = daemon.client.get_state().expect("GetState");
    let summary = backup_summary(&state, bid);
    assert_eq!(
        state.overall.next_scheduled_at_unix, summary.next_scheduled_at_unix,
        "the overview shows the next slot of the only backup"
    );
    summary.next_scheduled_at_unix
}

/// AC-M3-14-7: a changed schedule saved over D-Bus (a) arrives at the daemon, (b) updates
/// `config.toml` and the daemon's schedule, (c) the next slot in the overview matches.
#[test]
fn ac_m3_14_7_saved_schedule_updates_config_schedule_and_next_slot() {
    run_isolated_test(
        "ac_m3_14_7_saved_schedule_updates_config_schedule_and_next_slot",
        "KESTIC_M3_14_7_INNER",
        |root| {
            // Tuesday 2026-12-01 10:00 Europe/Zurich.
            let clock = Arc::new(TickClock::new(datetime!(2026-12-01 09:00:00 UTC)));
            let (daemon, mut backup, _fakes) = rig(root, &clock);
            let client = &daemon.client;
            let bid = backup.id.clone();
            assert_eq!(
                next_slot_unix(&daemon, &bid),
                Some(datetime!(2026-12-01 11:00:00 UTC).unix_timestamp()),
                "precondition: daily 12:00 -> today 12:00"
            );

            // (a) save "Mon/Wed/Fri 20:00" via D-Bus.
            let new_schedule = Schedule::SpecificWeekdays {
                weekdays: vec![Weekday::Monday, Weekday::Wednesday, Weekday::Friday],
                time: TimeOfDay::new(20, 0).expect("valid time"),
            };
            backup.schedule = new_schedule.clone();
            client
                .update_backup_now(&backup)
                .expect("(a) UpdateBackup over D-Bus");

            // (b) config.toml and the daemon's own configuration carry the new schedule.
            let on_disk = load_config(&daemon.config_path).expect("load config.toml");
            assert_eq!(
                on_disk.backup(&bid).map(|b| b.schedule.clone()),
                Some(new_schedule.clone()),
                "(b) config.toml updated"
            );
            let state = client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&state, &bid).backup.schedule,
                new_schedule,
                "(b) daemon schedule updated"
            );
            // The old 12:00 slot no longer fires.
            clock.set(datetime!(2026-12-01 11:00:05 UTC));
            // 25 × 100 ms ticks ≈ 2.5 s quiet window covering async scheduler dispatch.
            clock.wait_ticks(25);
            let after_old_slot = client.get_state().expect("GetState");
            let summary = backup_summary(&after_old_slot, &bid);
            assert!(
                summary.last_run.is_none(),
                "(b) the replaced daily slot leaves no finished run"
            );
            assert!(
                summary.active_run.is_none(),
                "(b) the replaced daily slot starts no run"
            );
            assert_eq!(summary.pending_primary_code, None, "(b) nothing is pending");

            // (c) next slot = Wednesday 2026-12-02 20:00 Europe/Zurich = 19:00 UTC.
            assert_eq!(
                next_slot_unix(&daemon, &bid),
                Some(datetime!(2026-12-02 19:00:00 UTC).unix_timestamp()),
                "(c) overview next slot matches the new schedule"
            );
            daemon.stop();
        },
    );
}
