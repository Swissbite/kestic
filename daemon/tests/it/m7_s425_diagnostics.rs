// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! FR-50 (#425) diagnostic export GUI smoke tests (kept here for Wave 4B).

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::{find_kestic_binary, isolated_secret_store, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::save_config;
use kestic_core::destination::generic::EnvVar;
use kestic_core::diagnostics::{JournalOutput, JournalReader};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::model::{Backup, CommandRecord, Destination, DestinationKind, Run, Source};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::{
    assert_no_markerless_secret, assert_no_secret, s3_key, strong_password,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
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
        (&rest_dest.id, SecretKind::Repo, repo_pw.as_str()),
        (&rest_dest.id, SecretKind::Rest, rest_pw.as_str()),
        (&s3_dest.id, SecretKind::S3AccessKey, s3_access.as_str()),
        (&s3_dest.id, SecretKind::S3SecretKey, s3_secret.as_str()),
    ] {
        store
            .set_secret(id, &kind, &SecretValue::from_str_secret(val))
            .expect("store secret");
    }
    store
        .set_secret(
            &generic_dest.id,
            &SecretKind::generic_env("B2_ACCOUNT_KEY").expect("var"),
            &SecretValue::from_str_secret(&generic_secret),
        )
        .expect("generic secret");

    let backup = Backup::new(
        "Docs",
        Source::folder("/home/alice/docs"),
        rest_dest.id.clone(),
    )
    .expect("backup");
    let mut cfg = kestic_core::config::AppConfig::default();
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
