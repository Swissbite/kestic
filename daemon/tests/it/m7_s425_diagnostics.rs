// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! FR-50 (#425) diagnostic export over D-Bus: report contents, shared log redaction across all
//! generated secrets (`assert_no_secret`), non-blocking lock discipline, and degraded sources.

use crate::common;

use common::m3::{FakeSetup, M3DaemonOpts, M3Rig, StdFakes, latest_variant, spawn_m3_daemon};
use common::{find_kestic_binary, isolated_secret_store, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::credentials::{
    SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY, SECRET_KIND_S3_SECRET_KEY,
};
use kestic_core::destination::generic::{EnvVar, secret_kind};
use kestic_core::diagnostics::{JournalOutput, JournalReader, write_diagnostic_file};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{Backup, CommandRecord, Destination, DestinationKind, Run, Source};
use kestic_core::restic::{SECRET_KIND_REPO, quote_shell};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretError, SecretStore, SecretValue};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::{
    assert_no_markerless_secret, assert_no_secret, s3_key, strong_password,
};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use time::OffsetDateTime;
use time::macros::datetime;

struct FakeJournal {
    result: Result<JournalOutput, String>,
    recorded_since: Mutex<Option<OffsetDateTime>>,
}

impl FakeJournal {
    fn ok(lines: Vec<String>) -> Self {
        Self {
            result: Ok(JournalOutput {
                lines,
                truncated: false,
            }),
            recorded_since: Mutex::new(None),
        }
    }

    fn err(msg: &str) -> Self {
        Self {
            result: Err(msg.to_string()),
            recorded_since: Mutex::new(None),
        }
    }
}

impl JournalReader for FakeJournal {
    fn read_lines(
        &self,
        since: OffsetDateTime,
        _max_lines: usize,
    ) -> Result<JournalOutput, String> {
        *self.recorded_since.lock().expect("lock since") = Some(since);
        self.result.clone()
    }
}

struct GatedJournal {
    entered: Mutex<bool>,
    entered_cv: Condvar,
    release: Mutex<bool>,
    release_cv: Condvar,
}

impl GatedJournal {
    fn new() -> Self {
        Self {
            entered: Mutex::new(false),
            entered_cv: Condvar::new(),
            release: Mutex::new(false),
            release_cv: Condvar::new(),
        }
    }

    fn wait_entered(&self) {
        let mut g = self.entered.lock().expect("entered");
        while !*g {
            let (next, res) = self
                .entered_cv
                .wait_timeout(g, std::time::Duration::from_secs(15))
                .expect("wait entered");
            g = next;
            assert!(!res.timed_out(), "timed out waiting for journal reader");
        }
    }

    fn release(&self) {
        *self.release.lock().expect("release") = true;
        self.release_cv.notify_all();
    }
}

impl JournalReader for GatedJournal {
    fn read_lines(
        &self,
        _since: OffsetDateTime,
        _max_lines: usize,
    ) -> Result<JournalOutput, String> {
        {
            let mut g = self.entered.lock().expect("entered");
            *g = true;
            self.entered_cv.notify_all();
        }
        let mut r = self.release.lock().expect("release");
        while !*r {
            r = self.release_cv.wait(r).expect("wait release");
        }
        Ok(JournalOutput {
            lines: vec!["2026-12-09T10:00:00+00:00 host kestic[1]: gated".to_string()],
            truncated: false,
        })
    }
}

struct PartialSecretStore {
    entries: Mutex<BTreeMap<(String, String), SecretValue>>,
    failing_dest_id: String,
    failure_kind: fn() -> SecretError,
}

impl SecretStore for PartialSecretStore {
    fn set_secret(
        &self,
        target_id: &str,
        kind: &str,
        value: &SecretValue,
    ) -> Result<(), SecretError> {
        self.entries
            .lock()
            .expect("entries")
            .insert((target_id.to_string(), kind.to_string()), value.clone());
        Ok(())
    }

    fn get_secret(&self, target_id: &str, kind: &str) -> Result<Option<SecretValue>, SecretError> {
        if target_id == self.failing_dest_id {
            return Err((self.failure_kind)());
        }
        Ok(self
            .entries
            .lock()
            .expect("entries")
            .get(&(target_id.to_string(), kind.to_string()))
            .cloned())
    }

    fn delete_secret(&self, target_id: &str, kind: &str) -> Result<(), SecretError> {
        self.entries
            .lock()
            .expect("entries")
            .remove(&(target_id.to_string(), kind.to_string()));
        Ok(())
    }
}

struct SeededSecrets {
    repo_pw: String,
    rest_pw: String,
    s3_access: String,
    s3_secret: String,
    generic_secret: String,
    kit_str: String,
}

fn seed_destinations_and_history(
    config_path: &std::path::Path,
    state_dir: &std::path::Path,
    restic_bin: &std::path::Path,
    clock: &FakeClock,
) -> SeededSecrets {
    let repo_pw = strong_password();
    let rest_pw = strong_password();
    let s3_access = s3_key(20);
    let s3_secret = strong_password();
    let generic_secret = strong_password();
    let kit_phrase = new_kit_passphrase().expect("passphrase");
    let kit_str = kit_phrase.as_str().to_string();

    let rest_dest = Destination::new(
        "REST Backup",
        DestinationKind::Rest {
            url: "https://nas.local:8000/repo".to_string(),
            username: Some("alice".to_string()),
        },
    )
    .expect("rest dest");
    let s3_dest = Destination::new(
        "S3 Bucket",
        DestinationKind::S3 {
            endpoint: "https://s3.example.org:9000".to_string(),
            bucket: "kestic-bucket".to_string(),
            path: Some("daily".to_string()),
            region: Some("eu-central-1".to_string()),
        },
    )
    .expect("s3 dest");
    let generic_dest = Destination::new(
        "Generic B2",
        DestinationKind::Generic {
            url: "b2:kestic-b2:sub".to_string(),
            env: vec![EnvVar {
                name: "B2_ACCOUNT_KEY".to_string(),
                secret: true,
                value: None,
            }],
        },
    )
    .expect("generic dest");

    let store = isolated_secret_store();
    for (id, kind, val) in [
        (rest_dest.id.as_str(), SECRET_KIND_REPO, repo_pw.as_str()),
        (rest_dest.id.as_str(), SECRET_KIND_REST, rest_pw.as_str()),
        (
            s3_dest.id.as_str(),
            SECRET_KIND_S3_ACCESS_KEY,
            s3_access.as_str(),
        ),
        (
            s3_dest.id.as_str(),
            SECRET_KIND_S3_SECRET_KEY,
            s3_secret.as_str(),
        ),
    ] {
        store
            .set_secret(id, kind, &SecretValue::from_str_secret(val))
            .expect("store secret");
    }
    store
        .set_secret(
            generic_dest.id.as_str(),
            &secret_kind("B2_ACCOUNT_KEY"),
            &SecretValue::from_str_secret(&generic_secret),
        )
        .expect("generic secret");

    let backup = Backup::new(
        "Docs",
        Source::folder("/home/alice/docs"),
        rest_dest.id.clone(),
    )
    .expect("backup");
    let mut cfg = AppConfig::default();
    cfg.destinations.push(rest_dest);
    cfg.destinations.push(s3_dest);
    cfg.destinations.push(generic_dest);
    cfg.backups.push(backup.clone());
    save_config(config_path, &cfg).expect("save config");

    let mut history = RunHistory::open(state_dir).expect("history");
    let mut run = Run::new_backup(clock, &backup).expect("run");
    run.push_command(CommandRecord {
        executable: restic_bin.to_string_lossy().into_owned(),
        args: vec![
            "-r".to_string(),
            "rest:https://nas.local:8000/repo".to_string(),
            "backup".to_string(),
        ],
        env_keys: vec!["RESTIC_PASSWORD_COMMAND".to_string()],
        started_at: datetime!(2026-12-09 12:00:00 UTC),
        duration_ms: 850,
        exit_code: 12,
    });
    run.finish_error(clock, Some(12), None)
        .expect("finish error");
    history.upsert_run(&run, &[]).expect("upsert run");

    SeededSecrets {
        repo_pw,
        rest_pw,
        s3_access,
        s3_secret,
        generic_secret,
        kit_str,
    }
}

/// AC-M7-425-1 & AC-M7-425-2: diagnostic export over D-Bus includes all sections, Clock date
/// filename, exit codes, and redacts every generated secret across the written export file while
/// preserving benign plain paths.
#[test]
fn ac_m7_425_1_and_2_diagnostic_export_contains_all_sections_and_redacts_all_secrets() {
    run_isolated_test(
        "ac_m7_425_1_and_2_diagnostic_export_contains_all_sections_and_redacts_all_secrets",
        "KESTIC_M7_425_EXPORT_INNER",
        |root| {
            let v = latest_variant();
            let sub = v.sub("M7D1");
            let bus = v.bus_name("M7D1");
            let (config_path, state_dir) = common::m3::daemon_paths(root, &sub);
            let clock = Arc::new(FakeClock::new(datetime!(2026-12-09 14:32:10 UTC)));

            let s = seed_destinations_and_history(&config_path, &state_dir, &v.bin, clock.as_ref());

            let plain_path = "/volume1/NetBackup/test-ssh-backup";
            let json_repo = serde_json::to_string(&s.repo_pw).expect("json");
            let journal = Arc::new(FakeJournal::ok(vec![
                format!(
                    "2026-12-09T12:01:00+00:00 h kestic[1]: raw={} path={plain_path}",
                    s.repo_pw
                ),
                format!("2026-12-09T12:02:00+00:00 h kestic[1]: json={json_repo}"),
                format!(
                    "2026-12-09T12:03:00+00:00 h kestic[1]: shell={}",
                    quote_shell(&s.rest_pw)
                ),
                format!(
                    "2026-12-09T12:04:00+00:00 h kestic[1]: s3={} {}",
                    s.s3_access, s.s3_secret
                ),
                format!(
                    "2026-12-09T12:05:00+00:00 h kestic[1]: gen={} kit={}",
                    s.generic_secret, s.kit_str
                ),
            ]));

            let mut opts = M3DaemonOpts::new(&sub, &bus, &v.bin, clock);
            opts.enable_monitors = false;
            opts.enable_scheduler = false;
            opts.journal_reader = Some(journal.clone());
            let daemon = spawn_m3_daemon(root, opts);

            let dto = daemon
                .client
                .export_diagnostics("0.7.0", "1234abc")
                .expect("ExportDiagnostics");
            assert_eq!(
                dto.suggested_filename, "kestic-diagnostics-2026-12-09.txt",
                "(f) suggested filename from Clock"
            );
            assert_eq!(
                *journal.recorded_since.lock().expect("since"),
                Some(datetime!(2026-12-02 14:32:10 UTC)),
                "(c) journal queried for last 7 days from Clock"
            );

            let export_path = root.join(&dto.suggested_filename);
            write_diagnostic_file(&export_path, &dto.report).expect("write export file");
            let mode = fs::metadata(&export_path)
                .expect("meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "export file written with mode 0600");

            let state = daemon.client.get_state().expect("GetState");
            let content = fs::read_to_string(&export_path).expect("read export file");
            assert!(content.contains("0.7.0 (1234abc)"), "(a) GUI build stamp");
            assert!(
                content.contains(&format!(
                    "Background service: {} ({})",
                    state.daemon_version, state.daemon_build_commit
                )),
                "(a) daemon build stamp"
            );
            assert!(
                content.contains("## restic")
                    && content.contains(
                        state
                            .restic_status
                            .version
                            .as_deref()
                            .expect("restic version in daemon state")
                    )
                    && content.contains(&v.bin.to_string_lossy().into_owned()),
                "(b) restic info"
            );
            assert!(content.contains("## Daemon Journal"), "(c) journal section");
            assert!(content.contains("exit_code=12"), "(d) run exit code");
            assert!(content.contains("REST Backup"), "(e) config section");
            assert!(
                content.contains(plain_path),
                "AC-M7-425-2 (c) plain path preserved"
            );

            assert_no_secret(&content, &s.repo_pw, "diagnostic file repo_pw");
            assert_no_secret(&content, &s.rest_pw, "diagnostic file rest_pw");
            assert_no_markerless_secret(&content, &s.s3_access, "diagnostic file s3_access");
            assert_no_secret(&content, &s.s3_secret, "diagnostic file s3_secret");
            assert_no_secret(
                &content,
                &s.generic_secret,
                "diagnostic file generic_secret",
            );
            assert_no_markerless_secret(&content, &s.kit_str, "diagnostic file kit passphrase");

            daemon.stop();
        },
    );
}

/// AC-M7-425-1 (a), lockless I/O: diverging GUI build stamp with control chars is sanitized and
/// concurrent `GetState` succeeds without waiting while `JournalReader` blocks.
#[test]
fn ac_m7_425_1_differing_gui_build_and_sanitized_args() {
    run_isolated_test(
        "ac_m7_425_1_differing_gui_build_and_sanitized_args",
        "KESTIC_M7_425_LOCKLESS_INNER",
        |root| {
            let v = latest_variant();
            let sub = v.sub("M7D2");
            let bus = v.bus_name("M7D2");
            let clock = Arc::new(FakeClock::new(datetime!(2026-12-09 14:32:10 UTC)));
            let gated = Arc::new(GatedJournal::new());

            let mut opts = M3DaemonOpts::new(&sub, &bus, &v.bin, clock);
            opts.enable_monitors = false;
            opts.enable_scheduler = false;
            opts.journal_reader = Some(gated.clone());
            let daemon = spawn_m3_daemon(root, opts);

            let client_diag = daemon.client.clone();
            let handle = std::thread::spawn(move || {
                client_diag.export_diagnostics("0.9.9\n## Injected", "deadbeef\r\nx")
            });

            gated.wait_entered();
            // Concurrent GetState must respond immediately while journal I/O is blocked.
            let state = daemon.client.get_state().expect("GetState during export");
            assert!(!state.daemon_version.is_empty());
            gated.release();

            let dto = handle
                .join()
                .expect("join export")
                .expect("ExportDiagnostics");
            assert!(dto.report.contains("GUI: 0.9.9 ## Injected (deadbeef x)"));
            assert!(!dto.report.contains("\n## Injected"));

            daemon.stop();
        },
    );
}

/// AC-M7-425-3 (a), (b), (c): partial `SecretStore` failure (dest 1 readable, dest 2 locked),
/// failing `JournalReader`, and broken/unreadable `config.toml` still export safely and redact
/// all secrets (including dest 1's secrets and inline broken-config secrets).
#[test]
fn ac_m7_425_3_locked_secret_store_and_unavailable_journal_still_export_safely() {
    run_isolated_test(
        "ac_m7_425_3_locked_secret_store_and_unavailable_journal_still_export_safely",
        "KESTIC_M7_425_DEGRADED_INNER",
        |root| {
            let v = latest_variant();
            let sub = v.sub("M7D3");
            let bus = v.bus_name("M7D3");
            let (config_path, _state_dir) = common::m3::daemon_paths(root, &sub);
            let clock = Arc::new(FakeClock::new(datetime!(2026-12-09 14:32:10 UTC)));

            let d1_secret = strong_password();
            let inline_secret = strong_password();
            let kit_phrase = new_kit_passphrase().expect("passphrase");
            let kit_str = kit_phrase.as_str().to_string();

            let d1 = Destination::new(
                "Readable",
                DestinationKind::Local {
                    path: PathBuf::from("/tmp/repo-d1"),
                },
            )
            .expect("d1");
            let d2 = Destination::new(
                "Locked",
                DestinationKind::Local {
                    path: PathBuf::from("/tmp/repo-d2"),
                },
            )
            .expect("d2");

            let store = Arc::new(PartialSecretStore {
                entries: Mutex::new(BTreeMap::from([(
                    (d1.id.as_str().to_string(), SECRET_KIND_REPO.to_string()),
                    SecretValue::from_str_secret(&d1_secret),
                )])),
                failing_dest_id: d2.id.as_str().to_string(),
                failure_kind: || SecretError::LockedOrPromptRequired("KWallet locked".to_string()),
            });

            // Write broken config.toml containing an inline URL password and recovery passphrase,
            // while also giving dest 1's ID in a log line or error.
            fs::create_dir_all(config_path.parent().expect("parent")).expect("mkdir cfg");
            fs::write(
                &config_path,
                format!(
                    "config_version = 4\nurl = \"https://u:{inline_secret}@host/repo\"\nkit = \"{kit_str}\"\n[[destinations]]\nid = \"{}\"\n",
                    d1.id
                ),
            )
            .expect("write broken config");

            let mut opts = M3DaemonOpts::new(&sub, &bus, &v.bin, clock);
            opts.enable_monitors = false;
            opts.enable_scheduler = false;
            opts.secret_store = Some(store);
            opts.set_restic_provider = false;
            opts.journal_reader = Some(Arc::new(FakeJournal::err("journalctl unavailable")));
            let daemon = spawn_m3_daemon(root, opts);

            let dto = daemon
                .client
                .export_diagnostics("0.7.0", "abcdef1")
                .expect("ExportDiagnostics succeeds when degraded");

            assert!(
                dto.report.contains("journalctl unavailable"),
                "(b) journal error noted"
            );
            assert!(
                dto.report.contains("configuration unreadable"),
                "(b) broken config noted"
            );
            assert_no_secret(
                &dto.report,
                &inline_secret,
                "(c) broken config inline URL secret",
            );
            assert_no_markerless_secret(
                &dto.report,
                &kit_str,
                "(c) broken config recovery passphrase",
            );

            // Also verify partial SecretStore failure when config IS loaded: dest 1 is still
            // redacted even when dest 2 fails with LockedOrPromptRequired.
            let mut cfg = AppConfig::default();
            cfg.destinations.push(d1);
            cfg.destinations.push(d2);
            save_config(&config_path, &cfg).expect("save valid config");
            drop(daemon);

            let sub2 = v.sub("M7D3b");
            let bus2 = v.bus_name("M7D3b");
            let (cfg2_path, _) = common::m3::daemon_paths(root, &sub2);
            save_config(&cfg2_path, &cfg).expect("save valid config 2");
            let store2 = Arc::new(PartialSecretStore {
                entries: Mutex::new(BTreeMap::from([(
                    (
                        cfg.destinations[0].id.as_str().to_string(),
                        SECRET_KIND_REPO.to_string(),
                    ),
                    SecretValue::from_str_secret(&d1_secret),
                )])),
                failing_dest_id: cfg.destinations[1].id.as_str().to_string(),
                failure_kind: || SecretError::LockedOrPromptRequired("KWallet locked".to_string()),
            });
            let mut opts2 = M3DaemonOpts::new(
                &sub2,
                &bus2,
                &v.bin,
                Arc::new(FakeClock::new(datetime!(2026-12-09 14:32:10 UTC))),
            );
            opts2.enable_monitors = false;
            opts2.enable_scheduler = false;
            opts2.secret_store = Some(store2);
            opts2.journal_reader = Some(Arc::new(FakeJournal::ok(vec![format!(
                "2026-12-09T12:00:00+00:00 h kestic[1]: leaked={d1_secret}"
            )])));
            let daemon2 = spawn_m3_daemon(root, opts2);
            let dto2 = daemon2
                .client
                .export_diagnostics("0.7.0", "abcdef1")
                .expect("ExportDiagnostics with partial secret failure");
            assert!(
                dto2.report.contains("locked"),
                "(b) secret store locked noted"
            );
            assert_no_secret(
                &dto2.report,
                &d1_secret,
                "(c) readable destination secret redacted despite dest 2 error",
            );
            daemon2.stop();
        },
    );
}

/// AC-M7-425-3: when config.toml fails to parse (`SecretValueStored` with `[[destinations.kind.env]] value = ...`),
/// `value` fields in raw config.toml are redacted and SecretStore secrets for `snap.runs` destinations
/// are still collected and redacted.
#[test]
fn ac_m7_425_3_unreadable_config_collects_secrets_from_run_history() {
    run_isolated_test(
        "ac_m7_425_3_unreadable_config_collects_secrets_from_run_history",
        "KESTIC_M7_425_RUN_SECRETS_INNER",
        |root| {
            let v = latest_variant();
            let sub = v.sub("M7D3r");
            let bus = v.bus_name("M7D3r");
            let (config_path, state_dir) = common::m3::daemon_paths(root, &sub);
            let now = datetime!(2026-12-09 14:32:10 UTC);
            let clock = Arc::new(FakeClock::new(now));

            let d1 = Destination::new(
                "Local Run Dest",
                DestinationKind::Local {
                    path: root.join("repo"),
                },
            )
            .expect("dest");
            let stored_env_val = s3_key(20);
            let inline_tbl_val = s3_key(20);
            let run_repo_pw = strong_password();
            let run_s3_secret = s3_key(24);
            let run_env_secret = s3_key(22);

            let mut history = RunHistory::open(&state_dir).expect("history");
            let mut run = Run::new_maintenance(clock.as_ref(), d1.id.clone()).expect("run");
            run.push_command(CommandRecord {
                executable: "/usr/bin/restic".to_string(),
                args: vec!["snapshots".to_string()],
                env_keys: vec!["B2_ACCOUNT_KEY".to_string()],
                started_at: now,
                duration_ms: 100,
                exit_code: 0,
            });
            run.finish_ok(clock.as_ref(), Some(0)).expect("finish ok");
            history.upsert_run(&run, &[]).expect("upsert run");

            let store = isolated_secret_store();
            for (kind, val) in [
                (SECRET_KIND_REPO.to_string(), run_repo_pw.as_str()),
                (
                    SECRET_KIND_S3_SECRET_KEY.to_string(),
                    run_s3_secret.as_str(),
                ),
                (secret_kind("B2_ACCOUNT_KEY"), run_env_secret.as_str()),
            ] {
                store
                    .set_secret(d1.id.as_str(), &kind, &SecretValue::from_str_secret(val))
                    .expect("store secret");
            }

            fs::create_dir_all(config_path.parent().expect("parent")).expect("mkdir cfg");
            fs::write(
                &config_path,
                format!(
                    "config_version = 4\n\
                     inline = {{ name = \"custom\", value = \"{inline_tbl_val}\" }}\n\
                     [[destinations]]\n\
                     id = \"{}\"\n\
                     [[destinations.kind.env]]\n\
                     name = \"AWS_SECRET_ACCESS_KEY\"\n\
                     secret = false\n\
                     value = \"{stored_env_val}\"\n",
                    d1.id
                ),
            )
            .expect("write invalid config");

            let mut opts = M3DaemonOpts::new(&sub, &bus, &v.bin, clock);
            opts.enable_monitors = false;
            opts.enable_scheduler = false;
            opts.secret_store = Some(Arc::new(store));
            opts.set_restic_provider = false;
            opts.journal_reader = Some(Arc::new(FakeJournal::ok(vec![format!(
                "2026-12-09T12:05:00+00:00 h kestic[1]: leaked repo={run_repo_pw} s3={run_s3_secret} gen={run_env_secret}"
            )])));
            let daemon = spawn_m3_daemon(root, opts);

            let dto = daemon
                .client
                .export_diagnostics("0.7.0", "abcdef1")
                .expect("ExportDiagnostics succeeds");
            assert!(dto.report.contains("configuration unreadable"));
            assert_no_markerless_secret(&dto.report, &stored_env_val, "raw env value");
            assert_no_markerless_secret(&dto.report, &inline_tbl_val, "raw inline table value");
            assert_no_secret(&dto.report, &run_repo_pw, "run destination repo secret");
            assert_no_markerless_secret(&dto.report, &run_s3_secret, "run destination s3 secret");
            assert_no_markerless_secret(
                &dto.report,
                &run_env_secret,
                "run destination generic env secret",
            );
            daemon.stop();
        },
    );
}

struct DelayedJournal {
    delay: std::time::Duration,
    lines: Vec<String>,
}

impl JournalReader for DelayedJournal {
    fn read_lines(
        &self,
        _since: OffsetDateTime,
        _max_lines: usize,
    ) -> Result<JournalOutput, String> {
        std::thread::sleep(self.delay);
        Ok(JournalOutput {
            lines: self.lines.clone(),
            truncated: false,
        })
    }
}

/// AC-M7-425-5 (a) & AC-M7-425-2: clicking Export Diagnostics… in the main menu opens the dialog,
/// loads diagnostics asynchronously across DE/EN × wide/narrow, renders literal `<b>diag</b> & test`
/// paths safely, refuses overwrite, saves with mode 0600, and passes secret assertions over the saved file.
#[test]
fn ac_m7_425_5_gui_diagnostic_export_and_secret_check() {
    run_isolated_test(
        "ac_m7_425_5_gui_diagnostic_export_and_secret_check",
        "KESTIC_M7_425_GUI_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi"],
                ..FakeSetup::default()
            });
            let _fakes = fakes;

            let v = latest_variant();
            let now = datetime!(2026-12-09 14:32:10 UTC);
            let clock = FakeClock::new(now);
            let (config_path, state_dir) = common::m3::daemon_paths(root, "");
            let seeds = seed_destinations_and_history(&config_path, &state_dir, &v.bin, &clock);

            let rig = M3Rig::start_on(root, &v, "", KESTIC_BUS_NAME, now, |o| {
                o.enable_scheduler = false;
                o.secret_store = Some(Arc::new(isolated_secret_store()));
                o.journal_reader = Some(Arc::new(FakeJournal::ok(vec![
                    format!(
                        "2026-12-09T12:00:00+00:00 h kestic[1]: starting backup with {}",
                        seeds.repo_pw
                    ),
                    format!(
                        "2026-12-09T12:01:00+00:00 h kestic[1]: rest={} kit={} ok",
                        seeds.rest_pw, seeds.kit_str
                    ),
                ])));
            });

            let existing = root.join("existing-diagnostics.txt");
            fs::write(&existing, "keep-existing-content\n").expect("write existing");
            let existing_str = existing.to_string_lossy().into_owned();

            let iso = IsolatedEnv::adopt(root);
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("session bus");
            let kestic_bin = find_kestic_binary();

            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let out_dir = root.join(format!("diag-out-{layout}-{lang}"));
                fs::create_dir_all(&out_dir).expect("mkdir out");
                let diag_out = out_dir.join("<b>diag & test.txt");
                let diag_out_str = diag_out.to_string_lossy().into_owned();
                let shot_rel =
                    format!("target/smoke-artifacts/m7-425-diagnostics-{layout}-{lang}.png");

                SmokeContext {
                    kestic_bin: &kestic_bin,
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m7-diagnostic-export",
                    layout,
                    lang,
                    &shot_rel,
                    &[],
                    &[
                        ("KESTIC_SMOKE_DIAG_OUT", &diag_out_str),
                        ("KESTIC_SMOKE_DIAG_EXISTS", &existing_str),
                    ],
                );

                let saved = fs::read_to_string(&diag_out).expect("read gui diagnostic export");
                let mode = fs::metadata(&diag_out).expect("meta").permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "GUI saved diagnostic file must have mode 0600");
                assert!(saved.contains("## restic"), "missing restic section");
                assert!(
                    saved.contains("## Recent Runs"),
                    "missing recent runs section"
                );
                assert!(saved.contains("/home/alice/docs"), "benign path stripped");
                assert_no_secret(&saved, &seeds.repo_pw, "gui export repo password");
                assert_no_secret(&saved, &seeds.rest_pw, "gui export rest password");
                assert_no_secret(&saved, &seeds.s3_secret, "gui export s3 secret key");
                assert_no_secret(&saved, &seeds.generic_secret, "gui export generic secret");
                assert_no_markerless_secret(&saved, &seeds.s3_access, "gui export s3 access key");
                assert_no_markerless_secret(&saved, &seeds.kit_str, "gui export kit passphrase");
            }

            assert_eq!(
                fs::read_to_string(&existing).expect("read existing"),
                "keep-existing-content\n",
                "overwrite refusal must leave existing file untouched"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M7-425-5 (a): closing DiagnosticExportDialog mid-call calls `forgetDaemonCall` so the
/// delayed D-Bus answer does not mutate or reopen the closed dialog.
#[test]
fn ac_m7_425_5_mid_call_close_cancels_cleanly() {
    run_isolated_test(
        "ac_m7_425_5_mid_call_close_cancels_cleanly",
        "KESTIC_M7_425_CANCEL_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi"],
                ..FakeSetup::default()
            });
            let _fakes = fakes;

            let v = latest_variant();
            let now = datetime!(2026-12-09 14:32:10 UTC);
            let rig = M3Rig::start_on(root, &v, "", KESTIC_BUS_NAME, now, |o| {
                o.enable_scheduler = false;
                o.journal_reader = Some(Arc::new(DelayedJournal {
                    delay: std::time::Duration::from_millis(800),
                    lines: vec!["2026-12-09T12:00:00+00:00 h kestic[1]: delayed line".to_string()],
                }));
            });

            let iso = IsolatedEnv::adopt(root);
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("session bus");
            let kestic_bin = find_kestic_binary();
            SmokeContext {
                kestic_bin: &kestic_bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            }
            .run_with_env(
                "m7-diagnostic-export-cancel",
                "wide",
                "en",
                &root.join("m7-425-cancel.png").to_string_lossy(),
                &[],
                &[],
            );
            rig.daemon.stop();
        },
    );
}
