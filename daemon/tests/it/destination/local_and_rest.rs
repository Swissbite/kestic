// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Local and REST destination onboarding, login validation, duplicate detection, and
//! Dolphin-reinit tests (`AC-M6-01-4`, `AC-M6-01-5`, `AC-M6-01-8`, `AC-M6-01-9`, `AC-M6-01-12`,
//! `AC-M6-18-1`, `AC-M6-18-3`).

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fixtures::{connect_local_repo, connect_rest_repo};
use common::isolation::{
    VersionDependent, latest_variant, restic_binaries_latest, restic_variants_all,
    restic_variants_latest,
};
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, UpdateNow, assert_dbus_error_name,
    destination_revision,
};
use common::{isolated_secret_store, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::excludes::onboarding_default_excludes;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{
    Backup, Destination, DestinationId, DestinationKind, RetentionPolicy, Run, RunStatus, Schedule,
    Source,
};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::secrets::{SecretKind, SecretStore};
use kestic_daemon::dbus_api::{
    BackendSecrets, DetectedSetupMode, KESTIC_BUS_NAME, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH,
    KitActivation,
};
use kestic_i18n::codes::ConnectionTestCode;
use kestic_i18n::messages::{REST_ADDRESS_WITH_LOGIN, UiText};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{s3_key, strong_password};
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::try_poll_every;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

fn rest(url: &str) -> Destination {
    Destination::new(
        "NAS",
        DestinationKind::Rest {
            url: url.to_string(),
            username: None,
        },
    )
    .expect("REST destination")
}

/// A daemon without scheduler and system monitors behind a restic wrapper, in the sandbox `base`.
fn start_rest_login_rig(root: &Path, base: &str) -> DaemonRig {
    common::daemon_rig::start_on_request_rig(root, &latest_variant(), base, |_| {})
}

/// The text of a refused D-Bus call.
fn error_text(err: &zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(_, Some(text), _) => text.clone(),
        other => panic!("expected a D-Bus MethodError with a text, got {other:?}"),
    }
}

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
                let mut opts = TestDaemonOpts::on_request(&sub, &bus, &variant.bin);
                opts.clock = Arc::new(FakeClock::new(datetime!(2026-12-05 10:00:00 UTC)));
                opts.timezone = TimezoneSpec::Named("UTC".to_string());
                let daemon = spawn_test_daemon(root, opts);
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
                let mut opts = TestDaemonOpts::on_request(&sub, &bus, &variant.bin);
                opts.clock = Arc::new(FakeClock::new(datetime!(2026-12-05 10:00:00 UTC)));
                opts.timezone = TimezoneSpec::Named("UTC".to_string());
                let daemon = spawn_test_daemon(root, opts);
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
                    cfg.destination(&dest.id).expect("dest").has_recovery_kit(),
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

/// AC-M6-01-4 (a), (b) & AC-M6-01-12 (d): local `rest-server` connection test with
/// `mode = "probe"` detects an existing repository as `connect` and an empty path as `init`.
#[test]
fn ac_m6_01_4_rest_server_probe_detects_connect_and_init() {
    run_isolated_test(
        "ac_m6_01_4_rest_server_probe_detects_connect_and_init",
        "KESTIC_M6_01_4_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::RepositoryFormat) {
                let label = variant.label;
                let sub = variant.sub("M6014");
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(&sub, &variant.bus_name("M6014"), &variant.bin),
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
                    Some(ConnectionTestCode::RepositoryMissing),
                    "AC-M6-01-12(d) {label}: RepositoryMissing"
                );
                let msg = match connect_empty.error_kind.unwrap().text("") {
                    UiText::Message(m) => m.english(),
                    UiText::Raw(r) => r,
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
                    Some(ConnectionTestCode::OtherRepository),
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
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(&sub, &variant.bus_name("M6015"), &variant.bin),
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

/// AC-M6-18-1: `AddDestination`, `UpdateDestination` and `TestDestinationConnection` with a REST
/// address that carries a login (a) refuse it with the message that points to the fields
/// «Username» and «Server password», (b) start no restic for it, and (c) save neither the config
/// nor a secret.
#[test]
fn ac_m6_18_1_login_in_rest_address_is_refused() {
    run_isolated_test(
        "ac_m6_18_1_login_in_rest_address_is_refused",
        "KESTIC_M6_18_1_INNER",
        |root| {
            let rig = start_rest_login_rig(root, "M6R18A");
            let client = &rig.daemon.client;
            let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
            let saved = rest(&server.url);
            connect_rest_repo(client, &rig.variant.bin, &server, &saved);

            let user = s3_key(12);
            let login = format!("{user}:{}", s3_key(24));
            let at_server = |path: &str| format!("http://{login}@127.0.0.1:{}{path}", server.port);
            let new_dest = rest(&at_server("/second"));
            let mut edited = saved.clone();
            edited.kind = DestinationKind::Rest {
                url: at_server("/"),
                username: None,
            };
            let repo_password = strong_password();
            let server_password = BackendSecrets::rest(&strong_password());
            let config_before = fs::read(&rig.daemon.config_path).expect("config");

            let added = client
                .add_destination(&new_dest, "init", &repo_password, &server_password)
                .expect_err("AddDestination refuses a login in the address");
            assert_dbus_error_name(&added, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(
                error_text(&added),
                REST_ADDRESS_WITH_LOGIN,
                "(a) AddDestination"
            );

            let revision = destination_revision(client, &saved);
            let updated = client
                .update_destination(&edited, "connect", "", &server_password, true, &revision)
                .expect_err("UpdateDestination refuses a login in the address");
            assert_dbus_error_name(&updated, "net.daester.Kestic.Error.InvalidInput");
            assert_eq!(
                error_text(&updated),
                REST_ADDRESS_WITH_LOGIN,
                "(a) UpdateDestination"
            );

            for (dest, mode) in [(&new_dest, "init"), (&edited, "connect")] {
                let tested = client
                    .test_destination_connection(dest, mode, &repo_password, &server_password)
                    .expect("TestDestinationConnection");
                assert_eq!(
                    tested.error_kind,
                    Some(ConnectionTestCode::InvalidInput),
                    "(a) TestDestinationConnection ({mode}): {tested:?}"
                );
                assert_eq!(
                    tested.detail, REST_ADDRESS_WITH_LOGIN,
                    "(a) TestDestinationConnection ({mode})"
                );
            }

            let restic_calls: Vec<_> = rig
                .wrapper
                .entries()
                .into_iter()
                .filter(|e| e.kind == 'S' && e.detail.contains(&user))
                .collect();
            assert!(
                restic_calls.is_empty(),
                "(b) restic started for the address with a login: {} calls",
                restic_calls.len()
            );

            assert_eq!(
                fs::read(&rig.daemon.config_path).expect("config"),
                config_before,
                "(c) config unchanged"
            );
            let store = isolated_secret_store();
            for (id, kind) in [
                (&new_dest.id, SecretKind::Repo),
                (&new_dest.id, SecretKind::Rest),
                (&saved.id, SecretKind::Rest),
            ] {
                assert!(
                    store.get_secret(id, &kind).expect("read secret").is_none(),
                    "(c) no secret `{kind}` stored for {id}"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-18-3 over D-Bus: (b) the daemon starts with a config whose REST address carries a login
/// and lists that destination, and (a) `AddDestination` adds a REST address without a login.
#[test]
fn ac_m6_18_3_dbus_address_without_login_and_old_config() {
    run_isolated_test(
        "ac_m6_18_3_dbus_address_without_login_and_old_config",
        "KESTIC_M6_18_3_INNER",
        |root| {
            let base = "M6R18B";
            let (config_path, _) = daemon_paths(root, &latest_variant().sub(base));
            let login = format!("{}:{}", s3_key(12), s3_key(24));
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../core/tests/fixtures/m6/config_rest_login.toml");
            let raw = fs::read_to_string(fixture).expect("read fixture");
            fs::create_dir_all(config_path.parent().expect("config dir")).expect("mkdir config");
            fs::write(&config_path, raw.replace("@LOGIN@", &login)).expect("write config");

            let rig = start_rest_login_rig(root, base);
            let client = &rig.daemon.client;
            let old_id = DestinationId::parse("rstlogin").expect("id");
            let state = client.get_state().expect("GetState");
            let old = state
                .destinations
                .iter()
                .find(|d| d.destination.id == old_id)
                .expect("(b) the destination of the loaded config is listed");
            assert_eq!(
                old.destination.kind,
                DestinationKind::Rest {
                    url: format!("http://{login}@127.0.0.1:9/kestic"),
                    username: None,
                },
                "(b) its address as saved"
            );

            let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
            let new_dest = rest(&format!("{}/second", server.url));
            let new_id = client
                .add_destination(
                    &new_dest,
                    "init",
                    &strong_password(),
                    &BackendSecrets::default(),
                )
                .expect("(a) AddDestination accepts an address without a login");
            let state = client.get_state().expect("GetState");
            assert!(
                state
                    .destinations
                    .iter()
                    .any(|d| d.destination.id.as_str() == new_id
                        && d.destination.kind == new_dest.kind),
                "(a) the destination is added"
            );
            rig.daemon.stop();
        },
    );
}

#[test]
fn duplicate_destination_location_rejected() {
    run_isolated_test(
        "duplicate_destination_location_rejected",
        "KESTIC_M1_S09_DUP_LOC",
        |root| {
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("", KESTIC_BUS_NAME, &restic_bin),
            );
            let client = &daemon.client;

            let cfg_path = root.join("cfg").join("kestic").join("config.toml");
            let repo_dir = root.join("repo-shared");
            let other_repo_dir = root.join("repo-other");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&other_repo_dir).expect("mkdir other repo");

            let dest1 = Destination::new(
                "Primary Local",
                DestinationKind::Local {
                    path: repo_dir.clone(),
                },
            )
            .expect("dest1");
            let repo_password = connect_local_repo(client, &restic_bin, &dest1);
            let cfg_before = fs::read(&cfg_path).expect("read config before duplicate checks");

            // Variant of the same directory (`repo-shared/.`) must be rejected by Test & Add.
            let dup_path_variant = PathBuf::from(format!("{}/.", repo_dir.display()));
            let dup_dest = Destination::new(
                "Duplicate Name",
                DestinationKind::Local {
                    path: dup_path_variant,
                },
            )
            .expect("dup_dest");

            let test_dup = client
                .test_destination_connection(
                    &dup_dest,
                    "connect",
                    &repo_password,
                    &BackendSecrets::default(),
                )
                .expect("TestDestinationConnection dup");
            assert!(!test_dup.ok, "duplicate location test must fail");
            assert_eq!(
                test_dup.error_kind.map(ConnectionTestCode::as_str),
                Some("duplicate_location")
            );

            let add_dup_err = client
                .add_destination(
                    &dup_dest,
                    "connect",
                    &repo_password,
                    &BackendSecrets::default(),
                )
                .expect_err("AddDestination with duplicate location must fail");
            assert_dbus_error_name(&add_dup_err, "net.daester.Kestic.Error.DuplicateLocation");
            assert_eq!(
                fs::read(&cfg_path).expect("read config after dup add"),
                cfg_before
            );

            // Second distinct destination cannot be edited to point to dest1's location.
            let dest2 = Destination::new(
                "Second Local",
                DestinationKind::Local {
                    path: other_repo_dir,
                },
            )
            .expect("dest2");
            connect_local_repo(client, &restic_bin, &dest2);

            let mut dest2_collision = dest2;
            dest2_collision.kind = DestinationKind::Local {
                path: PathBuf::from(format!("{}/", repo_dir.display())),
            };
            let upd_dup_err = client
                .update_destination_now(
                    &dest2_collision,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    true,
                )
                .expect_err("UpdateDestination into dest1 location must fail");
            assert_dbus_error_name(&upd_dup_err, "net.daester.Kestic.Error.DuplicateLocation");

            daemon.stop();
        },
    );
}

#[test]
fn edit_reinit_empty_folder_after_dolphin_delete() {
    run_isolated_test(
        "edit_reinit_empty_folder_after_dolphin_delete",
        "KESTIC_M1_S09_REINIT",
        |root| {
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("", KESTIC_BUS_NAME, &restic_bin),
            );
            let client = &daemon.client;
            let signals = KesticSignalCollector::start(
                KESTIC_BUS_NAME,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );

            let repo_dir = root.join("repo-reinit");
            let src_dir = root.join("src-docs");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("note.txt"), b"hello kestic\n").expect("write source file");

            let dest1 = Destination::new(
                "Primary Local",
                DestinationKind::Local {
                    path: repo_dir.clone(),
                },
            )
            .expect("dest1");
            connect_local_repo(client, &restic_bin, &dest1);
            let dest1_id = dest1.id.as_str().to_string();

            let backup = Backup::new("Docs", Source::folder(&src_dir), dest1.id.clone())
                .expect("valid backup");
            let backup_id = client.add_backup(&backup).expect("AddBackup");

            // Delete dest1's folder from disk and recreate it empty (simulating Dolphin / rm + mkdir).
            fs::remove_dir_all(&repo_dir).expect("delete repo_dir");
            fs::create_dir_all(&repo_dir).expect("recreate empty repo_dir");

            // Testing existing dest1 in `connect` mode must detect missing repo (`repository_missing`),
            // while testing in `init` mode with empty password uses the stored secret and succeeds.
            let check_missing = client
                .test_destination_connection(&dest1, "connect", "", &BackendSecrets::default())
                .expect("TestDestinationConnection connect on empty dir");
            assert!(!check_missing.ok);
            assert_eq!(
                check_missing.error_kind.map(ConnectionTestCode::as_str),
                Some("repository_missing")
            );

            let check_reinit = client
                .test_destination_connection(&dest1, "init", "", &BackendSecrets::default())
                .expect("TestDestinationConnection init on empty dir");
            assert!(
                check_reinit.ok,
                "TestDestinationConnection init should pass on empty folder: {check_reinit:?}"
            );

            // UpdateDestination with mode="init" initializes the repo in the empty folder while
            // keeping DestinationId, stored secrets, and attached backup intact.
            client
                .update_destination_now(&dest1, "init", "", &BackendSecrets::default(), true)
                .expect("UpdateDestination init on empty folder");
            assert!(
                repo_dir.join("config").is_file(),
                "restic repo config must be created by UpdateDestination(init)"
            );

            let state = client.get_state().expect("GetState");
            assert_eq!(state.destinations[0].destination.id.as_str(), dest1_id);
            assert_eq!(state.backups[0].backup.destination_id, dest1.id);

            signals.clear();
            let run_id = client
                .start_backup(&backup_id)
                .expect("StartBackup after reinit");
            signals.wait_until(Duration::from_secs(20), |sigs| {
                sigs.iter().any(|s| {
                    if let CapturedKesticSignal::RunUpdated(json) = s
                        && let Ok(run) = serde_json::from_str::<Run>(json)
                    {
                        return run.id().as_str() == run_id && run.status() == RunStatus::Ok;
                    }
                    false
                })
            });

            daemon.stop();
        },
    );
}
