// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic installation (`AC-M5-06-6`, `-8`, `-12`), restic source switching (`AC-M5-07-5`,
//! `-6`, #151), and refused delete error code (`AC-M6-20-1`).

use crate::common;

use common::daemon_rig::{DaemonRig, daemon_paths, start_on_request_rig};
use common::fixtures::{serve, trust};
use common::isolation::{
    SYSTEM_PROGRAMS_DIR, latest_variant, restic_variants_latest, run_isolated_test,
    run_isolated_test_with_system_programs,
};
use common::state_wait::{assert_dbus_error_name, backup_summary, wait_for_state};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    DestinationId, MaintenanceEntrySchedule, ResticProvider, RunStatus, Schedule, TimeOfDay,
};
use kestic_core::restic::install::{TEMP_PREFIX, app_managed_binary, kestic_data_dir};
use kestic_core::restic::release::{TrustAnchor, set_test_anchor};
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    KESTIC_OBJECT_PATH, KesticClient, KesticDbusError, ResticBinaryDto, ResticInstallStatusDto,
    ResticStatusDto, RestoreOverwrite, RestoreRequest, RestoreTarget,
};
use kestic_i18n::codes::{
    BlockingKind, ResticInstallCode, ResticInstallOutcome, ResticInstallPhase, ResticSourceCode,
    ResticStatusCode, ServiceErrorCode,
};
use kestic_test_support::config::load_config;
use kestic_test_support::release_mock::{
    LATEST_PATH, ReleaseFiles, ReleaseMock, Route, TestSigningKey, asset_path,
    replace_restic_0_16_4_stand_in, replace_restic_stand_in, restic_stand_in_archive,
    write_restic_0_16_4_stand_in, write_restic_stand_in,
};
use kestic_test_support::tools::{free_loopback_port, write_executable};
use kestic_test_support::wait::{wait_for_value, wait_until, wait_until_within};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 10:00:00 UTC);
const RELEASE: &str = "0.99.0";
const INSTALL_TIMEOUT: Duration = Duration::from_secs(30);
const IN_USE: &str = "net.daester.Kestic.Error.InUse";

fn data_dir() -> PathBuf {
    kestic_data_dir(
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("XDG_DATA_HOME").as_deref(),
    )
    .expect("data dir")
}

fn app_binary() -> PathBuf {
    let dir = data_dir();
    fs::create_dir_all(&dir).expect("data dir");
    app_managed_binary(&dir)
}

fn system_restic(root: &Path) -> PathBuf {
    root.join(SYSTEM_PROGRAMS_DIR).join("restic")
}

fn app_managed_stand_in(version: &str) -> (Vec<u8>, u64) {
    let binary = app_managed_binary(&data_dir());
    let _ = fs::remove_file(&binary);
    write_restic_stand_in(&binary, version);
    binary_identity(&binary)
}

fn binary_identity(binary: &Path) -> (Vec<u8>, u64) {
    (
        fs::read(binary).expect("read binary"),
        fs::metadata(binary).expect("binary").ino(),
    )
}

fn reported_version(binary: &Path) -> String {
    let out = Command::new(binary)
        .args(["version", "--json"])
        .output()
        .expect("run version --json");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("version JSON");
    json["version"].as_str().expect("version").to_string()
}

fn leftovers() -> Vec<String> {
    let Ok(entries) = fs::read_dir(data_dir()) else {
        return Vec::new();
    };
    entries
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(TEMP_PREFIX))
        .collect()
}

fn status(client: &KesticClient, id: &str) -> ResticInstallStatusDto {
    client
        .get_restic_install_status(id)
        .expect("GetResticInstallStatus")
}

fn wait_install(
    client: &KesticClient,
    id: &str,
    timeout: Duration,
    what: &str,
    pred: impl Fn(&ResticInstallStatusDto) -> bool,
) -> ResticInstallStatusDto {
    wait_for_value(timeout, what, || status(client, id), |st| pred(st))
}

fn wait_finished(client: &KesticClient, id: &str) -> ResticInstallStatusDto {
    wait_install(client, id, INSTALL_TIMEOUT, "the end", |st| {
        st.state != "running"
    })
}

fn quiet_rig(root: &Path, base: &str) -> DaemonRig {
    start_on_request_rig(root, &latest_variant(), base, |_| {})
}

fn source_rig(root: &Path, base: &str) -> DaemonRig {
    start_on_request_rig(root, &latest_variant(), base, |o| {
        o.set_restic_provider = false;
    })
}

fn restic_status(client: &KesticClient) -> ResticStatusDto {
    client.get_state().expect("GetState").restic_status
}

fn path_str(path: &Path) -> Option<String> {
    Some(path.to_string_lossy().into_owned())
}

/// AC-M5-06-6: without a reachable release server the installation ends with an
/// understandable error; the restic source and the app-managed binary stay as they were.
#[test]
fn ac_m5_06_6_unreachable_release_server_keeps_setting_and_binary() {
    run_isolated_test(
        "ac_m5_06_6_unreachable_release_server_keeps_setting_and_binary",
        "KESTIC_M5_06_6_INNER",
        |root| {
            let rig = quiet_rig(root, "S06B6");
            let client = &rig.daemon.client;
            let key = TestSigningKey::generate("kestic-test-release");
            trust(&format!("http://127.0.0.1:{}", free_loopback_port()), &key);
            let old = app_managed_stand_in("0.18.0");
            let config_before = load_config(&rig.daemon.config_path).expect("config");
            let restic_before = client.get_state().expect("state").restic_status;

            let id = client.start_restic_install().expect("StartResticInstall");
            let end = wait_finished(client, &id);

            assert_eq!(end.state, "error");
            assert_eq!(end.error_kind, Some(ResticInstallCode::Network));
            assert!(
                end.error_detail.as_deref().is_some_and(|d| !d.is_empty()),
                "{end:?}"
            );
            assert_eq!(
                ResticInstallCode::Network.message().english(),
                "Could not download restic. Check the internet connection and try again."
            );
            let config_after = load_config(&rig.daemon.config_path).expect("config");
            assert_eq!(config_after.restic_provider, config_before.restic_provider);
            assert_eq!(
                client.get_state().expect("state").restic_status,
                restic_before
            );
            let binary = app_managed_binary(&data_dir());
            assert_eq!(binary_identity(&binary), old);
            assert_eq!(leftovers(), Vec::<String>::new());
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-8: with a backup running on the app-managed restic, the new version is downloaded
/// and checked at once, but replaces the binary only after the run has ended.
#[test]
fn ac_m5_06_8_install_waits_for_running_backup() {
    run_isolated_test(
        "ac_m5_06_8_install_waits_for_running_backup",
        "KESTIC_M5_06_8_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed(RELEASE, &key);
            for variant in restic_variants_latest() {
                let rig = DaemonRig::start(root, &variant, "S06B8", START, |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                });
                let client = &rig.daemon.client;
                let fx = rig.add_backup("Alpha", |_| {});
                let dir = data_dir();
                fs::create_dir_all(&dir).expect("data dir");
                let binary = app_managed_binary(&dir);
                let _ = fs::remove_file(&binary);
                fs::copy(&rig.wrapper.path, &binary).expect("copy wrapper");
                let source = client
                    .set_restic_provider(&ResticProvider::AppManaged)
                    .expect("SetResticProvider");
                assert!(source.valid, "{}: {source:?}", variant.label);
                let old_inode = fs::metadata(&binary).expect("binary").ino();

                rig.wrapper.hold("backup");
                client.start_backup(&fx.backup_id_str).expect("StartBackup");
                rig.wrapper
                    .wait_for('S', "backup", 1, Duration::from_secs(20));
                let mock = serve(&files, &key, Vec::new());

                let id = client.start_restic_install().expect("StartResticInstall");
                let waiting =
                    wait_install(client, &id, INSTALL_TIMEOUT, "waiting_for_runs", |st| {
                        st.phase == ResticInstallPhase::WaitingForRuns || st.state != "running"
                    });
                assert_eq!(waiting.state, "running", "{}: {waiting:?}", variant.label);
                assert_eq!(waiting.phase, ResticInstallPhase::WaitingForRuns);
                assert_eq!(waiting.version.as_deref(), Some(RELEASE));
                let requests = mock.requests();
                for path in [
                    LATEST_PATH.to_string(),
                    asset_path(RELEASE, "SHA256SUMS"),
                    asset_path(RELEASE, "SHA256SUMS.asc"),
                    asset_path(RELEASE, &files.archive_name("amd64")),
                ] {
                    assert!(
                        requests.contains(&path),
                        "{}: {path} in {requests:?}",
                        variant.label
                    );
                }
                // quiet window: the install keeps waiting for the run
                thread::sleep(Duration::from_millis(800));
                assert_eq!(
                    status(client, &id).phase,
                    ResticInstallPhase::WaitingForRuns
                );
                assert_eq!(fs::metadata(&binary).expect("binary").ino(), old_inode);
                assert_eq!(rig.wrapper.of('E', "backup").len(), 0);

                rig.wrapper.hold("forget");
                rig.wrapper.release("backup");
                rig.wrapper
                    .wait_for('S', "forget", 1, Duration::from_secs(20));
                assert_eq!(rig.wrapper.of('E', "backup").len(), 1);
                // quiet window: the install keeps waiting between the restic processes
                thread::sleep(Duration::from_millis(500));
                assert_eq!(
                    status(client, &id).phase,
                    ResticInstallPhase::WaitingForRuns
                );
                assert_eq!(fs::metadata(&binary).expect("binary").ino(), old_inode);

                rig.wrapper.release("forget");
                let end = wait_finished(client, &id);
                assert_eq!(end.state, "done", "{}: {end:?}", variant.label);
                assert_eq!(end.outcome, Some(ResticInstallOutcome::Installed));
                let state = client.get_state().expect("state");
                let summary = state
                    .backups
                    .iter()
                    .find(|b| b.backup.id == fx.backup.id)
                    .expect("backup");
                assert_eq!(summary.active_run, None, "{}", variant.label);
                assert_eq!(rig.wrapper.of('E', "backup").len(), 1);
                assert_ne!(fs::metadata(&binary).expect("binary").ino(), old_inode);
                assert_eq!(reported_version(&binary), RELEASE);
                assert_eq!(leftovers(), Vec::<String>::new());
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-06-8: an installation that waits for a running backup can still be cancelled.
#[test]
fn ac_m5_06_8_cancel_while_waiting_for_runs_keeps_binary() {
    run_isolated_test(
        "ac_m5_06_8_cancel_while_waiting_for_runs_keeps_binary",
        "KESTIC_M5_06_8C_INNER",
        |root| {
            let rig = quiet_rig(root, "S06B8C");
            let client = &rig.daemon.client;
            let fx = rig.add_backup("Alpha", |_| {});
            let old = app_managed_stand_in("0.18.0");
            let key = TestSigningKey::generate("kestic-test-release");
            let _mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());

            rig.wrapper.hold("backup");
            client.start_backup(&fx.backup_id_str).expect("StartBackup");
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(20));
            let id = client.start_restic_install().expect("StartResticInstall");
            wait_install(client, &id, INSTALL_TIMEOUT, "waiting_for_runs", |st| {
                st.phase == ResticInstallPhase::WaitingForRuns
            });
            assert!(
                !leftovers().is_empty(),
                "the checked binary waits in its temporary file"
            );

            client
                .cancel_restic_install(&id)
                .expect("CancelResticInstall");
            let end = wait_install(client, &id, Duration::from_secs(2), "cancelled", |st| {
                st.state == "cancelled"
            });
            assert_eq!(end.state, "cancelled");
            wait_until("temporary file removed", || leftovers().is_empty());
            let binary = app_managed_binary(&data_dir());
            assert_eq!(binary_identity(&binary), old);

            rig.wrapper.release("backup");
            wait_for_state(client, Duration::from_secs(30), "backup ended", |s| {
                s.backups.iter().all(|b| b.active_run.is_none())
            });
            // quiet window: nothing replaces the binary after the run either
            thread::sleep(Duration::from_millis(300));
            assert_eq!(binary_identity(&binary), old);
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-12 (a), (c): with the source «Automatic» and a too-old system restic, the daemon
/// starts without asking the release server; only `StartResticInstall` does.
#[test]
fn ac_m5_06_12_no_release_access_before_start() {
    run_isolated_test_with_system_programs(
        "ac_m5_06_12_no_release_access_before_start",
        "KESTIC_M5_06_12_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            let mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());
            write_restic_0_16_4_stand_in(&system_restic(root));
            let variant = latest_variant();
            let sub = variant.sub("S06B12");
            let (config_path, _) = daemon_paths(root, &sub);
            let config = AppConfig {
                restic_provider: ResticProvider::Automatic,
                ..Default::default()
            };
            fs::create_dir_all(config_path.parent().expect("cfg dir")).expect("cfg dir");
            save_config(&config_path, &config).expect("save config");

            let rig = DaemonRig::start_on(
                root,
                &variant,
                &sub,
                &variant.bus_name("S06B12"),
                START,
                |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                    o.set_restic_provider = false;
                },
            );
            let client = &rig.daemon.client;
            let state = client.get_state().expect("state");
            assert!(!state.restic_status.valid, "{:?}", state.restic_status);
            assert_eq!(state.restic_status.found_version.as_deref(), Some("0.16.4"));
            assert_eq!(state.restic_status.source, ResticSourceCode::Automatic);
            // quiet window: the daemon asks the release server nothing by itself
            thread::sleep(Duration::from_secs(2));
            assert_eq!(mock.requests(), Vec::<String>::new());

            let id = client.start_restic_install().expect("StartResticInstall");
            let end = wait_finished(client, &id);
            assert_eq!(end.state, "done", "{end:?}");
            assert_eq!(end.outcome, Some(ResticInstallOutcome::Installed));
            assert_eq!(
                mock.requests().first().map(String::as_str),
                Some(LATEST_PATH)
            );
            assert_eq!(reported_version(&app_managed_binary(&data_dir())), RELEASE);
            rig.daemon.stop();
        },
    );
}

#[test]
fn restic_install_cancel_already_running_and_expiry() {
    run_isolated_test(
        "restic_install_cancel_already_running_and_expiry",
        "KESTIC_M5_06B_LIFECYCLE_INNER",
        |root| {
            let rig = quiet_rig(root, "S06BL");
            let client = &rig.daemon.client;
            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed(RELEASE, &key);
            let archive = asset_path(RELEASE, &files.archive_name("amd64"));
            let mock = serve(
                &files,
                &key,
                vec![(archive.clone(), Route::StallAfterHeaders)],
            );

            let not_found = client
                .get_restic_install_status("unknown")
                .expect_err("unknown id");
            assert_eq!(not_found.code(), ServiceErrorCode::NotFound);
            let err = client
                .cancel_restic_install("unknown")
                .expect_err("unknown id");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotFound");

            let first = client.start_restic_install().expect("StartResticInstall");
            wait_until("archive requested", || mock.requests().contains(&archive));
            let downloading = status(client, &first);
            assert_eq!(downloading.phase, ResticInstallPhase::Downloading);
            let err = client.start_restic_install().expect_err("second start");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.AlreadyRunning");

            client.cancel_restic_install(&first).expect("cancel");
            let end = wait_install(client, &first, Duration::from_secs(2), "cancelled", |st| {
                st.state == "cancelled"
            });
            assert_eq!(end.state, "cancelled");
            assert_eq!(leftovers(), Vec::<String>::new());
            assert!(!app_managed_binary(&data_dir()).exists());

            let second = client.start_restic_install().expect("start after cancel");
            assert_ne!(second, first);
            client
                .cancel_restic_install(&second)
                .expect("cancel second");

            rig.clock.advance(Duration::from_secs(599));
            assert_eq!(status(client, &first).state, "cancelled");
            rig.clock.advance(Duration::from_secs(2));
            let gone = client
                .get_restic_install_status(&first)
                .expect_err("expired");
            assert_eq!(gone.code(), ServiceErrorCode::NotFound);
            rig.daemon.stop();
        },
    );
}

#[test]
fn restic_install_outcomes_and_errors_after_download() {
    run_isolated_test(
        "restic_install_outcomes_and_errors_after_download",
        "KESTIC_M5_06B_OUTCOMES_INNER",
        |root| {
            let rig = quiet_rig(root, "S06BO");
            let client = &rig.daemon.client;
            let key = TestSigningKey::generate("kestic-test-release");
            let binary = app_managed_binary(&data_dir());

            let current = app_managed_stand_in(RELEASE);
            let mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());
            let id = client.start_restic_install().expect("start");
            let end = wait_finished(client, &id);
            assert_eq!(end.state, "done", "{end:?}");
            assert_eq!(end.outcome, Some(ResticInstallOutcome::AlreadyCurrent));
            assert_eq!(mock.requests(), vec![LATEST_PATH.to_string()]);
            assert_eq!(binary_identity(&binary), current);

            let old = app_managed_stand_in("0.18.0");
            let mut files = ReleaseFiles::signed(RELEASE, &key);
            for arch in ["amd64", "arm64"] {
                files
                    .assets
                    .insert(files.archive_name(arch), restic_stand_in_archive("0.98.0"));
            }
            files.resign(&key);
            let _mismatch = serve(&files, &key, Vec::new());
            let id = client.start_restic_install().expect("start");
            let end = wait_finished(client, &id);
            assert_eq!(end.state, "error");
            assert_eq!(end.error_kind, Some(ResticInstallCode::VersionMismatch));
            assert_eq!(binary_identity(&binary), old);
            assert_eq!(leftovers(), Vec::<String>::new());

            let newer = app_managed_stand_in("1.0.0");
            let _older = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());
            let id = client.start_restic_install().expect("start");
            let end = wait_finished(client, &id);
            assert_eq!(end.state, "error");
            assert_eq!(end.error_kind, Some(ResticInstallCode::TooOld));
            let detail = end.error_detail.unwrap_or_default();
            assert!(detail.contains(RELEASE), "{detail}");
            assert!(detail.contains("1.0.0"), "{detail}");
            assert_eq!(binary_identity(&binary), newer);
            rig.daemon.stop();
        },
    );
}

#[test]
fn leftovers_removed_at_daemon_start() {
    run_isolated_test(
        "leftovers_removed_at_daemon_start",
        "KESTIC_M5_06B_LEFTOVERS_INNER",
        |root| {
            let dir = data_dir();
            fs::create_dir_all(dir.join(".restic-download-0a1b.gnupg")).expect("gnupg dir");
            fs::write(dir.join(".restic-download-0a1b.gnupg/keyring.pgp"), b"k").expect("key");
            fs::write(dir.join(".restic-download-2c3d"), b"partial").expect("temp file");
            let old = app_managed_stand_in("0.18.0");
            fs::write(dir.join("known_hosts"), b"hosts").expect("known_hosts");

            let rig = quiet_rig(root, "S06BC");
            assert_eq!(leftovers(), Vec::<String>::new());
            assert_eq!(binary_identity(&app_managed_binary(&dir)), old);
            assert!(dir.join("known_hosts").is_file());
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-8 (b): a preview (dry run) counts as running from its version check to its end.
#[test]
fn ac_m5_06_8_install_waits_for_running_preview() {
    run_isolated_test(
        "ac_m5_06_8_install_waits_for_running_preview",
        "KESTIC_M5_06_8P_INNER",
        |root| {
            let rig = quiet_rig(root, "S06B8P");
            let client = &rig.daemon.client;
            let fx = rig.add_backup("Alpha", |_| {});
            let old = app_managed_stand_in("0.18.0");
            let key = TestSigningKey::generate("kestic-test-release");
            let _mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());

            rig.wrapper.hold("version");
            rig.wrapper.hold("backup");
            let bus = latest_variant().bus_name("S06B8P");
            let backup_id = fx.backup_id_str;
            let starter = thread::spawn(move || {
                KesticClient::connect(&bus, KESTIC_OBJECT_PATH)
                    .expect("connect")
                    .start_backup_dry_run(&backup_id, None)
                    .expect("StartBackupDryRun")
            });
            rig.wrapper
                .wait_for('S', "version", 1, Duration::from_secs(20));
            let id = client.start_restic_install().expect("StartResticInstall");
            wait_install(client, &id, INSTALL_TIMEOUT, "waiting_for_runs", |st| {
                st.phase == ResticInstallPhase::WaitingForRuns
            });

            rig.wrapper.release("version");
            let preview = starter.join().expect("dry run started");
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(20));
            // quiet window: the install keeps waiting for the dry run
            thread::sleep(Duration::from_millis(500));
            assert_eq!(
                status(client, &id).phase,
                ResticInstallPhase::WaitingForRuns
            );
            let binary = app_managed_binary(&data_dir());
            assert_eq!(binary_identity(&binary), old);

            rig.wrapper.release("backup");
            let end = wait_finished(client, &id);
            assert_eq!(end.state, "done", "{end:?}");
            let preview_end = client
                .get_backup_dry_run_status(&preview)
                .expect("dry run status");
            assert_ne!(preview_end.state, "running");
            assert_eq!(reported_version(&binary), RELEASE);
            rig.daemon.stop();
        },
    );
}

#[test]
fn restic_install_refreshes_the_restic_status() {
    run_isolated_test(
        "restic_install_refreshes_the_restic_status",
        "KESTIC_M5_06C_REPROBE_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            let _mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());
            let variant = latest_variant();
            let sub = variant.sub("S06CR");
            let (config_path, _) = daemon_paths(root, &sub);
            let config = AppConfig {
                restic_provider: ResticProvider::AppManaged,
                ..Default::default()
            };
            fs::create_dir_all(config_path.parent().expect("cfg dir")).expect("cfg dir");
            save_config(&config_path, &config).expect("save config");
            let rig = DaemonRig::start_on(
                root,
                &variant,
                &sub,
                &variant.bus_name("S06CR"),
                START,
                |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                    o.set_restic_provider = false;
                },
            );
            let client = &rig.daemon.client;
            assert!(!client.get_state().expect("state").restic_status.valid);

            let id = client.start_restic_install().expect("StartResticInstall");
            let end = wait_finished(client, &id);
            assert_eq!(
                end.outcome,
                Some(ResticInstallOutcome::Installed),
                "{end:?}"
            );
            let status = wait_for_state(client, Duration::from_secs(10), "restic valid", |state| {
                state.restic_status.valid
            })
            .restic_status;
            assert_eq!(status.version.as_deref(), Some(RELEASE));
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-8 (b): maintenance, restore, and metadata each hold a read lease on the app-managed
/// restic binary.
#[test]
fn ac_m5_06_8_install_waits_for_maintenance_restore_and_metadata() {
    run_isolated_test(
        "ac_m5_06_8_install_waits_for_maintenance_restore_and_metadata",
        "KESTIC_M5_06_8O_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed(RELEASE, &key);
            let variant = latest_variant();
            let rig = DaemonRig::start(root, &variant, "S06B8O", START, |o| {
                o.enable_monitors = false;
                o.enable_scheduler = true;
            });
            let client = &rig.daemon.client;
            let fx = rig.add_backup("Alpha", |b| {
                b.schedule = Schedule::ManualOnly;
            });
            let mut schedule = fx.dest.maintenance.clone();
            schedule.prune = MaintenanceEntrySchedule::Daily {
                time: TimeOfDay::new(14, 0).expect("valid time"),
            };
            schedule.check = MaintenanceEntrySchedule::ManualOnly;
            client
                .update_destination_maintenance(fx.dest.id.as_str(), &schedule)
                .expect("UpdateDestinationMaintenance");
            let dir = data_dir();
            fs::create_dir_all(&dir).expect("data dir");
            let binary = app_managed_binary(&dir);
            let reset_to_wrapper = || {
                let _ = fs::remove_file(&binary);
                fs::copy(&rig.wrapper.path, &binary).expect("copy wrapper");
                fs::metadata(&binary).expect("binary").ino()
            };
            let old_inode = reset_to_wrapper();
            let source = client
                .set_restic_provider(&ResticProvider::AppManaged)
                .expect("SetResticProvider");
            assert!(source.valid, "{source:?}");
            let _mock = serve(&files, &key, Vec::new());

            let seed_run = client.start_backup(&fx.backup_id_str).expect("seed backup");
            wait_for_state(client, Duration::from_secs(30), "seed backup ok", |s| {
                backup_summary(s, &fx.backup.id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.id().as_str() == seed_run && r.status() == RunStatus::Ok)
            });
            let snapshot_id = client
                .list_backup_snapshots(&fx.backup_id_str)
                .expect("ListBackupSnapshots")
                .current_snapshots
                .first()
                .expect("seeded snapshot")
                .id
                .clone();

            let prune_before = rig.wrapper.of('S', "prune").len();
            rig.wrapper.hold("prune");
            rig.clock.set(datetime!(2026-12-01 13:05:00 UTC));
            rig.wrapper
                .wait_for('S', "prune", prune_before + 1, Duration::from_secs(20));
            let id = client.start_restic_install().expect("install during maint");
            wait_install(client, &id, INSTALL_TIMEOUT, "waiting_for_runs", |st| {
                st.phase == ResticInstallPhase::WaitingForRuns
            });
            // quiet window: the install keeps waiting while maintenance holds prune
            thread::sleep(Duration::from_millis(500));
            assert_eq!(
                status(client, &id).phase,
                ResticInstallPhase::WaitingForRuns,
                "install must wait while maintenance holds prune"
            );
            assert_eq!(fs::metadata(&binary).expect("binary").ino(), old_inode);
            rig.wrapper.release("prune");
            let end = wait_finished(client, &id);
            assert_eq!(end.outcome, Some(ResticInstallOutcome::Installed));
            assert_eq!(reported_version(&binary), RELEASE);

            let old_inode = reset_to_wrapper();
            let restore_dir = root.join("restore-target");
            fs::create_dir_all(&restore_dir).expect("mkdir restore target");
            let restore_before = rig.wrapper.of('S', "restore").len();
            rig.wrapper.hold("restore");
            client
                .start_restore(&RestoreRequest {
                    destination_id: fx.dest.id.as_str().to_string(),
                    snapshot_id,
                    selection: Vec::new(),
                    target: RestoreTarget::NewFolder {
                        dir: restore_dir.to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Never,
                    preview_id: None,
                })
                .expect("StartRestore");
            rig.wrapper
                .wait_for('S', "restore", restore_before + 1, Duration::from_secs(20));
            let id = client
                .start_restic_install()
                .expect("install during restore");
            wait_install(client, &id, INSTALL_TIMEOUT, "waiting_for_runs", |st| {
                st.phase == ResticInstallPhase::WaitingForRuns
            });
            // quiet window: the install keeps waiting while restore runs
            thread::sleep(Duration::from_millis(500));
            assert_eq!(
                status(client, &id).phase,
                ResticInstallPhase::WaitingForRuns,
                "install must wait while restore runs"
            );
            assert_eq!(fs::metadata(&binary).expect("binary").ino(), old_inode);
            rig.wrapper.release("restore");
            let end = wait_finished(client, &id);
            assert_eq!(end.outcome, Some(ResticInstallOutcome::Installed));
            assert_eq!(reported_version(&binary), RELEASE);

            let old_inode = reset_to_wrapper();
            let snapshots_before = rig.wrapper.of('S', "snapshots").len();
            rig.wrapper.hold("snapshots");
            let bus = variant.bus_name("S06B8O");
            let dest_id = fx.dest.id.as_str().to_string();
            let lister = thread::spawn(move || {
                KesticClient::connect(&bus, KESTIC_OBJECT_PATH)
                    .expect("connect")
                    .list_destination_snapshots(&dest_id)
                    .expect("ListDestinationSnapshots")
            });
            rig.wrapper.wait_for(
                'S',
                "snapshots",
                snapshots_before + 1,
                Duration::from_secs(20),
            );
            let id = client
                .start_restic_install()
                .expect("install during metadata");
            wait_install(client, &id, INSTALL_TIMEOUT, "waiting_for_runs", |st| {
                st.phase == ResticInstallPhase::WaitingForRuns
            });
            // quiet window: the install keeps waiting while snapshot listing runs
            thread::sleep(Duration::from_millis(500));
            assert_eq!(
                status(client, &id).phase,
                ResticInstallPhase::WaitingForRuns,
                "install must wait while snapshot listing runs"
            );
            assert_eq!(fs::metadata(&binary).expect("binary").ino(), old_inode);
            rig.wrapper.release("snapshots");
            let _ = lister.join().expect("lister finished");
            let end = wait_finished(client, &id);
            assert_eq!(end.outcome, Some(ResticInstallOutcome::Installed));
            assert_eq!(reported_version(&binary), RELEASE);
            rig.daemon.stop();
        },
    );
}

/// AC-M5-07-5 (a)–(d), daemon side: the offer to switch once the system restic is recent
/// enough, the switch to «Automatic», and removing the app-managed restic.
#[test]
fn ac_m5_07_5_switch_to_automatic_and_remove_app_managed() {
    run_isolated_test_with_system_programs(
        "ac_m5_07_5_switch_to_automatic_and_remove_app_managed",
        "KESTIC_M5_07_5A_INNER",
        |root| {
            let system = system_restic(root);
            replace_restic_0_16_4_stand_in(&system);
            let app = app_binary();
            write_restic_stand_in(&app, "0.19.1");
            let rig = source_rig(root, "S07A5");
            let client = &rig.daemon.client;

            let st = restic_status(client);
            assert_eq!(st.source, ResticSourceCode::Automatic);
            assert_eq!(st.binary_path, path_str(&app));
            let err = client.remove_app_managed_restic().expect_err("in use");
            assert_dbus_error_name(&err, IN_USE);
            let st = client
                .set_restic_provider(&ResticProvider::AppManaged)
                .expect("app-managed");
            assert!(!st.offer_switch_to_system, "0.16.4 is not enough");
            let err = client.remove_app_managed_restic().expect_err("in use");
            assert_dbus_error_name(&err, IN_USE);
            assert!(app.exists());

            client.check_availability(true).expect("CheckAvailability");
            replace_restic_stand_in(&system, "0.18.1");
            client.check_availability(false).expect("CheckAvailability");
            assert!(!restic_status(client).offer_switch_to_system);
            rig.clock.advance(Duration::from_secs(61));
            client.check_availability(false).expect("CheckAvailability");
            let st = restic_status(client);
            assert!(st.offer_switch_to_system, "{st:?}");
            assert_eq!(st.binary_path, path_str(&app), "still the chosen one");

            let st = client
                .set_restic_provider(&ResticProvider::Automatic)
                .expect("automatic");
            assert_eq!(st.binary_path, path_str(&system));
            assert!(!st.offer_switch_to_system);

            let st = restic_status(client);
            assert_eq!(st.source, ResticSourceCode::Automatic);
            assert!(st.valid);
            assert!(!st.offer_switch_to_system);
            assert_eq!(
                st.system,
                Some(ResticBinaryDto {
                    path: system.to_string_lossy().into_owned(),
                    version: Some("0.18.1".to_string()),
                    too_old: false,
                })
            );
            assert_eq!(
                st.app_managed.as_ref().map(|a| a.version.clone()),
                Some(Some("0.19.1".to_string()))
            );
            assert_eq!(st.install_id, None, "no installation runs");

            client.remove_app_managed_restic().expect("removed");
            assert!(!app.exists());
            let st = restic_status(client);
            assert_eq!(st.app_managed, None);
            assert_eq!(st.binary_path, path_str(&system));
            client
                .remove_app_managed_restic()
                .expect("nothing to remove");
            let err = client
                .set_restic_provider(&ResticProvider::AppManaged)
                .expect_err("not installed");
            assert_eq!(err.code(), ServiceErrorCode::InvalidInput);
            rig.daemon.stop();
        },
    );
}

/// AC-M5-07-5 (c): a backup that runs on the app-managed restic keeps it from being removed.
#[test]
fn ac_m5_07_5_remove_refused_while_a_run_uses_app_managed() {
    run_isolated_test_with_system_programs(
        "ac_m5_07_5_remove_refused_while_a_run_uses_app_managed",
        "KESTIC_M5_07_5B_INNER",
        |root| {
            replace_restic_stand_in(&system_restic(root), "0.18.1");
            let rig = source_rig(root, "S07A5R");
            let client = &rig.daemon.client;
            let app = app_binary();
            write_executable(
                &app,
                &format!("#!/bin/sh\nexec '{}' \"$@\"\n", rig.wrapper.path.display()),
            );
            let st = client
                .set_restic_provider(&ResticProvider::AppManaged)
                .expect("app-managed");
            assert_eq!(st.binary_path, path_str(&app));
            let fx = rig.add_backup("app", |_| {});

            rig.wrapper.hold("backup");
            let run_id = client.start_backup(&fx.backup_id_str).expect("start");
            wait_until("restic backup started", || {
                rig.wrapper
                    .entries()
                    .iter()
                    .any(|e| e.kind == 'S' && e.sub == "backup")
            });
            client
                .set_restic_provider(&ResticProvider::Automatic)
                .expect("automatic");
            let err = client
                .remove_app_managed_restic()
                .expect_err("the run uses it");
            assert_dbus_error_name(&err, IN_USE);
            assert!(app.exists());

            rig.wrapper.release("backup");
            wait_until_within(Duration::from_secs(60), "the run ended", || {
                let run = client.get_run_detail(&run_id).expect("GetRunDetail").run;
                !matches!(run.status(), RunStatus::Pending | RunStatus::Running)
            });
            wait_until("removed after the run", || {
                client.remove_app_managed_restic().is_ok()
            });
            assert!(!app.exists());
            rig.daemon.stop();
        },
    );
}

#[test]
fn restic_status_names_the_running_installation() {
    run_isolated_test_with_system_programs(
        "restic_status_names_the_running_installation",
        "KESTIC_M5_07_INSTALL_INNER",
        |root| {
            replace_restic_stand_in(&system_restic(root), "0.18.1");
            let rig = source_rig(root, "S07AI");
            let client = &rig.daemon.client;
            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed("0.99.0", &key);
            let archive = asset_path("0.99.0", &files.archive_name("amd64"));
            let mock =
                ReleaseMock::start_with(&files, vec![(archive.clone(), Route::StallAfterHeaders)]);
            let key_path = key.public_key_file().to_string_lossy().into_owned();
            let fpr = key.fingerprint().to_string();
            let base_url = mock.base_url();
            set_test_anchor(Some(
                TrustAnchor::from_lookup(|name| match name {
                    "KESTIC_TEST_RELEASE_URL" => Some(base_url.clone()),
                    "KESTIC_TEST_SIGNING_KEY" => Some(key_path.clone()),
                    "KESTIC_TEST_SIGNING_FPR" => Some(fpr.clone()),
                    _ => None,
                })
                .expect("test anchor"),
            ));

            assert_eq!(restic_status(client).install_id, None);
            let id = client.start_restic_install().expect("StartResticInstall");
            wait_until("archive requested", || mock.requests().contains(&archive));
            assert_eq!(restic_status(client).install_id, Some(id.clone()));
            client.cancel_restic_install(&id).expect("cancel");
            wait_until("installation ended", || {
                client.get_restic_install_status(&id).expect("status").state != "running"
            });
            assert_eq!(restic_status(client).install_id, None);
            rig.daemon.stop();
        },
    );
}

struct RemovingStore {
    binary: PathBuf,
    armed: Arc<AtomicBool>,
}

impl SecretStore for RemovingStore {
    fn set_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
        _: &SecretValue,
    ) -> Result<(), SecretError> {
        Ok(())
    }

    fn get_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        Ok(None)
    }

    fn delete_secret(&self, _: &DestinationId, _: &SecretKind) -> Result<(), SecretError> {
        Ok(())
    }

    fn check_availability(&self) -> Result<(), SecretError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            fs::remove_file(&self.binary).map_err(|err| SecretError::Io(err.to_string()))?;
        }
        Ok(())
    }
}

/// AC-M5-07-5 (c): the app-managed restic removed after `SetResticProvider` checked the chosen
/// path never becomes the source.
#[test]
fn ac_m5_07_5_source_never_points_at_a_removed_binary() {
    run_isolated_test_with_system_programs(
        "ac_m5_07_5_source_never_points_at_a_removed_binary",
        "KESTIC_M5_07_5R_INNER",
        |root| {
            for through_link in [false, true] {
                let app = app_binary();
                write_restic_stand_in(&app, "0.19.1");
                let chosen = if through_link {
                    let link = root.join("custom-link/restic");
                    fs::create_dir_all(link.parent().expect("parent")).expect("mkdir");
                    symlink(&app, &link).expect("symlink");
                    link
                } else {
                    app.clone()
                };
                let armed = Arc::new(AtomicBool::new(false));
                let store = RemovingStore {
                    binary: app.clone(),
                    armed: Arc::clone(&armed),
                };
                let base = if through_link { "S07R5L" } else { "S07R5D" };
                let rig = DaemonRig::start(root, &latest_variant(), base, START, |o| {
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                    o.set_restic_provider = false;
                    o.secret_store = Some(Arc::new(store));
                });
                let client = &rig.daemon.client;
                let config_before = fs::read(&rig.daemon.config_path).ok();

                armed.store(true, Ordering::SeqCst);
                let err = client
                    .set_restic_provider(&ResticProvider::Custom { path: chosen })
                    .expect_err("SetResticProvider on a removed restic");

                assert!(!app.exists(), "link: {through_link}");
                assert_eq!(
                    err.code(),
                    ServiceErrorCode::ResticUnavailable,
                    "link: {through_link}"
                );
                assert_eq!(
                    restic_status(client).source,
                    ResticSourceCode::Automatic,
                    "link: {through_link}"
                );
                assert_eq!(
                    fs::read(&rig.daemon.config_path).ok(),
                    config_before,
                    "link: {through_link}"
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M5-07-6 (a): «System» chosen explicitly with a system restic 0.16.4 refuses `StartBackup`.
#[test]
fn ac_m5_07_6_start_backup_with_too_old_explicit_system_restic_fails() {
    run_isolated_test_with_system_programs(
        "ac_m5_07_6_start_backup_with_too_old_explicit_system_restic_fails",
        "KESTIC_M5_07_6A_INNER",
        |root| {
            let system = system_restic(root);
            replace_restic_stand_in(&system, "0.18.1");
            let rig = source_rig(root, "S07A6");
            let client = &rig.daemon.client;
            client
                .set_restic_provider(&ResticProvider::System)
                .expect("SetResticProvider System");
            let fx = rig.add_backup("Alpha", |_| {});
            let runs_before = client.get_state().expect("GetState").recent_runs.len();

            replace_restic_0_16_4_stand_in(&system);
            rig.clock.advance(Duration::from_secs(61));
            client.check_availability(false).expect("CheckAvailability");
            let st = restic_status(client);
            assert!(!st.valid, "0.16.4 must be unusable: {st:?}");
            assert_eq!(st.error_kind, Some(ResticStatusCode::TooOld));
            assert_eq!(st.found_version.as_deref(), Some("0.16.4"));
            assert_eq!(
                st.error_message().map(|m| m.english()).as_deref(),
                Some("restic 0.16.4 is too old; Kestic needs at least 0.18.0")
            );

            let err = client
                .start_backup(&fx.backup_id_str)
                .expect_err("StartBackup with too-old explicit system restic");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.ResticUnavailable");
            let state = client.get_state().expect("GetState");
            assert_eq!(
                state.blocking.as_ref().map(|b| b.kind),
                Some(BlockingKind::ResticUnavailable)
            );
            let summary = backup_summary(&state, &fx.backup.id);
            assert_eq!(summary.active_run, None, "no run started");
            assert_eq!(state.recent_runs.len(), runs_before, "no run recorded");
            rig.daemon.stop();
        },
    );
}

#[test]
fn m5_07_choose_automatic_while_install_runs_keeps_automatic() {
    run_isolated_test_with_system_programs(
        "m5_07_choose_automatic_while_install_runs_keeps_automatic",
        "KESTIC_M5_07_151_INNER",
        |root| {
            let system = system_restic(root);
            replace_restic_stand_in(&system, "0.18.1");
            let app = app_binary();
            write_restic_stand_in(&app, "0.18.0");
            let rig = source_rig(root, "S07D1");
            let client = &rig.daemon.client;
            client
                .set_restic_provider(&ResticProvider::AppManaged)
                .expect("SetResticProvider AppManaged");

            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed("0.99.0", &key);
            let archive_name = files.archive_name("amd64");
            let archive = asset_path("0.99.0", &archive_name);
            let archive_bytes = files.assets[&archive_name].clone();
            let gate = Arc::new((Mutex::new(false), Condvar::new()));
            let mock = ReleaseMock::start_with(
                &files,
                vec![(
                    archive.clone(),
                    Route::WaitThenBody(archive_bytes, Arc::clone(&gate)),
                )],
            );
            let key_path = key.public_key_file().to_string_lossy().into_owned();
            let fpr = key.fingerprint().to_string();
            let base_url = mock.base_url();
            set_test_anchor(Some(
                TrustAnchor::from_lookup(|name| match name {
                    "KESTIC_TEST_RELEASE_URL" => Some(base_url.clone()),
                    "KESTIC_TEST_SIGNING_KEY" => Some(key_path.clone()),
                    "KESTIC_TEST_SIGNING_FPR" => Some(fpr.clone()),
                    _ => None,
                })
                .expect("test anchor"),
            ));

            let id = client.start_restic_install().expect("StartResticInstall");
            wait_until("archive requested", || mock.requests().contains(&archive));
            let st = client
                .set_restic_provider(&ResticProvider::Automatic)
                .expect("SetResticProvider Automatic while install runs");
            assert_eq!(st.source, ResticSourceCode::Automatic);
            assert_eq!(st.binary_path, path_str(&system));

            {
                let (lock, cvar) = &*gate;
                *lock.lock().expect("lock gate") = true;
                cvar.notify_all();
            }
            wait_until_within(Duration::from_secs(30), "install finished", || {
                client.get_restic_install_status(&id).expect("status").state != "running"
            });
            let end = client.get_restic_install_status(&id).expect("end status");
            assert_eq!(end.state, "done", "{end:?}");

            let st = restic_status(client);
            assert_eq!(
                st.source,
                ResticSourceCode::Automatic,
                "source must stay Automatic after install completes"
            );
            assert_eq!(st.binary_path, path_str(&system));
            assert_eq!(
                st.app_managed.as_ref().and_then(|a| a.version.as_deref()),
                Some("0.99.0")
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-20-1 (a): `RemoveAppManagedRestic` on a read-only folder answers with `NotWritable`.
#[test]
fn ac_m6_20_1_refused_delete_has_its_own_error() {
    run_isolated_test(
        "ac_m6_20_1_refused_delete_has_its_own_error",
        "KESTIC_M6_20_1_INNER",
        |root| {
            let dir = data_dir();
            let app = app_managed_binary(&dir);
            write_restic_stand_in(&app, "0.19.1");
            let rig = quiet_rig(root, "M6S20A");
            for mode in [0o555u32, 0o444u32] {
                fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).expect("chmod dir");

                let refused = rig.daemon.client.remove_app_managed_restic();
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
                let err = refused.expect_err("the folder is not writable");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotWritable");
                let err = KesticDbusError::from(err);
                assert_eq!(
                    err.code(),
                    ServiceErrorCode::NotWritable,
                    "(a) mode {mode:#o}: its own code"
                );
                assert_ne!(
                    err.code(),
                    ServiceErrorCode::Internal,
                    "(a) mode {mode:#o}: not Internal"
                );
                let KesticDbusError::NotWritable(detail) = &err else {
                    panic!("expected NotWritable, got {:?}", err.code());
                };
                assert_eq!(
                    detail,
                    dir.to_string_lossy().as_ref(),
                    "(a) mode {mode:#o}: the folder is the detail"
                );
                assert!(app.exists(), "mode {mode:#o}: the binary is still there");
            }
            rig.daemon.stop();
        },
    );
}
