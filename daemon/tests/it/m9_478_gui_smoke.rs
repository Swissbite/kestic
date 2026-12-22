// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Offscreen GUI smoke tests for #478 (`AC-M9-478-5`, `AC-M9-478-6`):
//! - `RecoveryKitPage.qml`: last tested label, "Test Recovery Kit…" dialog, no passphrase QML
//!   property, `TextInput.Password`, Esc/submit field clearing, locked inputs/Esc while running,
//!   `other_key` / `wrong_password` / `matched` outcomes, and immediate status update.
//! - `OverviewPage.qml` & `SettingsDialog.qml`: gentle `MessageType.Information` reminder with
//!   HTML-escaped destination name (`NAS <b>&</b> <img src=x>`), direct navigation to test dialog,
//!   30-day snooze file creation on "Later", `kitReminderCombo` in Settings, and layout invariants
//!   across EN & DE and wide/narrow layouts.

use crate::common;

use common::m3::{LockableSecretStore, M3DaemonOpts, latest_variant, spawn_m3_daemon};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::save_config;
use kestic_core::keys::recovery_kit::{
    kit_test_reminder_snooze_path, load_kit_test_reminder_snoozes, new_kit_passphrase,
};
use kestic_core::model::{ActiveRecoveryKit, Backup, Destination, DestinationKind, Source};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::write_executable;
use std::fs;
use std::sync::Arc;
use time::macros::datetime;

/// AC-M9-478-5: `RecoveryKitPage.qml` test dialog across wide EN and narrow DE, verifying
/// passphrase hygiene, locked-while-running behaviour, outcomes, status update, and layout invariants.
#[test]
fn ac_m9_478_5_recovery_kit_test_dialog_gui_smoke() {
    run_isolated_test(
        "ac_m9_478_5_recovery_kit_test_dialog_gui_smoke",
        "KESTIC_M9_478_GUI_TEST_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub = format!("test-{layout}-{lang}");
                let work = root.join(&sub);
                fs::create_dir_all(&work).expect("work");
                let repo = work.join("repo");
                let gate = work.join("gate");
                let err_file = work.join("err");
                let daily_pw = strong_password();
                let kit_pw = new_kit_passphrase().expect("kit pw");
                let copied = copy_template_repo_with_passwords(
                    &variant.bin,
                    &repo,
                    &daily_pw,
                    Some(&kit_pw),
                );
                let k1 = copied.kit_key_id.expect("k1");

                let real_bin = variant.bin.display().to_string();
                let wrap = work.join("gated-restic");
                write_executable(
                    &wrap,
                    &format!(
                        "#!/usr/bin/env bash\n\
                         if [[ \"$*\" == *\"key list\"* && -f \"{err_file}\" ]]; then\n\
                           echo 'boom <b>&<img src=x>' >&2\n\
                           exit 1\n\
                         fi\n\
                         if [[ \"$*\" == *\"key list\"* && -f \"{gate}\" ]]; then\n\
                           while [[ -f \"{gate}\" ]]; do sleep 0.05; done\n\
                         fi\n\
                         exec \"{real_bin}\" \"$@\"\n",
                        err_file = err_file.display(),
                        gate = gate.display(),
                    ),
                );

                let store = Arc::new(LockableSecretStore::new(false));
                let clock = Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC)));
                let bus = kestic_daemon::dbus_api::KESTIC_BUS_NAME;
                let mut opts = M3DaemonOpts::new(&sub, bus, &wrap, clock);
                opts.enable_monitors = false;
                opts.enable_scheduler = false;
                opts.secret_store = Some(store.clone());
                let daemon = spawn_m3_daemon(root, opts);

                let mut dest = Destination::new("KitTest", DestinationKind::Local { path: repo })
                    .expect("dest");
                dest.set_active_recovery_kit(
                    ActiveRecoveryKit {
                        key_id: k1.parse().expect("k1"),
                        created: Some("2026-11-01 10:00:00".to_owned()),
                        owner: Some("u@h".parse().expect("owner")),
                    },
                    None,
                );
                store
                    .set_secret(
                        &dest.id,
                        &SecretKind::Repo,
                        &SecretValue::from_str_secret(daily_pw.clone()),
                    )
                    .expect("secret");
                let mut cfg = load_config(&daemon.config_path).expect("cfg");
                cfg.destinations.push(dest.clone());
                save_config(&daemon.config_path, &cfg).expect("save cfg");
                daemon.stop();

                let mut opts2 = M3DaemonOpts::new(
                    &sub,
                    bus,
                    &wrap,
                    Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC))),
                );
                opts2.enable_monitors = false;
                opts2.enable_scheduler = false;
                opts2.secret_store = Some(store);
                let daemon2 = spawn_m3_daemon(root, opts2);

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("dbus");
                let gate_str = gate.display().to_string();
                let err_str = err_file.display().to_string();
                let out = format!("target/smoke-artifacts/m9-478-kit-test-{layout}-{lang}.png");
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&work),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m9-478-kit-test",
                    layout,
                    lang,
                    &out,
                    &[],
                    &[
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_KIT_PW", &kit_pw),
                        ("KESTIC_SMOKE_DAILY_PW", &daily_pw),
                        ("KESTIC_SMOKE_GATE_FILE", &gate_str),
                        ("KESTIC_SMOKE_ERR_FILE", &err_str),
                    ],
                );
                daemon2.stop();
            }
        },
    );
}

/// AC-M9-478-6: Overview reminder with HTML-escaped name, direct navigation to test dialog,
/// `SettingsDialog` reminder interval combo, 30-day snooze file on "Later", and layout invariants.
#[test]
fn ac_m9_478_6_kit_reminder_overview_and_settings_gui_smoke() {
    run_isolated_test(
        "ac_m9_478_6_kit_reminder_overview_and_settings_gui_smoke",
        "KESTIC_M9_478_GUI_REM_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub = format!("rem-{layout}-{lang}");
                let work = root.join(&sub);
                fs::create_dir_all(&work).expect("work");
                let repo = work.join("repo");
                let src = work.join("src");
                fs::create_dir_all(&src).expect("src");
                fs::write(src.join("file.txt"), b"data").expect("write");

                let daily_pw = strong_password();
                let kit_pw = new_kit_passphrase().expect("kit pw");
                let copied = copy_template_repo_with_passwords(
                    &variant.bin,
                    &repo,
                    &daily_pw,
                    Some(&kit_pw),
                );
                let k1 = copied.kit_key_id.expect("k1");

                let store = Arc::new(LockableSecretStore::new(false));
                let bus = kestic_daemon::dbus_api::KESTIC_BUS_NAME;
                let mut opts = M3DaemonOpts::new(
                    &sub,
                    bus,
                    &variant.bin,
                    Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC))),
                );
                opts.enable_monitors = false;
                opts.enable_scheduler = false;
                opts.secret_store = Some(store.clone());
                let daemon = spawn_m3_daemon(root, opts);

                let mut dest = Destination::new(
                    "NAS <b>&</b> <img src=x>",
                    DestinationKind::Local { path: repo },
                )
                .expect("dest");
                dest.set_active_recovery_kit(
                    ActiveRecoveryKit {
                        key_id: k1.parse().expect("k1"),
                        created: Some("2026-01-01 10:00:00".to_owned()),
                        owner: Some("u@h".parse().expect("owner")),
                    },
                    None,
                );
                let backup = Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("b");
                store
                    .set_secret(
                        &dest.id,
                        &SecretKind::Repo,
                        &SecretValue::from_str_secret(daily_pw),
                    )
                    .expect("secret");
                let mut cfg = load_config(&daemon.config_path).expect("cfg");
                cfg.recovery_kit_reminder_months = 6;
                cfg.destinations.push(dest.clone());
                cfg.backups.push(backup);
                save_config(&daemon.config_path, &cfg).expect("save cfg");
                daemon.stop();

                let mut opts2 = M3DaemonOpts::new(
                    &sub,
                    bus,
                    &variant.bin,
                    Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC))),
                );
                opts2.enable_monitors = false;
                opts2.enable_scheduler = false;
                opts2.secret_store = Some(store);
                let daemon2 = spawn_m3_daemon(root, opts2);

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("dbus");
                let cfg_dir = daemon2
                    .config_path
                    .parent()
                    .expect("config parent")
                    .display()
                    .to_string();
                let out = format!("target/smoke-artifacts/m9-478-kit-reminder-{layout}-{lang}.png");
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&work),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m9-478-kit-reminder",
                    layout,
                    lang,
                    &out,
                    &[],
                    &[("KESTIC_SMOKE_CONFIG_DIR", &cfg_dir)],
                );

                // Verify snooze file was persisted with the active key ID.
                let state_dir = work.join("state/kestic");
                let snooze_path = kit_test_reminder_snooze_path(&state_dir);
                assert!(
                    snooze_path.exists(),
                    "Later must create kit-test-reminder-later.json at {snooze_path:?}"
                );
                let snoozes = load_kit_test_reminder_snoozes(&state_dir);
                let entry = snoozes
                    .get(dest.id.as_str())
                    .expect("snooze entry for dest");
                assert_eq!(entry.key_id, k1);
                daemon2.stop();
            }
        },
    );
}
