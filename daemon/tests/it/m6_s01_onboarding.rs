// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S01a daemon integration tests (`AC-M6-01-8`, `AC-M6-01-9`).

use crate::common;

use common::m3::{M3DaemonOpts, restic_variants_all, restic_variants_latest, spawn_m3_daemon};
use common::{VersionDependent, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::excludes::onboarding_default_excludes;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{Backup, Destination, DestinationKind, RetentionPolicy, Schedule, Source};
use kestic_daemon::dbus_api::{BackendSecrets, DetectedSetupMode, KitActivation};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::try_poll_every;
use std::fs;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

/// AC-M6-01-8 (a), (b): probing/preparing up to step 4 without finishing leaves no repo, no
/// recovery key, and no config; `init` and `key add` execute only on completion.
#[test]
fn ac_m6_01_8_cancel_before_finish_creates_nothing() {
    run_isolated_test(
        "ac_m6_01_8_cancel_before_finish_creates_nothing",
        "KESTIC_M6_01_8_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let sub = variant.sub("M6018");
                let bus = variant.bus_name("M6018");
                let mut opts = M3DaemonOpts::on_request(&sub, &bus, &variant.bin);
                opts.clock = Arc::new(FakeClock::new(datetime!(2026-12-05 10:00:00 UTC)));
                let daemon = spawn_m3_daemon(root, opts);
                let work = root.join(&sub);
                let repo = work.join("repo");
                fs::create_dir_all(&repo).expect("repo folder");
                let dest = Destination::new("Local", DestinationKind::Local { path: repo.clone() })
                    .expect("dest");
                let password = strong_password();
                let cfg_before = fs::read_to_string(&daemon.config_path).ok();

                // Step 3: connection test only (no init, no config write).
                let test_res = daemon
                    .client
                    .test_destination_connection(
                        &dest,
                        "init",
                        &password,
                        &BackendSecrets::default(),
                    )
                    .expect("test connection");
                assert!(test_res.ok, "connection test ok");

                // Simulate cancel before Step 5: neither repo config, nor recovery key, nor config changes exist.
                assert!(
                    !repo.join("config").exists(),
                    "(a) no repository initialized before completion"
                );
                assert_eq!(
                    fs::read_to_string(&daemon.config_path).ok(),
                    cfg_before,
                    "(a) config.toml unchanged before completion"
                );
                let state = daemon.client.get_state().expect("get_state");
                assert!(state.destinations.is_empty(), "(a) no destinations");
                assert!(state.backups.is_empty(), "(a) no backups");

                // (b) Now complete: init + key add + backup creation.
                let passphrase = new_kit_passphrase().expect("passphrase");
                daemon
                    .client
                    .add_destination(&dest, "init", &password, &BackendSecrets::default())
                    .expect("AddDestination");
                let outcome = daemon
                    .client
                    .activate_kit(dest.id.as_str(), &passphrase, "");
                assert!(
                    matches!(outcome, KitActivation::Active),
                    "(b) recovery key created on completion: {outcome:?}"
                );
                assert!(
                    repo.join("config").exists(),
                    "(b) repo initialized on completion"
                );
                assert!(
                    daemon.config_path.exists(),
                    "(b) config.toml written on completion"
                );

                daemon.stop();
            }
        },
    );
}

/// AC-M6-01-9 (a), (b), (c): "Save, Back Up Later" creates destination, backup, and kit,
/// starts no run, and schedules the next run according to the daily 12:00 schedule.
#[test]
fn ac_m6_01_9_save_later_creates_without_running() {
    run_isolated_test(
        "ac_m6_01_9_save_later_creates_without_running",
        "KESTIC_M6_01_9_INNER",
        |root| {
            for variant in restic_variants_latest() {
                let sub = variant.sub("M6019");
                let bus = variant.bus_name("M6019");
                let mut opts = M3DaemonOpts::on_request(&sub, &bus, &variant.bin);
                opts.clock = Arc::new(FakeClock::new(datetime!(2026-12-05 10:00:00 UTC)));
                let daemon = spawn_m3_daemon(root, opts);
                let work = root.join(&sub);
                let src = work.join("home");
                let repo = work.join("repo");
                fs::create_dir_all(&src).expect("src");
                fs::create_dir_all(&repo).expect("repo");
                fs::write(src.join("doc.txt"), b"hello").expect("doc");

                let dest =
                    Destination::new("Local", DestinationKind::Local { path: repo }).expect("dest");
                let password = strong_password();
                let passphrase = new_kit_passphrase().expect("passphrase");

                daemon
                    .client
                    .add_destination(&dest, "init", &password, &BackendSecrets::default())
                    .expect("AddDestination");
                let outcome = daemon
                    .client
                    .activate_kit(dest.id.as_str(), &passphrase, "");
                assert!(matches!(outcome, KitActivation::Active), "(a) kit active");

                let mut backup =
                    Backup::new("Home", Source::folder(&src), dest.id.clone()).expect("backup");
                backup.schedule = Schedule::default_scheduled();
                backup.retention = RetentionPolicy::standard();
                backup.excludes = onboarding_default_excludes(Some(&src), None);
                daemon.client.add_backup(&backup).expect("AddBackup");

                let state = daemon.client.get_state().expect("get_state");
                assert_eq!(state.destinations.len(), 1, "(a) destination created");
                assert_eq!(state.backups.len(), 1, "(a) backup created");
                let cfg = load_config(&daemon.config_path).expect("load_config");
                assert!(
                    cfg.destination(&dest.id)
                        .expect("dest")
                        .recovery_kit_key_id
                        .is_some(),
                    "(a) recovery kit key recorded"
                );
                assert!(state.recent_runs.is_empty(), "(b) no run started");
                assert_eq!(
                    state.backups[0].next_scheduled_at_unix,
                    Some(datetime!(2026-12-05 12:00:00 UTC).unix_timestamp()),
                    "(c) next run follows daily 12:00 UTC schedule: {:?}",
                    state.backups[0]
                );

                daemon.stop();
            }
        },
    );
}

/// AC-M6-01-4 (a), (b): local `rest-server` connection test with `mode = "probe"` detects an
/// existing repository as `connect` and an empty path as `init`.
#[test]
fn ac_m6_01_4_rest_server_probe_detects_connect_and_init() {
    run_isolated_test(
        "ac_m6_01_4_rest_server_probe_detects_connect_and_init",
        "KESTIC_M6_01_4_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::RepositoryFormat) {
                let label = variant.label;
                let sub = variant.sub("M6014");
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("M6014"), &variant.bin),
                );
                let work = root.join(&sub);
                fs::create_dir_all(&work).expect("work");

                // (b) Empty rest-server path -> detected_mode == Init
                let empty_srv = RestServerGuard::start_with_auth(&work.join("empty"));
                let empty_dest = Destination::new(
                    "RestEmpty",
                    DestinationKind::Rest {
                        url: empty_srv.url.clone(),
                        username: Some("alice".to_string()),
                    },
                )
                .expect("empty dest");
                let empty_secrets = BackendSecrets {
                    rest_password: empty_srv.password().to_string(),
                    ..BackendSecrets::default()
                };
                let probe_empty = daemon
                    .client
                    .test_destination_connection(&empty_dest, "probe", "", &empty_secrets)
                    .expect("probe empty");
                assert!(
                    probe_empty.ok,
                    "(b) {label}: probe empty ok: {probe_empty:?}"
                );
                assert_eq!(
                    probe_empty.detected_mode,
                    Some(DetectedSetupMode::Init),
                    "(b) {label}: empty path detected as init"
                );
                // AC-M6-01-12 (d): connect mode on empty repo returns RepositoryMissing ("No backup here.")
                let connect_empty = daemon
                    .client
                    .test_destination_connection(
                        &empty_dest,
                        "connect",
                        &strong_password(),
                        &empty_secrets,
                    )
                    .expect("connect empty");
                assert!(
                    !connect_empty.ok,
                    "AC-M6-01-12(d) {label}: connect mode on empty path fails"
                );
                assert_eq!(
                    connect_empty.error_kind,
                    Some(kestic_i18n::codes::ConnectionTestCode::RepositoryMissing),
                    "AC-M6-01-12(d) {label}: RepositoryMissing"
                );
                let msg = match connect_empty.error_kind.unwrap().text("") {
                    kestic_i18n::messages::UiText::Message(m) => m.english(),
                    kestic_i18n::messages::UiText::Raw(r) => r,
                };
                assert_eq!(
                    msg, "No backup here.",
                    "AC-M6-01-12(d) {label}: message text"
                );

                // (a) Existing repo on rest-server -> detected_mode == Connect
                let existing_srv = RestServerGuard::start_with_auth(&work.join("existing"));
                let existing_dest = Destination::new(
                    "RestExisting",
                    DestinationKind::Rest {
                        url: existing_srv.url.clone(),
                        username: Some("alice".to_string()),
                    },
                )
                .expect("existing dest");
                let existing_secrets = BackendSecrets {
                    rest_password: existing_srv.password().to_string(),
                    ..BackendSecrets::default()
                };
                let pw = strong_password();
                daemon
                    .client
                    .add_destination(&existing_dest, "init", &pw, &existing_secrets)
                    .expect("seed existing repo");
                let probe_existing = daemon
                    .client
                    .test_destination_connection(&existing_dest, "probe", "", &existing_secrets)
                    .expect("probe existing");
                assert!(
                    probe_existing.ok,
                    "(a) {label}: probe existing ok: {probe_existing:?}"
                );
                assert_eq!(
                    probe_existing.detected_mode,
                    Some(DetectedSetupMode::Connect),
                    "(a) {label}: existing repo detected as connect"
                );

                // Saved destination with altered URL and mode = "probe" must refuse with OtherRepository.
                let mut altered_dest = existing_dest;
                altered_dest.kind = DestinationKind::Rest {
                    url: empty_srv.url,
                    username: Some("alice".to_string()),
                };
                let probe_altered = daemon
                    .client
                    .test_destination_connection(
                        &altered_dest,
                        "probe",
                        "",
                        &BackendSecrets::default(),
                    )
                    .expect("probe altered saved dest");
                assert!(!probe_altered.ok, "{label}: altered saved dest refused");
                assert_eq!(
                    probe_altered.error_kind,
                    Some(kestic_i18n::codes::ConnectionTestCode::OtherRepository),
                    "{label}: altered saved dest returns OtherRepository without probing new server"
                );

                daemon.stop();
            }
        },
    );
}

/// AC-M6-01-5 (a): `StartDraftBackupDryRun` runs `backup --dry-run` on a source with known size
/// without creating any real repo or config, and returns the size estimate.
#[test]
fn ac_m6_01_5_summary_dry_run_size_estimate() {
    run_isolated_test(
        "ac_m6_01_5_summary_dry_run_size_estimate",
        "KESTIC_M6_01_5_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::BackupProgress) {
                let label = variant.label;
                let sub = variant.sub("M6015");
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("M6015"), &variant.bin),
                );
                let work = root.join(&sub);
                let src = work.join("src");
                fs::create_dir_all(&src).expect("src");
                let payload = vec![b'a'; 4096];
                fs::write(src.join("known.bin"), &payload).expect("write known file");

                let cfg_before = fs::read_to_string(&daemon.config_path).ok();
                let excludes_json =
                    serde_json::to_string(&onboarding_default_excludes(Some(&src), None))
                        .expect("excludes json");
                let preview_id = daemon
                    .client
                    .start_draft_backup_dry_run(&src.to_string_lossy(), &excludes_json, "")
                    .expect("start_draft_backup_dry_run");

                let final_status =
                    try_poll_every(Duration::from_secs(30), Duration::from_millis(100), || {
                        let st = daemon
                            .client
                            .get_backup_dry_run_status(&preview_id)
                            .expect("get_backup_dry_run_status");
                        (st.state != "running").then_some(st)
                    })
                    .unwrap_or_else(|| panic!("{label}: draft dry-run timed out"));
                assert_eq!(
                    final_status.state, "done",
                    "(a) {label}: dry-run done: {final_status:?}"
                );
                let result = final_status.result.expect("(a) dry-run result present");
                assert_eq!(
                    result.total_bytes, 4096,
                    "(a) {label}: exact total_bytes == 4096, got {}",
                    result.total_bytes
                );
                assert_eq!(
                    result.total_files, 1,
                    "(a) {label}: exact total_files == 1, got {}",
                    result.total_files
                );
                assert_eq!(
                    fs::read_to_string(&daemon.config_path).ok(),
                    cfg_before,
                    "(a) {label}: config.toml unchanged by draft dry-run"
                );

                // Symlinked destination_local_path inside source must still be excluded.
                let link_src = work.join("link_src");
                symlink(&src, &link_src).expect("symlink src");
                let symlinked_vault = link_src.join("vault");
                fs::create_dir_all(&symlinked_vault).expect("vault dir");
                fs::write(symlinked_vault.join("ignored.bin"), vec![b'z'; 50_000])
                    .expect("vault payload");
                let symlink_preview_id = daemon
                    .client
                    .start_draft_backup_dry_run(
                        &src.to_string_lossy(),
                        &excludes_json,
                        &symlinked_vault.to_string_lossy(),
                    )
                    .expect("start_draft_backup_dry_run symlinked");
                let symlink_status =
                    try_poll_every(Duration::from_secs(30), Duration::from_millis(100), || {
                        let st = daemon
                            .client
                            .get_backup_dry_run_status(&symlink_preview_id)
                            .expect("get_backup_dry_run_status symlinked");
                        (st.state != "running").then_some(st)
                    })
                    .unwrap_or_else(|| panic!("{label}: symlinked draft dry-run timed out"));
                assert_eq!(
                    symlink_status.state, "done",
                    "{label}: symlinked dry-run done"
                );
                let symlink_res = symlink_status.result.expect("symlinked result");
                assert_eq!(
                    symlink_res.total_bytes, 4096,
                    "{label}: symlinked local destination excluded (got {})",
                    symlink_res.total_bytes
                );
                assert_eq!(
                    symlink_res.total_files, 1,
                    "{label}: symlinked local destination file count == 1"
                );

                daemon.stop();
            }
        },
    );
}
